use super::*;
use bulk_tab_close::{Offer, Offers, Scope};

use tab_title::RENAME_TAB as RENAME;
const PIN: &str = "Pin tab";
const UNPIN: &str = "Unpin tab";
const SHOW_ALERTS: &str = "Show tab alerts";
const CLOSE: &str = "Close tab";

#[derive(Default)]
pub(super) struct Bindings {
    strip: Vec<(TabId, bool)>,
    by_tab: BTreeMap<TabId, Binding>,
}

impl Bindings {
    pub(super) fn refresh(
        &mut self,
        tabs: &Tabs<AppTab>,
        headers: &[&w11term::tabs::Tab<AppTab>],
        context: &ViewContext<TerminalApp>,
    ) {
        let strip = bulk_tab_close::strip_order(tabs, headers);
        let reordered = self.strip != strip;
        if reordered {
            self.by_tab
                .retain(|&id, _| strip.iter().any(|&(group, _)| id == group));
        }
        for tab in headers {
            let group = tab.group_id();
            let pane = match &tab.value.page {
                Page::Terminal(live) => Some(pane_menu::Offer::capture(live)),
                _ => None,
            };
            let previous = self.by_tab.get(&group);
            // A focus or session change can replace the pane actions even
            // when the order, pinned tabs and close offers are unchanged.
            let offers = if let Some(binding) = previous.filter(|_| !reordered) {
                if binding.pane == pane {
                    continue;
                }
                Rc::clone(&binding.offers)
            } else {
                let offers = Scope::ALL.map(|scope| Offer::from_header(&strip, group, scope));
                if previous.is_some_and(|b| b.pane == pane && *b.offers == offers) {
                    continue;
                }
                Rc::new(offers)
            };
            self.by_tab
                .insert(group, Binding::new(group, pane, offers, context));
        }
        self.strip = strip;
    }
}

struct Binding {
    // WinUI can deliver a click after the strip has changed.
    // Keep the targets that went with the displayed menu.
    pane: Option<pane_menu::Offer>,
    offers: Rc<Offers>,
    callback: Callback<String>,
}

impl Binding {
    fn new(
        group: TabId,
        pane: Option<pane_menu::Offer>,
        offers: Rc<Offers>,
        context: &ViewContext<TerminalApp>,
    ) -> Self {
        let actions = Rc::clone(&offers);
        let target = pane.clone();
        let callback = context.callback(move |label: String| {
            Scope::from_label(&label).map_or_else(
                || Message::TabHeaderMenu(group, target.clone(), label),
                |scope| scope.action(&actions),
            )
        });
        Self {
            pane,
            offers,
            callback,
        }
    }
}

impl TerminalApp {
    pub(super) fn tab_header_menu(
        &self,
        group: TabId,
        page: &Page,
        window_items: &[MenuItem; 2],
    ) -> Menu {
        let pinned = self.tabs.group_is_pinned(group);
        let bindings = self.tab_header_bindings.borrow();
        let binding = &bindings.by_tab[&group];
        let mut items = Vec::new();
        if let Page::Terminal(live) = page {
            items.extend([
                self.binding_menu("rename", RENAME, KeyAction::RenameTab),
                self.duplicate_tab_item_for(Some(group), DuplicateTabDestination::Tab),
                self.duplicate_tab_item_for(Some(group), DuplicateTabDestination::Window),
                tab_colors::menu(true, self.tabs.group_color(group)),
                MenuItem::item("pin", if pinned { UNPIN } else { PIN }),
            ]);
            items.extend(window_items.iter().cloned());
            if let Some(offer) = &binding.pane {
                offer.append(live, &mut items);
            }
        }
        if matches!(page, Page::Terminal(_) | Page::HostGroup(_)) {
            items.push(MenuItem::item("attention", SHOW_ALERTS));
            items.push(MenuItem::separator("close-separator"));
        }
        let action = KeyAction::MoveTabToPosition;
        items.push(self.binding_menu_enabled(
            "tab-position",
            action.binding().label,
            action,
            self.tabs.can_reposition(group),
        ));
        items.push(command_menu_item("close", CLOSE, !pinned));
        items.extend(
            Scope::ALL
                .into_iter()
                .zip(binding.offers.iter())
                .map(|(scope, offer)| {
                    command_menu_item(scope.label(), scope.label(), offer.is_some())
                }),
        );
        Menu::new(items, binding.callback.clone())
    }

    pub(super) fn tab_header_action(
        &mut self,
        group: TabId,
        pane: Option<pane_menu::Offer>,
        label: &str,
        context: &ComponentContext<Self>,
    ) {
        let Some(entry) = tab_title::switcher_leaf(&self.tabs.headers(), group) else {
            return;
        };
        if label.split("    ").next() == Some(KeyAction::MoveTabToPosition.binding().label) {
            self.open_tab_positions(group, context);
            return;
        }
        if label == CLOSE {
            self.close_user_tab(entry, context);
            return;
        }
        if let Some(offer) = pane
            && let Some(action) = offer.action(label)
        {
            self.listed_pane_action(entry, offer.pane, action, context);
            return;
        }
        let page = self.tabs.get(entry).map(|tab| &tab.page);
        if label == SHOW_ALERTS && matches!(page, Some(Page::Terminal(_) | Page::HostGroup(_))) {
            self.handle_attention(
                attention::Action::Open(attention::InboxScope::Tab(group)),
                context,
            );
            return;
        }
        if !matches!(page, Some(Page::Terminal(_))) {
            return;
        }
        if let Some(window) = tab_windows::menu_window(label) {
            self.move_tab_group_to_window(group, Some(window), context);
            return;
        }
        match label.split("    ").next().unwrap_or(label) {
            RENAME => self.edit_tab_title(tab_title::Action::ShowGroup(group), context),
            action @ (PIN | UNPIN) => {
                self.set_tab_pinned(group, action == PIN, context);
            }
            tab_windows::NEW_WINDOW_LABEL => self.move_tab_group_to_window(group, None, context),
            label if label == KeyAction::DuplicateTabLayout.binding().label => {
                self.duplicate_tab_from_menu(group, DuplicateTabDestination::Tab, context);
            }
            label if label == KeyAction::DuplicateTabLayoutInNewWindow.binding().label => {
                self.duplicate_tab_from_menu(group, DuplicateTabDestination::Window, context);
            }
            label => {
                if let Some(color) = tab_colors::from_menu(label) {
                    self.set_tab_color(group, color);
                }
            }
        }
    }

    pub(super) fn set_tab_pinned(
        &mut self,
        group: TabId,
        pinned: bool,
        context: &ComponentContext<Self>,
    ) -> bool {
        let changed = self.tabs.set_group_pinned(group, pinned);
        if changed {
            self.sync_selection(context);
            self.refresh_open_commands();
        }
        changed
    }

    pub(super) fn duplicate_tab_from_menu(
        &mut self,
        group: TabId,
        destination: DuplicateTabDestination,
        context: &ComponentContext<Self>,
    ) {
        self.window_error = self
            .duplicate_tab_layout(group, destination, context)
            .err()
            .map(|error| format!("Couldn’t duplicate tab layout. {error:#}"));
    }
}
