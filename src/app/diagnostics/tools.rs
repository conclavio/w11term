//! Read-only inventory belongs to an authenticated SSH transport. Insertion
//! tickets, prompts and command history belong to individual shells.
use super::*;
use flame_graph::Connection;
use install::{Location, Offer};
use std::sync::Weak;
use w11term::ssh::{DiagnosticTools, TriageReport, TriageSampleStatus};

#[derive(Clone)]
pub struct Source {
    connection: Connection,
    transport: u64,
    report: Option<Weak<TriageReport>>,
}

impl Source {
    fn same_request(&self, other: &Self) -> bool {
        self.connection == other.connection && self.same_inventory(other)
    }

    fn same_inventory(&self, other: &Self) -> bool {
        self.transport == other.transport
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
    IndividualPackages(Arc<()>, Connection, bool),
}

pub(super) struct Check {
    source: Source,
    ticket: Arc<()>,
    result: Option<Result<DiagnosticTools, String>>,
    offers: Vec<ToolOffer>,
    individual_packages: bool,
}

struct ToolOffer {
    command: Arc<str>,
    attempts: Vec<Offer>,
}

impl ToolOffer {
    fn new(command: &str) -> Self {
        Self {
            command: command.into(),
            attempts: Vec::new(),
        }
    }

    fn view(
        &self,
        index: usize,
        source: Connection,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let location = Location::Tools(index);
        if let Some(offer) = self.attempts.iter().find(|offer| offer.source == source) {
            return offer.view(location, app, ctx);
        }
        // Rendering a new sibling does not allocate a receipt. A ticket
        // carries both this check's command identity and that shell's ID.
        Offer::new(source, self.command.clone()).view(location, app, ctx)
    }

