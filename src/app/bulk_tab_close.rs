use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Scope {
    Other,
    Left,
    Right,
}

pub(super) type Offers = [Option<Offer>; Scope::ALL.len()];

impl Scope {
    pub(super) const ALL: [Self; 3] = [Self::Other, Self::Left, Self::Right];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Other => "Close other tabs",
            Self::Left => "Close tabs to the left",
            Self::Right => "Close tabs to the right",
        }
    }

    pub(super) fn from_label(label: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|scope| scope.label() == label)
    }

    pub(super) fn offered(self, offers: &Offers) -> Option<&Offer> {
        offers.iter().flatten().find(|offer| offer.scope == self)
    }

    pub(super) fn action(self, offers: &Offers) -> Message {
        self.offered(offers)
            .cloned()
            .map_or(Message::ControlIdle, Message::CloseTabs)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Origin {
    ActiveTab,
    TabHeader,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Offer {
    scope: Scope,
    anchor: TabId,
    origin: Origin,
    targets: Vec<TabId>,
}

pub(super) fn strip_order<T>(
    tabs: &Tabs<T>,
    headers: &[&w11term::tabs::Tab<T>],
) -> Vec<(TabId, bool)> {
    headers
        .iter()
        .map(|tab| {
            let group = tab.group_id();
            (group, tabs.group_is_pinned(group))
        })
        .collect()
}

impl Offer {
    fn capture<T>(tabs: &Tabs<T>, scope: Scope) -> Option<Self> {
        Self::capture_from(
            &strip_order(tabs, &tabs.headers()),
            tabs.active_group_id()?,
            scope,
            Origin::ActiveTab,
        )
    }

    pub(super) fn from_header(
        strip: &[(TabId, bool)],
        anchor: TabId,
        scope: Scope,
    ) -> Option<Self> {
        Self::capture_from(strip, anchor, scope, Origin::TabHeader)
    }

    fn capture_from(
        strip: &[(TabId, bool)],
        anchor: TabId,
        scope: Scope,
        origin: Origin,
    ) -> Option<Self> {
        let anchor_index = strip.iter().position(|&(group, _)| group == anchor)?;
        let candidates = match scope {
            Scope::Other => strip,
            Scope::Left => &strip[..anchor_index],
            Scope::Right => &strip[anchor_index + 1..],
        };
        let targets: Vec<_> = candidates
            .iter()
            .filter_map(|&(group, pinned)| (group != anchor && !pinned).then_some(group))
            .collect();
        (!targets.is_empty()).then_some(Self {
            scope,
            anchor,
            origin,
            targets,
        })
    }

    fn still_matches<T>(&self, tabs: &Tabs<T>) -> bool {
        if self.origin == Origin::ActiveTab && tabs.active_group_id() != Some(self.anchor) {
            return false;
        }
        Self::capture_from(
            &strip_order(tabs, &tabs.headers()),
            self.anchor,
            self.scope,
            self.origin,
        )
        .as_ref()
            == Some(self)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Editor {
    Profile,
    QuickConnect,
    Sftp { pane: TabId, serial: u64 },
}

pub struct Review {
    offer: Offer,
    editors: Vec<(TabId, Editor)>,
}

impl Offer {
    // Profile forms can have unfinished sub-editors even if the outer fields
    // still match the saved profile. Keep only identities, never draft values.
    fn editors(&self, tabs: &Tabs<AppTab>) -> Vec<(TabId, Editor)> {
        tabs.entries()
            .iter()
            .filter_map(|tab| {
                let group = tab.group_id();
                if !self.targets.contains(&group) {
                    return None;
                }
                let editor = match &tab.value.page {
                    Page::NewProfile(_) | Page::LocalProfile(_) => Editor::Profile,
                    Page::QuickConnect(_) => Editor::QuickConnect,
                    Page::Terminal(live) => Editor::Sftp {
                        pane: tab.id,
                        serial: live.files.at_risk_draft()?,
                    },
                    _ => return None,
                };
                Some((group, editor))
            })
            .collect()
    }
}

fn count_label(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

impl Review {
    // More than one SSH pane in the same tab can have a stashed draft.
    fn has_editor(&self, group: TabId) -> bool {
        self.editors.iter().any(|(id, _)| *id == group)
    }

    fn other_count(&self) -> usize {
        self.offer
            .targets
            .iter()
            .filter(|id| !self.has_editor(**id))
            .count()
    }

    fn dialog_detail(&self) -> String {
        let profiles = self
            .editors
            .iter()
            .filter(|(_, kind)| *kind == Editor::Profile)
            .count();
        let quick = self
            .editors
            .iter()
            .filter(|(_, kind)| *kind == Editor::QuickConnect)
            .count();
        let files = self.editors.len() - profiles - quick;
        let names = [
            (profiles, "profile editor"),
            (quick, "Quick Connect form"),
            (files, "SFTP draft"),
        ]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, name)| count_label(n, name))
        .collect::<Vec<_>>()
        .join(" and ");
        let mut detail = format!("This will close {names}. Unsaved changes will be lost.");
        let others = self.other_count();
        if others != 0 {
            detail.push_str(&format!(
                " Choose Keep editors to close only the remaining {}.",
                count_label(others, "tab")
            ));
        }
        detail
    }

    pub(super) fn dialog(self: &Arc<Self>, context: &ViewContext<TerminalApp>) -> View {
        let review = self.clone();
        let count = count_label(self.offer.targets.len(), "tab");
        let mut dialog = ContentDialog::new()
            .title(format!("Close {count}?"))
            .secondary_button_text(format!("Close {count}"))
            .close_button_text("Cancel")
            .is_open(true)
            .on_closed(
                context.callback(move |result| Message::BulkCloseReviewed(review.clone(), result)),
            );
        if self.other_count() > 0 {
            dialog = dialog.primary_button_text("Keep editors");
        }
        dialog.content(
            TextBlock::new()
                .text(self.dialog_detail())
                .text_wrapping(TextWrapping::Wrap),
        )
    }

    fn accepted(&self, tabs: &Tabs<AppTab>, result: ContentDialogResult) -> Option<Offer> {
        if !self.offer.still_matches(tabs) || self.offer.editors(tabs) != self.editors {
            return None;
        }
        let mut offer = self.offer.clone();
        match result {
            ContentDialogResult::Primary => offer.targets.retain(|id| !self.has_editor(*id)),
            ContentDialogResult::Secondary => {}
            _ => return None,
        }
        (!offer.targets.is_empty()).then_some(offer)
    }
}

impl TerminalApp {
    pub(super) fn active_close_offers(&self) -> Offers {
        let strip = strip_order(&self.tabs, &self.tabs.headers());
        let anchor = self.tabs.active_group_id();
        Scope::ALL.map(|scope| Offer::capture_from(&strip, anchor?, scope, Origin::ActiveTab))
    }

    pub(super) fn bulk_close_offer(&self, scope: Scope) -> Option<Offer> {
        Offer::capture(&self.tabs, scope)
    }

    pub(super) fn close_tabs_from_offer(&mut self, offer: Offer, context: &ComponentContext<Self>) {
        // An open menu may outlive its selection or a change to the tab strip.
        if !offer.still_matches(&self.tabs) || !self.can_open_window_dialog() {
            return;
        }
        let editors = offer.editors(&self.tabs);
        if !editors.is_empty() {
            self.bulk_close_review = Some(Arc::new(Review { offer, editors }));
            self.keyboard.set_modal(true);
            return;
        }
        self.close_offered_tabs(offer, context);
    }

    pub(super) fn finish_bulk_close(
        &mut self,
        review: Arc<Review>,
        result: ContentDialogResult,
        context: &ComponentContext<Self>,
    ) {
        if self
            .bulk_close_review
            .take_if(|open| Arc::ptr_eq(open, &review))
            .is_none()
        {
            return;
        }
        self.keyboard.set_modal(false);
        if let Some(id) = self.tabs.active_id() {
            self.connection_ui(id);
        }
        if self.can_open_window_dialog()
            && let Some(offer) = review.accepted(&self.tabs, result)
        {
            self.close_offered_tabs(offer, context);
        }
    }

    fn close_offered_tabs(&mut self, offer: Offer, context: &ComponentContext<Self>) {
        let headers = self.tabs.headers();
        let entries: Vec<_> = headers
            .iter()
            .filter(|tab| offer.targets.contains(&tab.group_id()))
            .map(|tab| (tab.group_id(), tab.id))
            .collect();
        let anchor = tab_title::switcher_leaf(&headers, offer.anchor);
        for &(group, _) in &entries {
            self.remember_closed_tab(group);
        }
        // The clicked tab takes focus when the current selection is closing.
        if self
            .tabs
            .active_group_id()
            .is_some_and(|group| offer.targets.contains(&group))
            && let Some(anchor) = anchor
        {
            self.tabs.select(anchor);
        }
        self.close_tabs(entries.into_iter().map(|(_, id)| id), context);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(page: Page) -> AppTab {
        AppTab {
            page,
            label: String::new(),
        }
    }

    #[test]
    fn review_counts_only_targeted_editors_and_keeps_them_out_of_partial_closes() {
        let mut tabs = Tabs::default();
        let pin = tabs.insert(tab(Page::LocalProfile(Default::default())));
        tabs.set_group_pinned(pin, true);
        let anchor = tabs.insert(tab(Page::QuickConnect(Default::default())));
        let ssh = tabs.insert(tab(Page::NewProfile(Default::default())));
        let settings = tabs.insert(tab(Page::Settings(None)));
        let local = tabs.insert(tab(Page::LocalProfile(Default::default())));
        let quick = tabs.insert(tab(Page::QuickConnect(Default::default())));
        tabs.select(anchor);
        let offer = Offer::capture(&tabs, Scope::Other).unwrap();
        let review = Review {
            editors: offer.editors(&tabs),
            offer,
        };
        assert!(
            review
                .dialog_detail()
                .contains("2 profile editors and 1 Quick Connect form")
        );
        assert_eq!(
            review
                .accepted(&tabs, ContentDialogResult::Primary)
                .unwrap()
                .targets,
            [settings]
        );
        assert_eq!(
            review
                .accepted(&tabs, ContentDialogResult::Secondary)
                .unwrap()
                .targets,
            [ssh, settings, local, quick]
        );
        assert!(review.accepted(&tabs, ContentDialogResult::None).is_none());
        tabs.set_group_pinned(local, true);
        assert!(
            review
                .accepted(&tabs, ContentDialogResult::Secondary)
                .is_none()
        );
    }

    #[test]
    fn two_sftp_drafts_in_one_split_preserve_one_tab_and_recheck_each_pane() {
        let mut tabs = Tabs::default();
        let anchor = tabs.insert(tab(Page::Settings(None)));
        let split = tabs.insert(tab(Page::Settings(None)));
        let other = tabs.insert(tab(Page::Settings(None)));
        tabs.select(anchor);
        let offer = Offer::capture(&tabs, Scope::Right).unwrap();
        let review = Review {
            editors: vec![
                (
                    split,
                    Editor::Sftp {
                        pane: 10,
                        serial: 1,
                    },
                ),
                (
                    split,
                    Editor::Sftp {
                        pane: 11,
                        serial: 1,
                    },
                ),
            ],
            offer,
        };
        assert_eq!(review.other_count(), 1);
        assert!(review.has_editor(split));
        assert!(!review.has_editor(other));
        assert!(review.dialog_detail().contains("2 SFTP drafts"));
        assert!(review.dialog_detail().contains("remaining 1 tab"));
        assert!(
            review
                .accepted(&tabs, ContentDialogResult::Secondary)
                .is_none()
        );
    }

    #[test]
    fn an_editor_that_changes_kind_invalidates_the_review_even_with_the_same_tab_id() {
        let mut tabs = Tabs::default();
        let anchor = tabs.insert(tab(Page::Settings(None)));
        let id = tabs.insert(tab(Page::QuickConnect(Default::default())));
        let offer =
            Offer::from_header(&strip_order(&tabs, &tabs.headers()), anchor, Scope::Right).unwrap();
        let review = Review {
            editors: offer.editors(&tabs),
            offer,
        };
        assert!(
            review
                .accepted(&tabs, ContentDialogResult::Primary)
                .is_none()
        );
        assert!(!review.dialog_detail().contains("Keep editors"));
        tabs.get_mut(id).unwrap().page = Page::NewProfile(Default::default());
        assert!(
            review
                .accepted(&tabs, ContentDialogResult::Secondary)
                .is_none()
        );
    }

    #[test]
    fn scope_follows_strip_order_and_skips_pins_and_the_selected_tab() {
        let mut tabs = Tabs::default();
        let earlier = tabs.insert("earlier");
        let anchor = tabs.insert("anchor");
        let later = tabs.insert("later");
        let pinned = tabs.insert("pinned");
        tabs.set_group_pinned(pinned, true);
        tabs.select(anchor);
        assert_eq!(
            Offer::capture(&tabs, Scope::Other).unwrap().targets,
            [earlier, later]
        );
        assert_eq!(
            Offer::capture(&tabs, Scope::Left).unwrap().targets,
            [earlier]
        );
        assert_eq!(
            Offer::capture(&tabs, Scope::Right).unwrap().targets,
            [later]
        );
        tabs.select(later);
        assert!(Offer::capture(&tabs, Scope::Right).is_none());
        tabs.select(earlier);
        assert!(Offer::capture(&tabs, Scope::Left).is_none());
    }

    #[test]
    fn close_left_rechecks_the_clicked_boundary_when_a_tab_moves_across_it() {
        let mut tabs = Tabs::default();
        let left = tabs.insert("left");
        let anchor = tabs.insert("anchor");
        let right = tabs.insert("right");
        let strip = strip_order(&tabs, &tabs.headers());
        let offers = Scope::ALL.map(|scope| Offer::from_header(&strip, anchor, scope));
        let scope = Scope::from_label("Close tabs to the left").unwrap();
        let Message::CloseTabs(offer) = scope.action(&offers) else {
            panic!("missing left offer")
        };
        assert_eq!(offer.targets, [left]);
        assert!(offer.still_matches(&tabs));
        assert!(tabs.reorder(&[left, right, anchor]));
        assert!(!offer.still_matches(&tabs));
    }

    #[test]
    fn a_stale_offer_never_closes_new_tabs_or_tabs_that_have_been_pinned() {
        let mut tabs = Tabs::default();
        let anchor = tabs.insert("anchor");
        let later = tabs.insert("later");
        tabs.select(anchor);
        let offer = Offer::capture(&tabs, Scope::Other).unwrap();
        assert!(offer.still_matches(&tabs));
        let new = tabs.insert("new");
        assert!(!offer.still_matches(&tabs));
        tabs.select(anchor);
        assert!(!offer.still_matches(&tabs));
        tabs.set_group_pinned(new, true);
        assert!(offer.still_matches(&tabs));
        tabs.set_group_pinned(later, true);
        assert!(!offer.still_matches(&tabs));
    }

    #[test]
    fn a_header_offer_uses_the_named_tab_and_rechecks_the_original_targets() {
        let mut tabs = Tabs::default();
        let left = tabs.insert("left");
        let anchor = tabs.insert("anchor");
        let right = tabs.insert("right");
        let pinned = tabs.insert("pinned");
        tabs.set_group_pinned(pinned, true);
        tabs.select(left);
        let strip = strip_order(&tabs, &tabs.headers());
        let to_the_right = Offer::from_header(&strip, anchor, Scope::Right).unwrap();
        assert_eq!(to_the_right.targets, [right]);
        assert_eq!(
            Offer::from_header(&strip, anchor, Scope::Other)
                .unwrap()
                .targets,
            [left, right]
        );
        assert!(Offer::from_header(&strip, right, Scope::Right).is_none());
        tabs.select(right);
        assert!(to_the_right.still_matches(&tabs));
        tabs.insert("new");
        assert!(!to_the_right.still_matches(&tabs));
        tabs.remove_group(anchor);
        assert!(!to_the_right.still_matches(&tabs));
    }
}
