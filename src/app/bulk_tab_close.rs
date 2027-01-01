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
    Workspace,
    Sftp {
        pane: TabId,
        serial: u64,
    },
    Command {
        pane: TabId,
        command: close_review::Command,
    },
}

pub struct Review {
    offer: Offer,
    editors: Vec<(TabId, Editor)>,
}

impl Offer {
    // Profile forms can have unfinished sub-editors even if the outer fields
    // still match the saved profile. Keep only identities, never draft values.
    fn editors(&self, tabs: &Tabs<AppTab>) -> Vec<(TabId, Editor)> {
        let mut editors = Vec::new();
        for tab in tabs.entries() {
            let group = tab.group_id();
            if !self.targets.contains(&group) {
                continue;
            }
            let editor = match &tab.value.page {
                Page::NewProfile(_) | Page::LocalProfile(_) => Editor::Profile,
                Page::QuickConnect(_) => Editor::QuickConnect,
                Page::Workspaces(page) if page.has_tab_changes() => Editor::Workspace,
                Page::Terminal(live) => {
                    // The same pane can hold both editors. Recheck each identity
                    // independently, but keep their entire split group together.
                    let pane = tab.id;
                    if let Some(serial) = live.files.at_risk_draft() {
                        editors.push((group, Editor::Sftp { pane, serial }));
                    }
                    if let Some(command) = live.command_draft_id() {
                        editors.push((group, Editor::Command { pane, command }));
                    }
                    continue;
                }
                _ => continue,
            };
            editors.push((group, editor));
        }
        editors
    }
}

pub(super) fn count_label(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

impl Review {
    pub(super) fn tab_count(&self) -> usize {
        self.offer.targets.len()
    }

    // More than one SSH pane in the same tab can have a stashed draft.
    fn has_editor(&self, group: TabId) -> bool {
        self.editors.iter().any(|(id, _)| *id == group)
    }

    pub(super) fn other_count(&self) -> usize {
        self.offer
            .targets
            .iter()
            .filter(|id| !self.has_editor(**id))
            .count()
    }

    pub(super) fn dialog_detail(&self) -> String {
        let mut profiles = 0;
        let mut quick = 0;
        let mut files = 0;
        let mut commands = 0;
        let mut workspaces = 0;
        for (_, kind) in &self.editors {
            match kind {
                Editor::Profile => profiles += 1,
                Editor::QuickConnect => quick += 1,
                Editor::Sftp { .. } => files += 1,
                Editor::Command { .. } => commands += 1,
                Editor::Workspace => workspaces += 1,
            }
        }
        let names = [
            (profiles, "profile editor"),
            (quick, "Quick Connect form"),
            (files, "SFTP draft"),
            (commands, "command draft"),
            (workspaces, "workspace editor"),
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

    pub(super) fn accepted(
        &self,
        tabs: &Tabs<AppTab>,
        result: ContentDialogResult,
    ) -> Option<Offer> {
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
            self.review_close(close_review::Review::Bulk(Review { offer, editors }));
            return;
        }
        self.close_offered_tabs(offer, context);
    }

    pub(super) fn close_offered_tabs(&mut self, offer: Offer, context: &ComponentContext<Self>) {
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
    fn keep_editors_preserves_unsaved_workspace_changes_and_rechecks_before_discard() {
        let mut tabs = Tabs::default();
        let anchor = tabs.insert(tab(Page::Settings(None)));
        let editor = tabs.insert(tab(Page::Workspaces(
            workspace_view::WorkspacePage::with_tab_changes(),
        )));
        let other = tabs.insert(tab(Page::Settings(None)));
        tabs.select(anchor);
        let offer = Offer::capture(&tabs, Scope::Other).unwrap();
        let review = Review {
            editors: offer.editors(&tabs),
            offer,
        };
        assert_eq!(review.editors, [(editor, Editor::Workspace)]);
        assert!(review.dialog_detail().contains("1 workspace editor"));
        assert!(!review.dialog_detail().contains("SFTP"));
        assert_eq!(
            review
                .accepted(&tabs, ContentDialogResult::Primary)
                .unwrap()
                .targets,
            [other]
        );
        assert_eq!(
            review
                .accepted(&tabs, ContentDialogResult::Secondary)
                .unwrap()
                .targets,
            [editor, other]
        );
        tabs.get_mut(editor).unwrap().page = Page::Workspaces(Default::default());
        assert!(review.offer.editors(&tabs).is_empty());
        assert!(
            review
                .accepted(&tabs, ContentDialogResult::Secondary)
                .is_none()
        );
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

    #[tokio::test]
    async fn keep_editors_preserves_the_whole_split_and_rechecks_command_drafts() {
        let mut tabs = Tabs::default();
        let anchor = tabs.insert(tab(Page::Settings(None)));
        let group = tabs.insert(live_tab("first".into(), Source::Demo, false));
        let pane = tabs
            .split(
                group,
                live_tab("second".into(), Source::Demo, false),
                Axis::Columns,
            )
            .unwrap();
        let other = tabs.insert(tab(Page::Settings(None)));
        tabs.select(anchor);
        let offer = Offer::capture(&tabs, Scope::Other).unwrap();
        assert!(offer.editors(&tabs).is_empty());
        let edit = |tabs: &mut Tabs<AppTab>, id, generation, text: &str| {
            let Page::Terminal(live) = &mut tabs.get_mut(id).unwrap().page else {
                unreachable!()
            };
            live.connection_generation = generation;
            live.draft.test_edit(text);
        };
        edit(&mut tabs, pane, 7, "private command");
        let mut review = Review {
            editors: offer.editors(&tabs),
            offer,
        };
        assert!(review.dialog_detail().contains("1 command draft"));
        assert!(!review.dialog_detail().contains("private command"));
        assert_eq!(
            review
                .accepted(&tabs, ContentDialogResult::Primary)
                .unwrap()
                .targets,
            [other]
        );
        assert_eq!(
            review
                .accepted(&tabs, ContentDialogResult::Secondary)
                .unwrap()
                .targets,
            [group, other]
        );

        // Neither button authorizes closing against different edits or a new login.
        for (generation, text) in [(7, "changed"), (8, "changed"), (8, "")] {
            edit(&mut tabs, pane, generation, text);
            for action in [ContentDialogResult::Primary, ContentDialogResult::Secondary] {
                assert!(review.accepted(&tabs, action).is_none());
            }
            review.editors = review.offer.editors(&tabs);
        }
        assert!(review.editors.is_empty());

        edit(&mut tabs, group, 7, "one");
        edit(&mut tabs, pane, 8, "two");
        review.editors = review.offer.editors(&tabs);
        review
            .editors
            .push((group, Editor::Sftp { pane, serial: 1 }));
        assert!(
            review
                .dialog_detail()
                .contains("1 SFTP draft and 2 command drafts")
        );
        assert!(review.dialog_detail().contains("remaining 1 tab"));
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
