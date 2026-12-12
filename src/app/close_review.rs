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
}

// Snapshot the exact loss boundary. Closing a pane never needs permission
// to discard drafts held by its neighbors, even when the tab is zoomed.
#[derive(Debug, PartialEq, Eq)]
pub struct Single {
    target: Target,
    entry: TabId,
    group: TabId,
    panes: Vec<TabId>,
    drafts: Vec<(TabId, u64)>,
}

impl AppTab {
    pub(super) fn at_risk_draft(&self) -> Option<u64> {
        match &self.page {
            Page::Terminal(live) => live.files.at_risk_draft(),
            _ => None,
        }
    }
}

impl Single {
    fn capture<T>(
        tabs: &Tabs<T>,
        entry: TabId,
        target: Target,
        draft: fn(&T) -> Option<u64>,
    ) -> Option<Self> {
        let group = tabs.group_id(entry)?;
        let layout = tabs.group_layout(group)?;
        let split = matches!(layout, w11term::pane_layout::Layout::Split { .. });
        if tabs.group_is_pinned(group) && (target == Target::Tab || !split) {
            return None;
        }
        let panes = match target {
            Target::Pane => vec![entry],
            Target::Tab => layout.leaves(),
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

    fn still_matches<T>(&self, tabs: &Tabs<T>, draft: fn(&T) -> Option<u64>) -> bool {
        Self::capture(tabs, self.entry, self.target, draft).as_ref() == Some(self)
    }

    fn close(&self, app: &mut TerminalApp, context: &ComponentContext<TerminalApp>) {
        match self.target {
            Target::Pane => app.close_pane_entry(self.entry, context),
            Target::Tab => app.close_tab_with_history(self.entry, context),
        }
    }
}

impl Review {
    pub(super) fn dialog(self: &Arc<Self>, context: &ViewContext<TerminalApp>) -> View {
        let (title, detail, discard, keep) = match self.as_ref() {
            Self::Bulk(bulk) => {
                let count = count_label(bulk.tab_count(), "tab");
                (
                    format!("Close {count}?"),
                    bulk.dialog_detail(),
                    format!("Close {count}"),
                    bulk.other_count() > 0,
                )
            }
            Self::Single(single) => {
                let title = match single.target {
                    Target::Pane => "Close this pane?",
                    Target::Tab => "Close this tab?",
                };
                let drafts = count_label(single.drafts.len(), "unsaved SFTP draft");
                let detail = if single.panes.len() > 1 {
                    format!(
                        "Closing all {} panes will discard {drafts}.",
                        single.panes.len()
                    )
                } else {
                    format!("Closing will discard {drafts}.")
                };
                (title.into(), detail, "Discard and close".into(), false)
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
        if keep {
            dialog = dialog.primary_button_text("Keep editors");
        }
        dialog.content(
            TextBlock::new()
                .text(detail)
                .text_wrapping(TextWrapping::Wrap),
        )
    }
}

impl TerminalApp {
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
            Review::Single(single)
                if result == ContentDialogResult::Secondary
                    && single.still_matches(&self.tabs, AppTab::at_risk_draft) =>
            {
                single.close(self, context)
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
