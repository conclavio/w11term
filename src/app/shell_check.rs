//! Verify the setup in a fresh SSH tab by observing normal shell output.
//! The check never sends input and never retains the SSH connection.
use super::*;
use w11term::{
    events::{CommandLink, ShellMarkerStatus},
    sftp::DotfileShell,
};
use wezterm_term::CompletedCommand;

#[derive(Clone, Copy)]
pub(super) struct Watch {
    shell: DotfileShell,
    transport: u64,
}

pub enum Action {
    Dismiss,
    History(CommandLink),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Progress {
    Waiting,
    Partial,
    Prompt,
    Started,
    Recorded(CommandLink),
}

pub(super) fn recorded(entry: &CompletedCommand) -> bool {
    entry.start_token.is_some()
        && entry
            .command
            .as_deref()
            .is_some_and(|text| !text.trim().is_empty())
}

impl Watch {
    pub(super) fn new(shell: DotfileShell, transport: u64) -> Self {
        Self { shell, transport }
    }

    fn progress<'a>(
        self,
        generation: u64,
        transport: u64,
        markers: ShellMarkerStatus,
        mut history: impl Iterator<Item = &'a CompletedCommand>,
    ) -> Option<Progress> {
        // A new pane counts from 1 even when the parent had reconnected.
        // A refused shell may also be restarted on a different login at 1.
        if generation != 1 || transport != self.transport {
            return None;
        }
        Some(match markers {
            ShellMarkerStatus::Reset => return None,
            ShellMarkerStatus::Absent | ShellMarkerStatus::RegexOnly => Progress::Waiting,
            ShellMarkerStatus::Partial => Progress::Partial,
            ShellMarkerStatus::Prompt => Progress::Prompt,
            ShellMarkerStatus::Command => match history.find(|entry| recorded(entry)) {
                Some(entry) => Progress::Recorded(CommandLink {
                    generation,
                    id: entry.id,
                }),
                None => Progress::Started,
            },
        })
    }

    fn current(self, tab: &LiveTab) -> Option<Progress> {
        let frame = tab.session.frames.load();
        if frame.prompt.is_some() || frame.alternate || frame.scroll_offset != 0 {
            return None;
        }
        let generation = frame.connection_generation;
        let login = tab.session.ssh_connection_at(generation)?;
        self.progress(
            generation,
            login.forwarding_identity().1,
            tab.session.events.shell_marker_status(generation)?,
            frame.command_history.iter().rev().map(Arc::as_ref),
        )
    }

    pub(super) fn view(self, tab: &LiveTab, ctx: &ViewContext<TerminalApp>) -> Option<View> {
        let pane = tab.session.pane_id;
        let progress = self.current(tab)?;
        let (heading, detail) = match progress {
            Progress::Waiting => (
                format!("Waiting for {} prompt markers", self.shell.label()),
                "Check that this is your login shell. At its prompt, run echo marker-test.",
            ),
            Progress::Partial => (
                "Incomplete command markers".into(),
                "Check that shell integration loads after your theme.",
            ),
            Progress::Prompt => (
                "Prompt markers received".into(),
                "Run echo marker-test or your next command.",
            ),
            Progress::Started => (
                "Command start received".into(),
                "Waiting for a completed command with readable command text.",
            ),
            Progress::Recorded(_) => ("Command history is working".into(), ""),
        };
        let (accent, action) = match progress {
            Progress::Recorded(link) => (
                Color::rgb(121, 220, 167),
                Button::new()
                    .grid_column(1)
                    .on_click(
                        ctx.callback(move |_| Message::ShellCheck(pane, Action::History(link))),
                    )
                    .content("View history"),
            ),
            _ => (Color::rgb(153, 205, 252), View::empty()),
        };
        let explanation = if detail.is_empty() {
            View::empty()
        } else {
            TextBlock::new()
                .text(detail)
                .font_size(12.0)
                .text_wrapping(TextWrapping::Wrap)
                .into()
        };
        Some(
            Border::new()
                .horizontal_alignment(HorizontalAlignment::Right)
                .vertical_alignment(VerticalAlignment::Top)
                .max_width(390.0)
                .corner_radius(6.0)
                .margin(Thickness::new(8.0, 8.0, 18.0, 0.0))
                .padding(Thickness::new(12.0, 8.0, 4.0, 8.0))
                .background(Color::rgb(31, 36, 42))
                .content(
                    Grid::new()
                        .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                        .column_spacing(6.0)
                        .children((
                            StackPanel::new()
                                .spacing(3.0)
                                .vertical_alignment(VerticalAlignment::Center)
                                .children((
                                    TextBlock::new()
                                        .text(heading)
                                        .font_weight(FontWeight::SEMI_BOLD)
                                        .foreground(accent)
                                        .text_wrapping(TextWrapping::Wrap),
                                    explanation,
                                )),
                            action,
                            title_tools::button("Dismiss shell check")
                                .grid_column(2)
                                .on_click(
                                    ctx.callback(move |_| {
                                        Message::ShellCheck(pane, Action::Dismiss)
                                    }),
                                )
                                .content(FontIcon::new().glyph("\u{e711}"))
                                .tooltip_with(title_tools::below("Dismiss shell check")),
                        )),
                ),
        )
    }
}

