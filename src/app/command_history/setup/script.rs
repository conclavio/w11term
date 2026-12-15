//! Inspect the local script before copying it or reviewing SSH startup files.
use super::*;
use w11term::sftp::DotfileShell;
use w11term::shell_setup::{Mode, Setup};
use windows_reactor::{RichText, RichTextBlock, RichTextInline, RichTextRun};

pub enum Request {
    Open(u64),
    Shell(Arc<()>, Option<usize>),
    Copy(Arc<()>, DotfileShell),
    Startup(Arc<()>, DotfileShell, SetupAccount),
    Back(Arc<()>),
}

pub(in crate::app::command_history) struct Review {
    ticket: Arc<()>,
    generation: u64,
    shell: DotfileShell,
    error: Option<String>,
}

impl Review {
    fn new(generation: u64) -> Self {
        Self {
            ticket: Arc::new(()),
            generation,
            shell: DotfileShell::Bash,
            error: None,
        }
    }

    pub(in crate::app::command_history) fn back(&self) -> HistoryAction {
        HistoryAction::Script(Request::Back(self.ticket.clone()))
    }

    fn selected(&self, ticket: &Arc<()>, shell: DotfileShell) -> Option<Setup> {
        (Arc::ptr_eq(&self.ticket, ticket) && self.shell == shell)
            .then(|| Setup::for_shell(shell, Mode::Full))
    }

    pub(in crate::app::command_history) fn view(
        &self,
        app: &TerminalApp,
        pane: u64,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let shell = self.shell;
        let setup = Setup::for_shell(shell, Mode::Full);
        let mut lines = Vec::new();
        for (index, line) in shell_setup::clipboard_text(setup).lines().enumerate() {
            if index != 0 {
                lines.push(RichTextInline::LineBreak);
            }
            lines.push(RichTextInline::Run(RichTextRun {
                text: line.into(),
                ..Default::default()
            }));
        }
        let request =
            move |request| Message::History(Action::InPane(pane, HistoryAction::Script(request)));
        let select = self.ticket.clone();
        let copy = self.ticket.clone();
        let back = self.ticket.clone();
        let available = app.script_destination(pane, self.generation).is_some();
        let target = ToolPane {
            pane,
            generation: self.generation,
        };
        let account = available
            .then(|| app.script_startup_account(target))
            .flatten();
        let about = if account.is_some() {
            "This script reports the current directory (OSC 7) and marks prompts and commands (OSC 133). Copy it for this shell, or review startup files for future SSH sessions. Only Apply writes to the server."
        } else {
            "This script reports the current directory (OSC 7) and marks prompts and commands (OSC 133) for this shell. It leaves startup files alone."
        };
        let startup = if let Some(account) = account {
            let ticket = self.ticket.clone();
            Button::new()
                .is_enabled(!app.command_reference.has_work())
                .on_click(ctx.callback(move |_| {
                    request(Request::Startup(ticket.clone(), shell, account.clone()))
                }))
                .content(format!("Review {} startup files…", shell.label()))
                .tooltip_with(title_tools::below(if app.command_reference.has_work() {
                    "Finish the open review before checking startup files."
                } else {
                    "Check startup files over SSH without saving a profile."
                }))
        } else {
            View::empty()
        };
        let prompt = match shell {
            DotfileShell::Bash => "Bash 5.1 or newer",
            DotfileShell::Zsh => "Zsh",
            DotfileShell::Fish => "Fish",
        };
        let advice = if !available {
            "The original shell changed or has recorded a command. Go back to history.".into()
        } else if let Some(error) = &self.error {
            error.clone()
        } else {
            format!(
                "Copy returns to pane {pane} without pasting. Paste only at an empty {prompt} prompt with bracketed paste enabled. Then run echo marker-test."
            )
        };
        Grid::new()
            .margin(16.0)
            .row_spacing(12.0)
            .rows([GridLength::Auto, GridLength::STAR, GridLength::Auto])
            .children((
                StackPanel::new().spacing(6.0).children((
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(12.0)
                        .children((
                            ComboBox::new()
                                .automation_name("Integration shell")
                                .items_source(DotfileShell::ALL.map(DotfileShell::label))
                                .selected_index(shell.menu_index())
                                .on_selection_changed(ctx.callback(move |index| {
                                    request(Request::Shell(select.clone(), index))
                                })),
                            TextBlock::new()
                                .font_size(20.0)
                                .text(format!("{} shell integration", shell.label())),
                        )),
                    TextBlock::new()
                        .text_wrapping(TextWrapping::Wrap)
                        .text(about),
                )),
                ScrollViewer::new().grid_row(1).content(
                    RichTextBlock::new()
                        .automation_name("Shell integration script")
                        .font_family("Consolas")
                        .font_size(14.0)
                        .is_text_selection_enabled(true)
                        .text_wrapping(TextWrapping::Wrap)
                        .paragraphs(RichText::single_paragraph(lines)),
                ),
                StackPanel::new().grid_row(2).spacing(8.0).children((
                    TextBlock::new()
                        .text(advice)
                        .text_wrapping(TextWrapping::Wrap),
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            Button::new()
                                .is_enabled(available)
                                .on_click(
                                    ctx.callback(move |_| {
                                        request(Request::Copy(copy.clone(), shell))
                                    }),
                                )
                                .content("Copy and return to pane"),
                            startup,
                            Button::new()
                                .on_click(
                                    ctx.callback(move |_| request(Request::Back(back.clone()))),
                                )
                                .content("Back to setup"),
                        )),
                )),
            ))
    }
}

