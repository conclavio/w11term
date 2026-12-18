//! Package suggestions are generated locally. Bind each button to the exact
//! result and SSH connection that produced it, even across identical retries.
use super::*;
use flame_graph::Connection;
use std::sync::OnceLock;
use w11term::events::{CommandLink, PromptToken, ReviewedCommand, ShellMarkerStatus, ShellPrompt};
use w11term::ssh::ToolUnavailable;

type Receipt = Arc<OnceLock<Result<PromptToken, String>>>;

#[derive(Clone, Copy)]
pub(in crate::app) enum Location {
    Tools(usize),
    Perf,
    Tcpdump,
    Strace(TabId),
}

pub struct Offer {
    pub(in crate::app) source: Connection,
    command: Arc<str>,
    explanation: Option<String>,
    status: Option<Notice>,
    receipt: Option<Receipt>,
}

enum Notice {
    Copy(String),
    Rejected(&'static str, Option<ShellPrompt>),
}

fn current_prompt(app: &TerminalApp, source: Connection) -> Option<ShellPrompt> {
    app.suggestion_source(Some((source.pane, source.generation)))?
        .1
        .session
        .events
        .shell_prompt()
}

fn needs_setup(app: &TerminalApp, source: Connection) -> bool {
    let Some((_, live)) = app.suggestion_source(Some((source.pane, source.generation))) else {
        return false;
    };
    // History shows the setup guide only until the first command is recorded.
    // A normal busy shell can have a temporarily unavailable prompt too.
    let frame = live.session.frames.load();
    frame.connection_generation == source.generation
        && frame.command_history.is_empty()
        && missing_prompt_markers(live.session.events.shell_marker_status(source.generation))
}

fn missing_prompt_markers(markers: Option<ShellMarkerStatus>) -> bool {
    use ShellMarkerStatus::*;
    matches!(markers, Some(Absent | Reset | RegexOnly | Partial))
}

#[derive(Clone)]
pub struct Ticket {
    location: Location,
    source: Connection,
    command: Arc<str>,
}

pub enum Action {
    Copy(Ticket),
    Insert(Ticket),
    Setup(Ticket),
    History(Ticket, CommandLink),
    Delivered(Ticket, Receipt, Result<(u64, shell_insert::Target), String>),
}

fn message(action: Action) -> Message {
    Message::Diagnostics(super::Action::Install(action))
}

impl Offer {
    pub(super) fn new(source: Connection, command: impl Into<Arc<str>>) -> Self {
        Self {
            source,
            command: command.into(),
            explanation: None,
            status: None,
            receipt: None,
        }
    }

    pub(in crate::app) fn capture(source: Connection, help: ToolUnavailable) -> Self {
        Self {
            explanation: Some(help.to_string()),
            ..Self::new(source, help.install_command())
        }
    }

    fn matches(&self, ticket: &Ticket) -> bool {
        self.source == ticket.source && Arc::ptr_eq(&self.command, &ticket.command)
    }

