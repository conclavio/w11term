use super::*;
use bulk_tab_close::count_label;

pub enum Review {
    Bulk(bulk_tab_close::Review),
    Single(Single),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Pane,
    Tab,
    Window,
}

// Never keep addresses, key paths or editor contents in a close request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Draft {
    Sftp(u64),
    QuickConnect,
    SshProfile,
    LocalProfile,
    Workspace,
}

// Snapshot the exact loss boundary. Closing a pane never needs permission
// to discard drafts held by its neighbors, even when the tab is zoomed.
#[derive(Debug, PartialEq, Eq)]
pub struct Single<D = Draft> {
    target: Target,
    entry: TabId,
    group: TabId,
    panes: Vec<TabId>,
    drafts: Vec<(TabId, D)>,
}

impl AppTab {
    pub(super) fn at_risk_draft(&self) -> Option<Draft> {
        match &self.page {
            Page::Terminal(live) => live.files.at_risk_draft().map(Draft::Sftp),
            Page::QuickConnect(draft) if draft.has_input() => Some(Draft::QuickConnect),
            Page::NewProfile(draft) if draft.has_changes() => Some(Draft::SshProfile),
            Page::LocalProfile(draft) if draft.has_changes() => Some(Draft::LocalProfile),
            Page::Workspaces(page) if page.has_tab_changes() => Some(Draft::Workspace),
            _ => None,
        }
    }
}

impl<D: PartialEq> Single<D> {
    fn capture<T>(
        tabs: &Tabs<T>,
        entry: TabId,
        target: Target,
        draft: fn(&T) -> Option<D>,
    ) -> Option<Self> {
        let group = tabs.group_id(entry)?;
        let layout = tabs.group_layout(group)?;
        let split = matches!(layout, w11term::pane_layout::Layout::Split { .. });
        if tabs.group_is_pinned(group)
            && (target == Target::Tab || (target == Target::Pane && !split))
        {
            return None;
        }
        let panes = match target {
            Target::Pane => vec![entry],
            Target::Tab => layout.leaves(),
            Target::Window => tabs.entries().iter().map(|tab| tab.id).collect(),
        };
        let drafts = panes
            .iter()
            .filter_map(|&id| Some((id, draft(tabs.get(id)?)?)))
            .collect();
        Some(Self {
            target,
            entry,
            group,
            panes,
            drafts,
        })
    }

    fn still_matches<T>(&self, tabs: &Tabs<T>, draft: fn(&T) -> Option<D>) -> bool {
        Self::capture(tabs, self.entry, self.target, draft).as_ref() == Some(self)
    }

    fn close(&self, app: &mut TerminalApp, context: &ComponentContext<TerminalApp>) {
        match self.target {
            Target::Pane => app.close_pane_entry(self.entry, context),
            Target::Tab => app.close_tab_with_history(self.entry, context),
            Target::Window => app.close_window_now(context),
        }
    }
}

impl Review {
    pub(super) fn dialog(self: &Arc<Self>, context: &ViewContext<TerminalApp>) -> View {
        let (title, detail, discard, primary) = match self.as_ref() {
            Self::Bulk(bulk) => {
                let count = count_label(bulk.tab_count(), "tab");
                (
                    format!("Close {count}?"),
                    bulk.dialog_detail(),
                    format!("Close {count}"),
                    (bulk.other_count() > 0).then_some("Keep editors"),
                )
            }
            Self::Single(single) => {
                let title = match single.target {
                    Target::Pane => "Close this pane?",
                    Target::Tab => "Close this tab?",
                    Target::Window => "Close this window?",
                };
                let mut quick = 0;
                let mut profiles = 0;
                let mut files = 0;
                let mut workspaces = 0;
                for (_, draft) in &single.drafts {
                    match draft {
                        Draft::QuickConnect => quick += 1,
                        Draft::SshProfile | Draft::LocalProfile => profiles += 1,
                        Draft::Sftp(_) => files += 1,
                        Draft::Workspace => workspaces += 1,
                    }
                }
                let drafts = [
                    (files, "unsaved SFTP draft"),
                    (profiles, "unsaved profile"),
                    (quick, "Quick Connect form"),
                    (workspaces, "unsaved workspace layout"),
                ]
                .into_iter()
                .filter(|(count, _)| *count > 0)
                .map(|(count, noun)| count_label(count, noun))
                .collect::<Vec<_>>()
                .join(" and ");
                let detail = if single.target == Target::Window {
                    format!(
                        "Closing this window will discard {drafts}, including any in pinned tabs."
                    )
                } else if single.panes.len() > 1 {
                    format!(
                        "Closing all {} panes will discard {drafts}.",
                        single.panes.len()
                    )
                } else {
                    format!("Closing will discard {drafts}.")
                };
                (
                    title.into(),
                    detail,
                    "Discard and close".into(),
                    Some(if single.drafts.len() == 1 {
                        "Resume draft"
                    } else {
                        "Find drafts"
                    }),
                )
            }
        };
        let review = self.clone();
        let mut dialog = ContentDialog::new()
            .title(title)
            .secondary_button_text(discard)
            .close_button_text("Cancel")
            .is_open(true)
            .on_closed(
                context.callback(move |result| Message::CloseReviewed(review.clone(), result)),
            );
        if let Some(label) = primary {
            dialog = dialog.primary_button_text(label);
        }
        dialog.content(
            TextBlock::new()
                .text(detail)
                .text_wrapping(TextWrapping::Wrap),
        )
    }
}

