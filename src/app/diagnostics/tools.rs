//! On-demand check on one SSH pane. Never probe as a side effect of opening
//! the drawer, or show an earlier SSH generation's suggestions on a new one.
use super::*;
use flame_graph::Connection;
use w11term::ssh::DiagnosticTools;

pub enum Action {
    Check(Connection),
    Finished(Arc<()>, Result<DiagnosticTools, String>),
    Copy(Arc<()>, usize),
}

pub(super) struct Check {
    source: Connection,
    ticket: Arc<()>,
    result: Option<Result<DiagnosticTools, String>>,
    status: Option<String>,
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
    fn view(&self, ctx: &ViewContext<TerminalApp>) -> View {
        let report = match &self.result {
            None => return note("Checking tools on the selected SSH host…"),
            Some(Err(error)) => return note(&triage::display_output(error)),
            Some(Ok(report)) => report,
        };
        let host = report.distribution.unwrap_or("Linux");
        let mut rows = vec![KeyedView::new(
            "found",
            note(&format!(
                "{host} · {} of {} tools found",
                report.available.len(),
                report.available.len() + report.missing.len()
            )),
        )];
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
        for (index, command) in report.install_commands.iter().enumerate() {
            let ticket = self.ticket.clone();
            let label = format!("Copy {command}");
            rows.push(KeyedView::new(
                format!("install-{index}"),
                Grid::new()
                    .columns([GridLength::Star(1.0), GridLength::Auto])
                    .column_spacing(6.0)
                    .children((
                        TextBlock::new()
                            .text(command)
                            .text_wrapping(TextWrapping::Wrap)
                            .vertical_alignment(VerticalAlignment::Center),
                        Button::new()
                            .grid_column(1)
                            .style(ButtonStyle::Subtle)
                            .automation_name(&label)
                            .on_click(
                                ctx.callback(move |_| message(Action::Copy(ticket.clone(), index))),
                            )
                            .content(
                                FontIcon::new()
                                    .glyph("\u{e8c8}")
                                    .tooltip_with(title_tools::below(&label)),
                            ),
                    )),
            ));
        }
        rows.push(KeyedView::new(
            "detail",
            note(self.status.as_deref().unwrap_or(
                if !report.missing.is_empty() && report.install_commands.is_empty() {
                    "Check the host’s packages and PATH. No matching install command is available."
                } else if report.install_commands.is_empty() {
                    "Capture permissions are checked separately."
                } else {
                    "Copy a command to review in your shell. Nothing is installed automatically."
                },
            )),
        ));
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

    pub(super) fn diagnostic_tool_header(&self, ctx: &ViewContext<Self>) -> KeyedView {
        let source = self.diagnostic_tool_source();
        let current = self
            .diagnostics_recent
            .tools
            .as_ref()
            .filter(|c| Some(c.source) == source);
        let pending = current.is_some_and(|c| c.result.is_none());
        let button = source.map_or_else(View::empty, |source| {
            HyperlinkButton::new()
                .grid_column(1)
                .is_enabled(!pending)
                .automation_name("Check SSH tools")
                .on_click(ctx.callback(move |_| message(Action::Check(source))))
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
                current.map_or_else(View::empty, |check| check.view(ctx)),
            )),
        )
    }

    pub(super) fn diagnostic_tool_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        if !self.diagnostics_open {
            return;
        }
        let active = self.diagnostic_tool_source();
        match action {
            Action::Check(source) if active == Some(source) => {
                if self
                    .diagnostics_recent
                    .tools
                    .as_ref()
                    .is_some_and(|check| check.source == source && check.result.is_none())
                {
                    return;
                }
                let Some(session) = self.triage_session() else {
                    return;
                };
                let Ok(target) = session.triage_target() else {
                    return;
                };
                if target.connection_generation() != source.generation {
                    return;
                }
                let ticket = Arc::new(());
                self.diagnostics_recent.tools = Some(Check {
                    source,
                    ticket: ticket.clone(),
                    result: None,
                    status: None,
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
                    check.result = Some(result);
                }
            }
            Action::Copy(ticket, index) => {
                if let Some(check) = &mut self.diagnostics_recent.tools
                    && Some(check.source) == active
                    && Arc::ptr_eq(&ticket, &check.ticket)
                    && let Some(Ok(report)) = &check.result
                    && let Some(command) = report.install_commands.get(index)
                {
                    check.status = Some(match w11term::clipboard::write(command) {
                        Ok(()) => "Copied the install command. Nothing was run.".into(),
                        Err(error) => format!("Could not copy the install command. {error}"),
                    });
                }
            }
            _ => {}
        }
    }
}
