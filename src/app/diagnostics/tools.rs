//! On-demand check on one SSH pane. Never probe as a side effect of opening
//! the drawer, or show an earlier SSH generation's suggestions on a new one.
use super::*;
use flame_graph::Connection;
use install::{Location, Offer};
use std::sync::Weak;
use w11term::ssh::{DiagnosticTools, TriageReport, TriageSampleStatus};

#[derive(Clone)]
pub struct Source {
    connection: Connection,
    report: Option<Weak<TriageReport>>,
}

impl Source {
    fn matches(&self, other: &Self) -> bool {
        self.connection == other.connection
            && match (&self.report, &other.report) {
                (None, None) => true,
                (Some(a), Some(b)) => Weak::ptr_eq(a, b),
                _ => false,
            }
    }
}

pub enum Action {
    Check(Source),
    Finished(Arc<()>, Result<DiagnosticTools, String>),
}

pub(super) struct Check {
    source: Source,
    ticket: Arc<()>,
    result: Option<Result<DiagnosticTools, String>>,
    offers: Vec<Offer>,
}

fn message(action: Action) -> Message {
    Message::Diagnostics(super::Action::Tools(action))
}

fn note(text: &str) -> View {
    overview_caption(text)
        .text_wrapping(TextWrapping::Wrap)
        .into()
}

impl Check {
    fn view(&self, app: &TerminalApp, ctx: &ViewContext<TerminalApp>, tool: Option<&str>) -> View {
        let report = match &self.result {
            None => return note("Checking tools on the selected SSH host…"),
            Some(Err(error)) => return note(&triage::display_output(error)),
            Some(Ok(report)) => report,
        };
        let selected = if let Some(name) = tool {
            if report.available.contains(&name) {
                return note(&format!(
                    "{name} is available now. Run triage again to collect fresh readings."
                ));
            }
            let Some(index) = report.install_index(name) else {
                return note(&format!(
                    "Check the host’s packages and PATH for {name}. No matching install command is available."
                ));
            };
            Some(index)
        } else {
            None
        };
        let mut rows = Vec::new();
        if selected.is_none() {
            let host = report.distribution.unwrap_or("Linux");
            rows.push(KeyedView::new(
                "found",
                note(&format!(
                    "{host} · {} of {} tools found",
                    report.available.len(),
                    report.available.len() + report.missing.len()
                )),
            ));
            if !report.missing.is_empty() {
                rows.push(KeyedView::new(
                    "missing",
                    TextBlock::new()
                        .text(format!(
                            "Missing or unusable · {}",
                            report.missing.join(", ")
                        ))
                        .text_wrapping(TextWrapping::Wrap),
                ));
            }
        }
        for (index, offer) in self.offers.iter().enumerate() {
            if selected.is_some_and(|wanted| wanted != index) {
                continue;
            }
            rows.push(KeyedView::new(
                format!("install-{index}"),
                offer.view(Location::Tools(index), app, ctx),
            ));
        }
        let detail = if !self.offers.is_empty() {
            "Insert puts the command at a fresh SSH prompt. You press Enter to run it."
        } else if report.missing.is_empty() {
            "Capture permissions are checked separately."
        } else {
            "Check the host’s packages and PATH. No matching install command is available."
        };
        rows.push(KeyedView::new("detail", note(detail)));
        StackPanel::new().spacing(4.0).keyed_children(rows)
    }
}

impl TerminalApp {
    fn diagnostic_tool_source(&self) -> Option<Connection> {
        let session = self.triage_session()?;
        Some(Connection {
            pane: session.pane_id,
            generation: session.health_connection_generation()?,
        })
    }

    fn active_tools(&self) -> Option<(Source, Option<&'static str>)> {
        let connection = self.diagnostic_tool_source()?;
        if self.diagnostics_open {
            return Some((
                Source {
                    connection,
                    report: None,
                },
                None,
            ));
        }
        let (report, index, _) = self.triage.report_selection()?;
        let sample = report.collection.samples.get(index)?;
        if sample.status != TriageSampleStatus::Missing
            || self.triage.scratchpad_source(report)? != (connection.pane, connection.generation)
        {
            return None;
        }
        let tool = DiagnosticTools::triage_tool(&sample.id)?;
        Some((
            Source {
                connection,
                report: Some(Arc::downgrade(report)),
            },
            Some(tool),
        ))
    }