impl TerminalApp {
    pub(super) fn resume_draft(
        &mut self,
        id: TabId,
        draft: Draft,
        context: &ComponentContext<Self>,
    ) {
        match draft {
            Draft::Sftp(serial) => self.resume_sftp_draft(id, serial, context),
            Draft::QuickConnect | Draft::SshProfile | Draft::LocalProfile | Draft::Workspace => {
                if self.can_open_window_dialog()
                    && self.tabs.get(id).and_then(AppTab::at_risk_draft) == Some(draft)
                    && let Some(group) = self.tabs.group_id(id)
                {
                    self.select_switched_group(group, context);
                    // Resuming the already selected tab skips the group-change
                    // focus path, and the dismissing dialog still owns input.
                    if let Some(Page::QuickConnect(form)) =
                        self.tabs.get_mut(id).map(|t| &mut t.page)
                    {
                        form.activate(id, context);
                    }
                    if let Some(Page::NewProfile(form)) = self.tabs.get(id).map(|t| &t.page)
                        && let Some(edit) = form.pending_edit()
                    {
                        context.sender().send(Message::RevealProfileEdit(
                            id,
                            edit,
                            profile_form::Reveal::Focus(0),
                        ));
                    }
                }
            }
        }
    }

    pub(super) fn close_user_window(&mut self, context: &ComponentContext<Self>) {
        if let Some(id) = self.tabs.active_id() {
            self.request_single_close(id, Target::Window, context);
        } else {
            // A newly created transfer window can still be waiting for its tab.
            self.close_window_now(context);
        }
    }

    pub(super) fn close_window_now(&self, context: &ComponentContext<Self>) {
        if let Some(name) = &self.window_profile {
            let _ = self.windows.borrow_mut().remember(name);
        }
        let _ = context.window().request_close();
    }

    pub(super) fn close_user_tab(&mut self, id: TabId, context: &ComponentContext<Self>) {
        self.request_single_close(id, Target::Tab, context);
    }

    pub(super) fn close_user_pane(&mut self, id: TabId, context: &ComponentContext<Self>) {
        self.request_single_close(id, Target::Pane, context);
    }

    fn request_single_close(
        &mut self,
        id: TabId,
        target: Target,
        context: &ComponentContext<Self>,
    ) {
        if self.close_review.is_some() {
            return;
        }
        let Some(single) = Single::capture(&self.tabs, id, target, AppTab::at_risk_draft) else {
            return;
        };
        if single.drafts.is_empty() {
            single.close(self, context);
        } else if self.can_open_window_dialog() {
            self.review_close(Review::Single(single));
        }
    }

    pub(super) fn review_close(&mut self, review: Review) {
        self.close_review = Some(Arc::new(review));
        self.keyboard.set_modal(true);
    }