    pub(in crate::app) fn view(
        &self,
        location: Location,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let ticket = Ticket {
            location,
            source: self.source,
            command: self.command.clone(),
        };
        let name = match location {
            Location::Tools(_) => &*self.command,
            Location::Perf => "perf install command",
            Location::Tcpdump => "tcpdump install command",
            Location::Strace(_) => "strace install command",
        };
        let copy = format!("Copy {name}");
        let insert = format!("Insert {name} at SSH prompt");
        let copy_ticket = ticket.clone();
        let setup = ticket.clone();
        let history = ticket.clone();
        let controls = StackPanel::new()
            .grid_column(1)
            .orientation(Orientation::Horizontal)
            .spacing(2.0)
            .children((
                title_tools::button(&copy)
                    .on_click(ctx.callback(move |_| message(Action::Copy(copy_ticket.clone()))))
                    .content(FontIcon::new().glyph("\u{e8c8}"))
                    .tooltip_with(title_tools::below(&copy)),
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .automation_name(&insert)
                    .on_click(ctx.callback(move |_| message(Action::Insert(ticket.clone()))))
                    .content("Insert")
                    .tooltip_with(title_tools::below("Insert at the SSH prompt without Enter")),
            ));
        let line = if let Some(explanation) = &self.explanation {
            StackPanel::new().spacing(2.0).children((
                TextBlock::new()
                    .text(explanation)
                    .text_wrapping(TextWrapping::Wrap),
                controls,
            ))
        } else {
            Grid::new()
                .columns([GridLength::Star(1.0), GridLength::Auto])
                .column_spacing(4.0)
                .children((
                    TextBlock::new()
                        .text(&*self.command)
                        .text_wrapping(TextWrapping::Wrap)
                        .vertical_alignment(VerticalAlignment::Center),
                    controls,
                ))
        };
        // A rejected repeat click cannot cancel a prior insertion. Its
        // explanation is only relevant until this prompt changes.
        let notice = match &self.status {
            Some(Notice::Copy(text)) => Some(note(text)),
            Some(Notice::Rejected(shell_insert::NEEDS_PROMPT, prompt))
                if *prompt == current_prompt(app, self.source) && needs_setup(app, self.source) =>
            {
                Some(StackPanel::new().children((
                    note("Insert needs shell integration to recognize an empty prompt. You can still copy the command."),
                    HyperlinkButton::new()
                        .horizontal_alignment(HorizontalAlignment::Left)
                        .on_click(ctx.callback(move |_| message(Action::Setup(setup.clone()))))
                        .content("Set up shell integration"),
                )))
            }
            Some(Notice::Rejected(reason, prompt))
                if *prompt == current_prompt(app, self.source) =>
            {
                Some(note(reason))
            }
            _ => None,
        };
        let Some(receipt) = &self.receipt else {
            if let Some(status) = notice {
                return StackPanel::new().spacing(2.0).children((line, status));
            }
            return line;
        };
        let result =
            match receipt.get() {
                None => note("Waiting for the SSH pane…"),
                Some(Err(error)) => note(error),
                Some(Ok(prompt)) => {
                    let progress = Progress::read(app, self.source, *prompt);
                    let text = note(&progress.label(self.source.pane));
                    if let Progress::Completed(link, _) = progress {
                        StackPanel::new().children((
                            text,
                            HyperlinkButton::new()
                                .horizontal_alignment(HorizontalAlignment::Left)
                                .on_click(ctx.callback(move |_| {
                                    message(Action::History(history.clone(), link))
                                }))
                                .content(if app.has_pending_history_save(self.source.pane) {
                                    "Finish saving in command history first"
                                } else {
                                    "View install command in history"
                                }),
                        ))
                    } else {
                        text
                    }
                }
            };
        StackPanel::new()
            .spacing(2.0)
            .children((line, result, notice.unwrap_or_else(View::empty)))
    }
}

fn note(text: &str) -> View {
    overview_caption(text)
        .text_wrapping(TextWrapping::Wrap)
        .into()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Progress {
    Inserted,
    Started,
    Unmatched,
    Expired,
    Completed(CommandLink, Option<i32>),
}

impl Progress {
    fn read(app: &TerminalApp, source: Connection, prompt: PromptToken) -> Self {
        let Some((_, live)) = app.suggestion_source(Some((source.pane, source.generation))) else {
            return Self::Expired;
        };
        // Only a completed OSC 133 command with the exact reviewed digest has
        // a link. Never infer success from a prompt or a later invocation.
        match live.session.events.reviewed_command(prompt) {
            ReviewedCommand::AwaitingStart => Self::Inserted,
            ReviewedCommand::AwaitingCompletion => Self::Started,
            ReviewedCommand::Unmatched => Self::Unmatched,
            ReviewedCommand::Completed(link) => live
                .session
                .frames
                .load()
                .command_for_link(link)
                .map_or(Self::Expired, |entry| {
                    Self::Completed(link, entry.exit_code)
                }),
        }
    }

    fn label(self, pane: u64) -> String {
        match self {
            Self::Inserted => format!("Inserted without Enter in pane {pane}. Review the line before running it."),
            Self::Started => "Waiting for the shell to finish. The command will be checked against the inserted line.".into(),
            Self::Unmatched => "Could not match the inserted command. Check the original shell for edits or missing markers.".into(),
            Self::Expired => "The original command is no longer available in this pane’s history.".into(),
            Self::Completed(_, Some(0)) => "Install command exited with code 0. Check the tool again to verify it’s available.".into(),
            Self::Completed(_, Some(code)) => format!("Install command exited with code {code}. Review its output for details."),
            Self::Completed(_, None) => "The shell did not report an exit code for the install command.".into(),
        }
    }
}

impl TerminalApp {
    fn current_install(&mut self, ticket: &Ticket) -> Option<&mut Offer> {
        let source = ticket.source;
        let offer = match ticket.location {
            Location::Tools(index) => self.diagnostic_tool_offer(index, source, &ticket.command)?,
            Location::Perf => self.perf_install_offer()?,
            Location::Tcpdump => self.tcpdump_install_offer()?,
            Location::Strace(tab) => self.strace_install_offer(tab, source)?,
        };
        offer.matches(ticket).then_some(offer)
    }

    pub(super) fn diagnostic_install_action(
        &mut self,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        if matches!(
            &action,
            Action::Setup(_) | Action::History(..) | Action::Insert(_)
        ) && (!self.can_open_window_dialog() || self.picker.is_some() || self.switcher.is_some())
        {
            return;
        }
        match action {
            Action::Copy(ticket) => {
                if let Some(offer) = self.current_install(&ticket) {
                    let status = match w11term::clipboard::write(&offer.command) {
                        Ok(()) => "Copied the install command. Nothing was run.".into(),
                        Err(error) => format!("Could not copy the install command. {error}"),
                    };
                    offer.status = Some(Notice::Copy(status));
                }
            }
            Action::Setup(ticket) => {
                let source = ticket.source;
                let observed = current_prompt(self, source);
                let Some(Notice::Rejected(shell_insert::NEEDS_PROMPT, prompt)) = self
                    .current_install(&ticket)
                    .and_then(|offer| offer.status.as_ref())
                else {
                    return;
                };
                if *prompt == observed && needs_setup(self, source) {
                    self.choose_history_output(source.pane, ctx);
                }
            }
            Action::History(ticket, link) => {
                let Some(Ok(&prompt)) = self
                    .current_install(&ticket)
                    .and_then(|offer| offer.receipt.as_ref()?.get())
                    .map(Result::as_ref)
                else {
                    return;
                };
                if matches!(Progress::read(self, ticket.source, prompt), Progress::Completed(current, _) if current == link)
                {
                    let pane = ticket.source.pane;
                    if self.has_pending_history_save(pane) {
                        self.choose_history_output(pane, ctx);
                    } else {
                        self.open_command_history(pane, Some(link), ctx);
                    }
                }
            }
            Action::Insert(ticket) => {
                let epoch = self.selection_epoch;
                let Some(offer) = self.current_install(&ticket) else {
                    return;
                };
                if offer
                    .receipt
                    .as_ref()
                    .is_some_and(|receipt| receipt.get().is_none())
                {
                    return;
                }
                // A reply can arrive after the user switches panes. Keep it with
                // this particular attempt, without overwriting a later check.
                let source = ticket.source;
                let observed = current_prompt(self, source);
                let result = self
                    .shell_insert_target(source.pane, source.generation)
                    .and_then(|(target, destination)| {
                        self.insert_shell_line(target, &destination, &ticket.command)
                            .map(|ack| (target, ack))
                    });
                let Some(offer) = self.current_install(&ticket) else {
                    return;
                };
                let (target, ack) = match result {
                    Ok(pair) => pair,
                    Err(error) => {
                        offer.status = Some(Notice::Rejected(error, observed));
                        return;
                    }
                };
                let receipt = Arc::new(OnceLock::new());
                offer.receipt = Some(receipt.clone());
                offer.status = None;
                let rejected = message(Action::Delivered(
                    ticket.clone(),
                    receipt.clone(),
                    Err(
                        "Could not confirm insertion. Check the SSH prompt before retrying.".into(),
                    ),
                ));
                ctx.spawn_background_with_rejection(
                    move |_| {
                        message(Action::Delivered(
                            ticket,
                            receipt,
                            shell_insert::delivered(ack)
                                .map(|()| (epoch, target))
                                .map_err(|error| error.to_string()),
                        ))
                    },
                    rejected,
                );
            }
            Action::Delivered(ticket, receipt, result) => {
                let (epoch, target) = match result {
                    Ok(delivered) => delivered,
                    Err(reason) => {
                        let _ = receipt.set(Err(reason));
                        return;
                    }
                };
                let _ = receipt.set(Ok(target.prompt));
                // Only the full-tab trace viewer can obscure the SSH terminal.
                if let Location::Strace(tab) = ticket.location
                    && self.selection_epoch == epoch
                    && self
                        .current_install(&ticket)
                        .and_then(|offer| offer.receipt.as_ref())
                        .is_some_and(|current| Arc::ptr_eq(current, &receipt))
                {
                    self.show_inserted_command(tab, target, ctx);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_help_requires_a_live_shell_without_a_complete_prompt() {
        use ShellMarkerStatus::*;
        for status in [Absent, Reset, RegexOnly, Partial] {
            assert!(missing_prompt_markers(Some(status)));
        }
        for status in [None, Some(Prompt), Some(Command)] {
            assert!(!missing_prompt_markers(status));
        }
    }

    #[test]
    fn only_a_reported_zero_suggests_rechecking_availability() {
        let link = CommandLink {
            generation: 3,
            id: 2,
        };
        assert!(
            Progress::Completed(link, Some(0))
                .label(8)
                .contains("Check the tool again")
        );
        for state in [
            Progress::Inserted,
            Progress::Started,
            Progress::Unmatched,
            Progress::Expired,
            Progress::Completed(link, Some(100)),
            Progress::Completed(link, None),
        ] {
            let label = state.label(8);
            assert!(!label.contains("code 0") && !label.contains("Check the tool again"));
        }
    }

    #[test]
    fn a_repeated_check_cannot_reuse_a_queued_install_click() {
        let source = Connection {
            pane: 8,
            generation: 12,
        };
        let command = "sudo apt-get install sysstat";
        let offer = Offer::new(source, command);
        let mut ticket = Ticket {
            location: Location::Tools(0),
            source,
            command: offer.command.clone(),
        };
        assert!(offer.matches(&ticket));
        assert!(!Offer::new(source, command).matches(&ticket));
        ticket.source.generation += 1;
        assert!(!offer.matches(&ticket));
        ticket.source = Connection { pane: 9, ..source };
        assert!(!offer.matches(&ticket));
    }
}
