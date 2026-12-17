//! Package suggestions are generated locally. Bind each button to the exact
//! result and SSH connection that produced it, even across identical retries.
use super::*;
use flame_graph::Connection;
use std::sync::OnceLock;
use w11term::ssh::ToolUnavailable;

type Receipt = Arc<OnceLock<String>>;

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
    status: Option<Receipt>,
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
    Delivered(Ticket, Receipt, Result<(u64, shell_insert::Target), String>),
}

fn message(action: Action) -> Message {
    Message::Diagnostics(super::Action::Install(action))
}

impl Offer {
    pub(super) fn new(source: Connection, command: &str) -> Self {
        Self {
            source,
            command: command.into(),
            explanation: None,
            status: None,
        }
    }

    pub(in crate::app) fn capture(source: Connection, help: ToolUnavailable) -> Self {
        Self {
            explanation: Some(help.to_string()),
            ..Self::new(source, &help.install_command())
        }
    }

    fn matches(&self, ticket: &Ticket) -> bool {
        self.source == ticket.source && Arc::ptr_eq(&self.command, &ticket.command)
    }

    pub(in crate::app) fn view(&self, location: Location, ctx: &ViewContext<TerminalApp>) -> View {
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
        let Some(status) = &self.status else {
            return line;
        };
        StackPanel::new().spacing(2.0).children((
            line,
            overview_caption(
                status
                    .get()
                    .map_or("Waiting for the SSH pane…", String::as_str),
            )
            .text_wrapping(TextWrapping::Wrap),
        ))
    }
}

impl TerminalApp {
    fn current_install(&mut self, ticket: &Ticket) -> Option<&mut Offer> {
        let source = ticket.source;
        let offer = match ticket.location {
            Location::Tools(index) => self.diagnostic_tool_offer(index)?,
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
        match action {
            Action::Copy(ticket) => {
                if let Some(offer) = self.current_install(&ticket) {
                    let status = match w11term::clipboard::write(&offer.command) {
                        Ok(()) => "Copied the install command. Nothing was run.".into(),
                        Err(error) => format!("Could not copy the install command. {error}"),
                    };
                    offer.status = Some(Arc::new(OnceLock::from(status)));
                }
            }
            Action::Insert(ticket) => {
                if !self.can_open_window_dialog()
                    || self.picker.is_some()
                    || self.switcher.is_some()
                {
                    return;
                }
                let epoch = self.selection_epoch;
                let Some(offer) = self.current_install(&ticket) else {
                    return;
                };
                if offer
                    .status
                    .as_ref()
                    .is_some_and(|receipt| receipt.get().is_none())
                {
                    return;
                }
                // A reply can arrive after the user switches panes. Keep it with
                // this particular attempt, without overwriting a later check.
                let receipt = Arc::new(OnceLock::new());
                offer.status = Some(receipt.clone());
                let source = ticket.source;
                let result = self
                    .shell_insert_target(source.pane, source.generation)
                    .and_then(|(target, destination)| {
                        self.insert_shell_line(target, &destination, &ticket.command)
                            .map(|ack| (target, ack))
                    });
                let (target, ack) = match result {
                    Ok(pair) => pair,
                    Err(error) => {
                        let _ = receipt.set(error.into());
                        return;
                    }
                };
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
                        let _ = receipt.set(reason);
                        return;
                    }
                };
                let _ = receipt.set(format!(
                    "Inserted without Enter in pane {}. Review the line before running it.",
                    ticket.source.pane
                ));
                // Only the full-tab trace viewer can obscure the SSH terminal.
                if let Location::Strace(tab) = ticket.location
                    && self.selection_epoch == epoch
                    && self
                        .current_install(&ticket)
                        .and_then(|offer| offer.status.as_ref())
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