impl TerminalApp {
    pub(super) fn shell_check_action(
        &mut self,
        pane: u64,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(id) = self.tabs.active_id() else {
            return;
        };
        let Some(Page::Terminal(tab)) = self.tabs.get_mut(id).map(|tab| &mut tab.page) else {
            return;
        };
        let Some(check) = tab.shell_check.filter(|_| tab.session.pane_id == pane) else {
            return;
        };
        match action {
            Action::Dismiss => tab.shell_check = None,
            Action::History(link) => {
                if !matches!(check.current(tab), Some(Progress::Recorded(_)))
                    || !tab.session.frames.load().has_command(link)
                {
                    return;
                }
                self.choose_history_output(pane, ctx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_completed_named_command_from_the_fresh_shell_confirms_history() {
        let watch = Watch::new(DotfileShell::Bash, 19);
        let mut entry = CompletedCommand {
            id: 7,
            start_token: Some(2),
            finished_at: Instant::now(),
            timing: Default::default(),
            command: Some("false".into()),
            reported_directory: None,
            exit_code: Some(1),
            output: Ok(String::new()),
        };
        let test = |entry: &CompletedCommand| {
            watch.progress(1, 19, ShellMarkerStatus::Command, [entry].into_iter())
        };
        assert_eq!(
            test(&entry),
            Some(Progress::Recorded(CommandLink {
                generation: 1,
                id: 7
            }))
        );
        for (generation, transport) in [(0, 19), (2, 19), (1, 20)] {
            assert_eq!(
                watch.progress(
                    generation,
                    transport,
                    ShellMarkerStatus::Command,
                    [&entry].into_iter()
                ),
                None
            );
        }
        for (status, expected) in [
            (ShellMarkerStatus::Absent, Some(Progress::Waiting)),
            (ShellMarkerStatus::RegexOnly, Some(Progress::Waiting)),
            (ShellMarkerStatus::Partial, Some(Progress::Partial)),
            (ShellMarkerStatus::Prompt, Some(Progress::Prompt)),
            (ShellMarkerStatus::Reset, None),
        ] {
            assert_eq!(
                watch.progress(1, 19, status, [&entry].into_iter()),
                expected
            );
        }
        assert_eq!(
            watch.progress(1, 19, ShellMarkerStatus::Command, std::iter::empty()),
            Some(Progress::Started)
        );
        entry.start_token = None;
        assert_eq!(test(&entry), Some(Progress::Started));
        entry.start_token = Some(2);
        for text in [None, Some("   ".into())] {
            entry.command = text;
            assert_eq!(test(&entry), Some(Progress::Started));
        }
    }
}