    fn resolve(&mut self, source: Connection, command: &Arc<str>) -> Option<&mut Offer> {
        if !Arc::ptr_eq(&self.command, command) {
            return None;
        }
        if let Some(index) = self
            .attempts
            .iter()
            .position(|offer| offer.source == source)
        {
            return self.attempts.get_mut(index);
        }
        self.attempts.push(Offer::new(source, self.command.clone()));
        self.attempts.last_mut()
    }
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
    fn view(
        &self,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
        connection: Connection,
        tool: Option<&str>,
    ) -> View {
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
        // Single-package indices match the CLI. Only the overview can have
        // an additional offer, after those indices, with its own receipts.
        let singles = report.install_commands.len();
        let row = |index: usize| {
            KeyedView::new(
                format!("install-{index}"),
                self.offers[index].view(index, connection, app, ctx),
            )
        };
        if let Some(index) = selected {
            rows.push(row(index));
        } else {
            if self.offers.len() > singles {
                rows.push(row(singles));
                let ticket = self.ticket.clone();
                let expanded = self.individual_packages;
                let label = "Individual packages";
                rows.push(KeyedView::new(
                    "individual-packages",
                    Expander::new()
                        .automation_name(label)
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .is_expanded(expanded)
                        .on_is_expanded_changed(ctx.callback(move |open| {
                            message(Action::IndividualPackages(ticket.clone(), connection, open))
                        }))
                        .slots([
                            SlotView::new(ExpanderSlot::Header, TextBlock::new().text(label)),
                            SlotView::new(
                                ExpanderSlot::Content,
                                if expanded {
                                    StackPanel::new()
                                        .spacing(4.0)
                                        .keyed_children((0..singles).map(row).collect::<Vec<_>>())
                                } else {
                                    View::empty()
                                },
                            ),
                        ]),
                ));
            } else {
                rows.extend((0..singles).map(row));
            }
            if singles > 0 {
                let unmapped: Vec<_> = report
                    .missing
                    .iter()
                    .copied()
                    .filter(|name| report.install_index(name).is_none())
                    .collect();
                if !unmapped.is_empty() {
                    rows.push(KeyedView::new(
                        "unmapped",
                        note(&format!(
                            "No package suggestion for {}.",
                            unmapped.join(", ")
                        )),
                    ));
                }
            }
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
    fn diagnostic_tool_source(&self) -> Option<Source> {
        let session = self.triage_session()?;
        let connection = Connection {
            pane: session.pane_id,
            generation: session.health_connection_generation()?,
        };
        Some(Source {
            connection,
            transport: session
                .ssh_connection_at(connection.generation)?
                .transport_id(),
            report: None,
        })
    }

    fn active_tools(&self) -> Option<(Source, Option<&'static str>)> {
        let mut source = self.diagnostic_tool_source()?;
        if self.diagnostics_open {
            return Some((source, None));
        }
        let (report, index, _) = self.triage.report_selection()?;
        let sample = report.collection.samples.get(index)?;
        if sample.status != TriageSampleStatus::Missing
            || self.triage.tool_transport(report)? != source.transport
        {
            return None;
        }
        let tool = DiagnosticTools::triage_tool(&sample.id)?;
        source.report = Some(Arc::downgrade(report));
        Some((source, Some(tool)))
    }

    pub(in crate::app) fn triage_tool_help(&self, ctx: &ViewContext<Self>) -> Option<KeyedView> {
        let (source, Some(tool)) = self.active_tools()? else {
            return None;
        };
        let current = self
            .diagnostics_recent
            .tools
            .as_ref()
            .filter(|c| c.source.same_inventory(&source));
        let connection = source.connection;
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
                current.map_or_else(View::empty, |check| {
                    check.view(self, ctx, connection, Some(tool))
                }),
            )),
        ))
    }

    pub(super) fn diagnostic_tool_header(&self, ctx: &ViewContext<Self>) -> KeyedView {
        let source = self.diagnostic_tool_source();
        let current = self
            .diagnostics_recent
            .tools
            .as_ref()
            .zip(source.as_ref())
            .filter(|(c, active)| c.source.same_inventory(active))
            .map(|(c, active)| (c, active.connection));
        let pending = current.is_some_and(|(c, _)| c.result.is_none());
        let button = source.map_or_else(View::empty, |source| {
            HyperlinkButton::new()
                .grid_column(1)
                .is_enabled(!pending)
                .automation_name("Check SSH tools")
                .on_click(ctx.callback(move |_| message(Action::Check(source.clone()))))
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
                current.map_or_else(View::empty, |(check, connection)| {
                    check.view(self, ctx, connection, None)
                }),
            )),
        )
    }

    pub(super) fn diagnostic_tool_offer(
        &mut self,
        index: usize,
        source: Connection,
        command: &Arc<str>,
    ) -> Option<&mut Offer> {
        let (current, tool) = self.active_tools()?;
        let check = self.diagnostics_recent.tools.as_mut()?;
        let report = check.result.as_ref()?.as_ref().ok()?;
        if current.connection != source
            || !check.source.same_inventory(&current)
            || tool.is_some_and(|name| report.install_index(name) != Some(index))
        {
            return None;
        }
        let offer = check.offers.get_mut(index)?;
        offer.attempts.retain(|a| {
            self.tabs
                .entries()
                .iter()
                .any(|tab| tab.value.pane_id() == Some(a.source.pane))
        });
        offer.resolve(source, command)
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
                    .is_some_and(|(current, _)| current.same_request(&source)) =>
            {
                if self.diagnostics_recent.tools.as_ref().is_some_and(|check| {
                    check.source.same_inventory(&source) && check.result.is_none()
                }) {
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
                    individual_packages: false,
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
                            .map(|line| ToolOffer::new(line))
                            .collect();
                        if check.source.report.is_none()
                            && let Some(line) = report.combined_install_command()
                        {
                            check.offers.push(ToolOffer::new(&line));
                        }
                    }
                    check.result = Some(result);
                }
            }
            Action::IndividualPackages(ticket, connection, open) => {
                if let Some((current, None)) = active
                    && current.connection == connection
                    && let Some(check) = &mut self.diagnostics_recent.tools
                    && check.source.same_inventory(&current)
                    && Arc::ptr_eq(&ticket, &check.ticket)
                {
                    check.individual_packages = open;
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_inventory_crosses_sibling_shells() {
        let first = Source {
            connection: Connection {
                pane: 4,
                generation: 7,
            },
            transport: 17,
            report: None,
        };
        let sibling = Source {
            connection: Connection {
                pane: 5,
                generation: 1,
            },
            ..first.clone()
        };
        assert!(first.same_inventory(&sibling));
        assert!(!first.same_request(&sibling));
        assert!(first.same_request(&first));
        let other_login = Source {
            transport: 22,
            ..first.clone()
        };
        assert!(!first.same_inventory(&other_login));
        let triage = Source {
            report: Some(Weak::new()),
            ..first.clone()
        };
        assert!(!first.same_inventory(&triage));
    }

    #[test]
    fn attempts_belong_to_one_shell_generation_and_one_check() {
        let first = Connection {
            pane: 4,
            generation: 7,
        };
        let peer = Connection {
            pane: 5,
            generation: 1,
        };
        let mut offer = ToolOffer::new("apt-get install sysstat");
        let command = offer.command.clone();
        for source in [
            first,
            peer,
            first,
            Connection {
                generation: 2,
                ..peer
            },
        ] {
            assert!(offer.resolve(source, &command).unwrap().source == source);
        }
        assert_eq!(offer.attempts.len(), 3);
        let mut retry = ToolOffer::new("apt-get install sysstat");
        assert!(retry.resolve(first, &command).is_none());
        assert!(retry.attempts.is_empty());
    }
}