impl TerminalApp {
    fn script_startup_account(&self, target: ToolPane) -> Option<SetupAccount> {
        let account = self.setup_account(target)?;
        let source = self.tabs.get(self.tab_for_pane(target.pane)?)?;
        let Page::Terminal(live) = &source.page else {
            return None;
        };
        let Source::Ssh(options) = &live.source else {
            return None;
        };
        // A profile already syncing dotfiles would undo an independent
        // one-time install at the next login. Use its existing editor instead.
        if options.dotfiles.is_some()
            || live
                .session
                .ssh_connection_at(target.generation)?
                .options()
                .dotfiles
                .is_some()
            || matches!(&account, SetupAccount::Saved(name) if self.catalog.profiles.get(name)?.dotfiles.is_some())
        {
            return None;
        }
        Some(account)
    }

    fn script_destination(&self, pane: u64, generation: u64) -> Option<TabId> {
        let id = self.tab_for_pane(pane)?;
        let Page::Terminal(live) = &self.tabs.get(id)?.page else {
            return None;
        };
        let frame = live.session.frames.load();
        (self.has_shell_setup(pane)
            && frame.connection_generation == generation
            && frame.command_history.is_empty()
            && (!live.session.is_direct_ssh_shell()
                || live.session.ssh_connection_at(generation).is_some()))
        .then_some(id)
    }

    pub(in crate::app::command_history) fn history_script(
        &mut self,
        id: TabId,
        pane: u64,
        request: Request,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(Page::CommandHistory(page)) = self.tabs.get(id).map(|t| &t.page) else {
            return;
        };
        let destination = page
            .setup_review
            .as_ref()
            .and_then(|review| self.script_destination(pane, review.generation));
        if let Request::Startup(ticket, shell, account) = request {
            let Some(review) = &page.setup_review else {
                return;
            };
            if review.selected(&ticket, shell).is_none() {
                return;
            }
            let target = ToolPane {
                pane,
                generation: review.generation,
            };
            let result = if destination.is_none()
                || self.script_startup_account(target).as_ref() != Some(&account)
            {
                Err("The SSH session or profile changed. Reopen setup from Command history.")
            } else if self.command_reference.has_work() {
                Err("Finish the open review before checking startup files.")
            } else {
                self.open_setup_editor(None, target, Section::Dotfiles, ctx)
            };
            match result {
                Ok(draft) => {
                    use crate::app::profile_dotfiles::{Action as Edit, Starter};
                    self.edit_profile_dotfiles(draft, Edit::Shell(Some(shell.menu_index())), ctx);
                    self.edit_profile_dotfiles(
                        draft,
                        Edit::Prepare(shell, Starter::Review(target)),
                        ctx,
                    );
                }
                Err(error) => {
                    if let Some(Page::CommandHistory(page)) =
                        self.tabs.get_mut(id).map(|tab| &mut tab.page)
                        && let Some(review) = &mut page.setup_review
                    {
                        review.error = Some(error.into());
                    }
                }
            }
            return;
        }
        let Page::CommandHistory(page) = &mut self.tabs.get_mut(id).unwrap().page else {
            return;
        };
        if let Request::Open(generation) = request {
            if page.setup_review.is_none() && page.save.is_none() && page.comparison.is_none() {
                page.setup_review = Some(Review::new(generation));
            }
            return;
        }
        let Some(review) = &mut page.setup_review else {
            return;
        };
        match request {
            Request::Back(ticket) if Arc::ptr_eq(&ticket, &review.ticket) => {
                page.setup_review = None;
            }
            Request::Shell(ticket, Some(index)) if Arc::ptr_eq(&ticket, &review.ticket) => {
                if let Some(&shell) = DotfileShell::ALL.get(index)
                    && shell != review.shell
                {
                    review.shell = shell;
                    review.error = None;
                }
            }
            Request::Copy(ticket, shell) => {
                let (Some(setup), Some(tab)) = (review.selected(&ticket, shell), destination)
                else {
                    return;
                };
                if let Err(error) = shell_setup::copy(setup) {
                    review.error = Some(format!("Could not copy the setup. {error:#}"));
                    return;
                }
                page.setup_review = None;
                self.export.status = Some(shell_setup::copied_message(setup));
                self.tabs.select(tab);
                self.sync_selection(ctx);
                self.activate(ctx);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_is_bound_to_the_visible_review_and_uses_the_complete_integration() {
        let mut review = Review::new(3);
        let ticket = review.ticket.clone();
        assert!(review.selected(&Arc::new(()), DotfileShell::Bash).is_none());
        for shell in DotfileShell::ALL {
            review.shell = shell;
            let setup = review.selected(&ticket, shell).unwrap();
            assert_eq!(setup.shell(), shell);
            assert!(setup.label().contains("shell integration"));
            assert_eq!(
                shell_setup::clipboard_text(setup),
                setup.script().trim_end()
            );
        }
        assert!(review.selected(&ticket, DotfileShell::Bash).is_none());
        assert!(
            Review::new(3)
                .selected(&ticket, DotfileShell::Bash)
                .is_none()
        );
    }
}
