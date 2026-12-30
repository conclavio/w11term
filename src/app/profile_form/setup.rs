//! An existing SSH login can install once without opening a second login.
use super::*;
use crate::app::profile_dotfiles::account::Section as SetupSection;

#[derive(Clone, Copy)]
pub enum SetupAction {
    ResumeReview,
    ShowProfile,
    Close,
}

impl ProfileDraft {
    pub(in crate::app) fn one_time_setup(&self) -> bool {
        self.compact_setup && self.setup_source.is_some() && matches!(self.origin, DraftOrigin::New)
    }

    fn setup_idle(&self) -> bool {
        self.one_time_setup() && self.dotfiles.can_open_setup() && self.tool_bundle.can_open_setup()
    }
}

impl TerminalApp {
    // A drawer switch hides a review that is still writing. The original
    // draft owns its result, even if its connection has since closed.
    pub(super) fn resume_ssh_review(&self, id: TabId, ctx: &ViewContext<Self>) -> View {
        if self.command_reference.open || !self.command_reference.reviewing_setup(id) {
            return View::empty();
        }
        Button::new()
            .on_click(ctx.callback(move |_| Message::SetupForm(id, SetupAction::ResumeReview)))
            .content("Resume SSH review")
    }

    pub(super) fn setup_form(
        &self,
        id: TabId,
        draft: &ProfileDraft,
        section: SetupSection,
        ctx: &ViewContext<Self>,
    ) -> View {
        let directory = self.store.path().parent().unwrap_or(Path::new("."));
        let content = match section {
            SetupSection::Dotfiles => draft.dotfiles.view(id, draft, directory, self, ctx),
            SetupSection::Tools => draft.tool_bundle.view(id, draft, directory, self, ctx),
        };
        let reviewing = self.command_reference.reviewing_setup(id);
        let idle = draft.setup_idle() && !reviewing;
        let detail = if reviewing && !self.command_reference.open {
            "Resume this account’s SSH review to see progress or check the result."
        } else if reviewing {
            "Finish the SSH review before closing setup or opening the full profile."
        } else if !idle {
            "Finish the current step before closing setup or opening the full profile."
        } else if self
            .dotfile_account(draft)
            .is_some_and(|account| account.connected())
        {
            "Review changes on this login. Installing once leaves your profiles unchanged."
        } else {
            "The original login is unavailable. Reopen setup from a connected SSH pane."
        };
        let heading = StackPanel::new().spacing(4.0).children((
            TextBlock::new().text("SSH setup").font_size(24.0),
            TextBlock::new()
                .text(format!("{}@{}:{}", draft.user, draft.host, draft.port))
                .text_wrapping(TextWrapping::Wrap),
            TextBlock::new()
                .text(detail)
                .text_wrapping(TextWrapping::Wrap),
        ));
        let actions = if reviewing && !self.command_reference.open {
            StackPanel::new()
                .grid_row(2)
                .children((self.resume_ssh_review(id, ctx),))
        } else {
            StackPanel::new()
                .grid_row(2)
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((
                    Button::new()
                        .is_enabled(idle)
                        .on_click(
                            ctx.callback(move |_| Message::SetupForm(id, SetupAction::ShowProfile)),
                        )
                        .content("Show full profile"),
                    Button::new()
                        .is_enabled(idle && !self.active_tab_is_pinned())
                        .on_click(ctx.callback(move |_| Message::SetupForm(id, SetupAction::Close)))
                        .content("Close setup"),
                ))
        };
        Grid::new()
            .max_width(640.0)
            .margin(16.0)
            .rows([GridLength::Auto, GridLength::STAR, GridLength::Auto])
            .row_spacing(12.0)
            .keyed_children([
                KeyedView::new("setup-heading", heading),
                KeyedView::new(
                    format!("setup-{id}"),
                    ScrollViewer::new().grid_row(1).content(content),
                ),
                KeyedView::new("setup-actions", actions),
            ])
    }

    pub(in crate::app) fn setup_form_action(
        &mut self,
        id: TabId,
        action: SetupAction,
        ctx: &ComponentContext<Self>,
    ) {
        if self.tabs.active_id() != Some(id) || self.close_review.is_some() {
            return;
        }
        if self.command_reference.reviewing_setup(id) {
            if matches!(action, SetupAction::ResumeReview) && !self.command_reference.open {
                self.command_reference_action(command_reference::Action::Open, ctx);
            }
            return;
        }
        let Some(AppTab {
            label,
            page: Page::NewProfile(draft),
        }) = self.tabs.get_mut(id)
        else {
            return;
        };
        if !draft.setup_idle() {
            return;
        }
        match action {
            SetupAction::ShowProfile => {
                draft.compact_setup = false;
                *label = "New Profile".into();
                self.header.borrow_mut().take();
                self.activate(ctx);
            }
            SetupAction::Close if !self.active_tab_is_pinned() => self.close_user_tab(id, ctx),
            SetupAction::Close | SetupAction::ResumeReview => (),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn account_details_alone_are_not_unsaved_edits_in_a_focused_setup() {
        let mut draft = ProfileDraft {
            host: "example.test".into(),
            user: "operator".into(),
            compact_setup: true,
            setup_source: Some((
                SetupSection::Tools,
                command_reference::ToolPane {
                    pane: 7,
                    generation: 2,
                },
            )),
            ..Default::default()
        };
        assert!(draft.setup_idle());
        assert!(!draft.has_changes());
        let mut page = Page::NewProfile(Box::new(draft.clone()));
        assert!(page.connection_test().is_none());
        assert!(page.connection_test_mut().is_none());
        assert!(!page.can_test_connection());
        draft.compact_setup = false;
        assert!(!draft.setup_idle());
        assert!(draft.has_changes());
        let page = Page::NewProfile(Box::new(draft));
        assert!(page.connection_test().is_some());
        assert!(page.can_test_connection());
    }
}