    pub(in crate::app) fn triage_tool_help(&self, ctx: &ViewContext<Self>) -> Option<KeyedView> {
        let (source, Some(tool)) = self.active_tools()? else {
            return None;
        };
        let current = self
            .diagnostics_recent
            .tools
            .as_ref()
            .filter(|c| c.source.matches(&source));
        let pending = current.is_some_and(|c| c.result.is_none());
        Some(KeyedView::new(
            "triage-tool-help",
            StackPanel::new().spacing(4.0).children((
                HyperlinkButton::new()
                    .is_enabled(!pending)
                    .automation_name("Check installation options")
                    .on_click(ctx.callback(move |_| message(Action::Check(source.clone()))))
                    .content(if current.is_some() {
                        "Check again"
                    } else {
                        "Check installation options"
                    }),
                current.map_or_else(View::empty, |check| check.view(self, ctx, Some(tool))),
            )),
        ))
    }

    pub(super) fn diagnostic_tool_header(&self, ctx: &ViewContext<Self>) -> KeyedView {
        let source = self.diagnostic_tool_source();
        let current = self
            .diagnostics_recent
            .tools
            .as_ref()
            .filter(|c| c.source.report.is_none() && Some(c.source.connection) == source);
        let pending = current.is_some_and(|c| c.result.is_none());
        let button = source.map_or_else(View::empty, |source| {
            HyperlinkButton::new()
                .grid_column(1)
                .is_enabled(!pending)
                .automation_name("Check SSH tools")
                .on_click(ctx.callback(move |_| {
                    message(Action::Check(Source {
                        connection: source,
                        report: None,
                    }))
                }))
                .content(if current.is_some() {
                    "Check again"
                } else {
                    "Check SSH tools"
                })
        });
        KeyedView::new(
            "diagnostic-tools-heading",
            StackPanel::new().spacing(4.0).children((
                Grid::new()
                    .columns([GridLength::Star(1.0), GridLength::Auto])
                    .children((
                        TextBlock::new()
                            .text("Tools")
                            .font_size(16.0)
                            .vertical_alignment(VerticalAlignment::Center),
                        button,
                    )),
                current.map_or_else(View::empty, |check| check.view(self, ctx, None)),
            )),
        )
    }

    pub(super) fn diagnostic_tool_offer(&mut self, index: usize) -> Option<&mut Offer> {
        let (current, tool) = self.active_tools()?;
        let check = self.diagnostics_recent.tools.as_mut()?;
        let report = check.result.as_ref()?.as_ref().ok()?;
        if !check.source.matches(&current)
            || tool.is_some_and(|name| report.install_index(name) != Some(index))
        {
            return None;
        }
        check.offers.get_mut(index)
    }

    pub(super) fn diagnostic_tool_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        if !self.diagnostics_open && !self.triage.open {
            return;
        }
        let active = self.active_tools();
        match action {
            Action::Check(source)
                if active
                    .as_ref()
                    .is_some_and(|(current, _)| current.matches(&source)) =>
            {
                if self
                    .diagnostics_recent
                    .tools
                    .as_ref()
                    .is_some_and(|check| check.source.matches(&source) && check.result.is_none())
                {
                    return;
                }
                let Some(session) = self.triage_session() else {
                    return;
                };
                let Ok(target) = session.triage_target() else {
                    return;
                };
                if target.connection_generation() != source.connection.generation {
                    return;
                }
                let ticket = Arc::new(());
                self.diagnostics_recent.tools = Some(Check {
                    source,
                    ticket: ticket.clone(),
                    result: None,
                    offers: Vec::new(),
                });
                let rejected = message(Action::Finished(
                    ticket.clone(),
                    Err("Diagnostic worker unavailable".into()),
                ));
                ctx.spawn_background_with_rejection(
                    move |_| {
                        let result = target
                            .check_diagnostic_tools_blocking()
                            .map_err(|error| format!("{error:#}"));
                        message(Action::Finished(ticket, result))
                    },
                    rejected,
                );
            }
            Action::Finished(ticket, result) => {
                if let Some(check) = &mut self.diagnostics_recent.tools
                    && Arc::ptr_eq(&ticket, &check.ticket)
                {
                    if let Ok(report) = &result {
                        check.offers = report
                            .install_commands
                            .iter()
                            .map(|line| Offer::new(check.source.connection, line))
                            .collect();
                    }
                    check.result = Some(result);
                }
            }
            _ => {}
        }
    }
}