    pub(super) fn finish_reviewed_close(
        &mut self,
        review: Arc<Review>,
        result: ContentDialogResult,
        context: &ComponentContext<Self>,
    ) {
        if self
            .close_review
            .take_if(|open| Arc::ptr_eq(open, &review))
            .is_none()
        {
            return;
        }
        self.keyboard.set_modal(false);
        if let Some(id) = self.tabs.active_id() {
            self.connection_ui(id);
        }
        if result == ContentDialogResult::None || !self.can_open_window_dialog() {
            return;
        }
        match review.as_ref() {
            Review::Bulk(bulk) => {
                if let Some(offer) = bulk.accepted(&self.tabs, result) {
                    self.close_offered_tabs(offer, context);
                }
            }
            Review::Single(single) if single.still_matches(&self.tabs, AppTab::at_risk_draft) => {
                match (result, single.drafts.as_slice()) {
                    (ContentDialogResult::Primary, &[(id, draft)]) => {
                        self.resume_draft(id, draft, context);
                    }
                    (ContentDialogResult::Primary, drafts) => {
                        self.find_reviewed_drafts(drafts.to_vec(), Vec::new(), context);
                    }
                    (ContentDialogResult::Secondary, _) => single.close(self, context),
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::pane_layout::Axis;

    #[test]
    fn unsaved_workspace_edits_are_reviewed_on_tab_and_window_close() {
        let mut tabs = Tabs::default();
        let editor = tabs.insert(AppTab {
            label: "Workspaces".into(),
            page: Page::Workspaces(workspace_view::WorkspacePage::with_tab_changes()),
        });
        let other = tabs.insert(AppTab {
            label: "Settings".into(),
            page: Page::Settings(None),
        });
        for target in [Target::Tab, Target::Pane] {
            let close = Single::capture(&tabs, editor, target, AppTab::at_risk_draft).unwrap();
            assert_eq!(close.drafts, [(editor, Draft::Workspace)]);
            let unrelated = Single::capture(&tabs, other, target, AppTab::at_risk_draft).unwrap();
            assert!(unrelated.drafts.is_empty());
        }
        tabs.set_group_pinned(editor, true);
        let close = Single::capture(&tabs, other, Target::Window, AppTab::at_risk_draft).unwrap();
        assert_eq!(close.drafts, [(editor, Draft::Workspace)]);
        tabs.get_mut(editor).unwrap().page = Page::Workspaces(Default::default());
        assert!(!close.still_matches(&tabs, AppTab::at_risk_draft));
        let clean = Single::capture(&tabs, other, Target::Window, AppTab::at_risk_draft).unwrap();
        assert!(clean.drafts.is_empty());
    }

    #[test]
    fn tab_close_counts_hidden_drafts_and_rejects_a_new_draft_or_neighbor() {
        let mut tabs = Tabs::default();
        let ssh = tabs.insert(Some(4));
        let local = tabs.split(ssh, None, Axis::Columns).unwrap();
        tabs.toggle_zoom();
        assert!(!tabs.visible(ssh));
        let tab = Single::capture(&tabs, local, Target::Tab, |draft| *draft).unwrap();
        assert_eq!(tab.drafts, [(ssh, 4)]);
        let pane = Single::capture(&tabs, local, Target::Pane, |draft| *draft).unwrap();
        assert!(pane.drafts.is_empty());
        *tabs.get_mut(ssh).unwrap() = Some(5);
        assert!(!tab.still_matches(&tabs, |draft| *draft));
        assert!(pane.still_matches(&tabs, |draft| *draft));
        *tabs.get_mut(ssh).unwrap() = Some(4);
        tabs.toggle_zoom();
        tabs.split(local, None, Axis::Rows).unwrap();
        assert!(!tab.still_matches(&tabs, |draft| *draft));
    }

    #[test]
    fn window_close_includes_pinned_tabs_and_invalidates_a_changed_pane_set() {
        let mut tabs = Tabs::default();
        let ssh = tabs.insert(Some(9));
        tabs.set_group_pinned(ssh, true);
        let local = tabs.insert(None);
        let window = Single::capture(&tabs, local, Target::Window, |draft| *draft).unwrap();
        assert_eq!(window.drafts, [(ssh, 9)]);
        assert!(window.still_matches(&tabs, |draft| *draft));
        assert!(Single::capture(&tabs, ssh, Target::Window, |draft| *draft).is_some());
        *tabs.get_mut(ssh).unwrap() = Some(10);
        assert!(!window.still_matches(&tabs, |draft| *draft));
        *tabs.get_mut(ssh).unwrap() = Some(9);
        tabs.insert(None);
        assert!(!window.still_matches(&tabs, |draft| *draft));
    }

    #[test]
    fn draft_search_targets_only_the_editors_named_in_the_close_request() {
        let mut tabs = Tabs::default();
        let unrelated = tabs.insert(Some(8));
        let first = tabs.insert(Some(8));
        let second = tabs.split(first, Some(8), Axis::Columns).unwrap();
        let local = tabs.split(second, None, Axis::Rows).unwrap();
        let tab = Single::capture(&tabs, local, Target::Tab, |draft| *draft).unwrap();
        assert_eq!(tab.drafts, [(first, 8), (second, 8)]);
        *tabs.get_mut(unrelated).unwrap() = Some(9);
        assert!(tab.still_matches(&tabs, |draft| *draft));
        *tabs.get_mut(second).unwrap() = Some(9);
        assert!(!tab.still_matches(&tabs, |draft| *draft));
    }

    #[test]
    fn a_pinned_split_only_allows_individual_panes_until_the_last_pane() {
        let mut tabs = Tabs::default();
        let ssh = tabs.insert(Some(4));
        let local = tabs.split(ssh, Some(3), Axis::Columns).unwrap();
        let tab = Single::capture(&tabs, ssh, Target::Tab, |draft| *draft).unwrap();
        assert_eq!(tab.drafts.len(), 2);
        tabs.set_group_pinned(ssh, true);
        assert!(!tab.still_matches(&tabs, |draft| *draft));
        let pane = Single::capture(&tabs, ssh, Target::Pane, |draft| *draft).unwrap();
        assert_eq!(pane.drafts, [(ssh, 4)]);
        tabs.remove(local);
        assert!(!pane.still_matches(&tabs, |draft| *draft));
    }
}
