use super::*;
use crate::input::SessionSearchKey;
use std::cell::Ref;
use w11term::durable::{Backend, DiscoveredSession, DurableReference};
use w11term::ssh::{DurableAction, DurablePhase};

const PER_PAGE: usize = 32;

#[derive(Default)]
pub(super) struct Browser {
    query: String,
    fuzzy: bool,
    show_help: bool,
    pub(super) query_revision: u64,
    page: usize,
    // Position in the filtered, ranked result list, never in the SSH reply.
    selected: Option<(ListVersion, usize)>,
    target: ElementRef<Button>,
    revealed: Cell<Option<(ListVersion, usize)>>,
    input: ElementRef<TextBox>,
    cached: RefCell<Option<Matches>>,
}

struct Matches {
    listing: Arc<[DiscoveredSession]>,
    indices: Vec<usize>,
}

impl Browser {
    fn version(&self, listing: u64) -> ListVersion {
        ListVersion {
            listing,
            query: self.query_revision,
        }
    }

    fn set_query(&mut self, query: String) {
        if self.query != query {
            self.query = query;
            self.invalidate_matches();
        }
    }

    fn set_fuzzy(&mut self, enabled: bool) {
        if self.fuzzy != enabled {
            self.fuzzy = enabled;
            self.invalidate_matches();
        }
    }

    fn invalidate_matches(&mut self) {
        self.query_revision = self.query_revision.wrapping_add(1);
        self.set_page(0);
        self.cached.get_mut().take();
    }

    fn set_page(&mut self, page: usize) {
        self.selected = None;
        self.page = page;
    }

    fn selection(&self, version: ListVersion) -> Option<usize> {
        self.selected
            .filter(|(v, _)| *v == version)
            .map(|(_, index)| index)
    }

    fn search_key(
        &mut self,
        listing: &Arc<[DiscoveredSession]>,
        version: ListVersion,
        key: SessionSearchKey,
    ) -> Option<DurableReference> {
        let selected = self.selection(version);
        if key == SessionSearchKey::Attach {
            return match selected {
                Some(position) => {
                    let index = *self.matches(listing).indices.get(position)?;
                    Some(listing.get(index)?.reference.clone())
                }
                None => self.unique(listing),
            };
        }
        let last = self.matches(listing).indices.len().checked_sub(1)?;
        let first = self.page.min(last / PER_PAGE) * PER_PAGE;
        let position = match key {
            SessionSearchKey::Previous => {
                selected.map_or((first + PER_PAGE - 1).min(last), |i| i.saturating_sub(1))
            }
            SessionSearchKey::Next => selected.map_or(first, |i| (i + 1).min(last)),
            SessionSearchKey::PageUp => selected.unwrap_or(first).saturating_sub(PER_PAGE),
            SessionSearchKey::PageDown => (selected.unwrap_or(first) + PER_PAGE).min(last),
            SessionSearchKey::ClearSelection => {
                self.selected = None;
                return None;
            }
            SessionSearchKey::Attach => unreachable!(),
        };
        self.selected = Some((version, position));
        self.page = position / PER_PAGE;
        None
    }

    fn matches(&self, listing: &Arc<[DiscoveredSession]>) -> Ref<'_, Matches> {
        if !self
            .cached
            .borrow()
            .as_ref()
            .is_some_and(|m| Arc::ptr_eq(&m.listing, listing))
        {
            let indices = self.match_indices(listing);
            self.cached.replace(Some(Matches {
                listing: listing.clone(),
                indices,
            }));
        }
        Ref::map(self.cached.borrow(), |cached| cached.as_ref().unwrap())
    }

    fn match_indices(&self, listing: &[DiscoveredSession]) -> Vec<usize> {
        if self.fuzzy {
            let query = command_palette::query::Query::names_and_details(&self.query);
            if query.is_empty() {
                return (0..listing.len()).collect();
            }
            let mut ranked: Vec<_> = listing
                .iter()
                .enumerate()
                .filter_map(|(index, entry)| {
                    let rank = query.rank_text_fields(search_fields(entry).into_iter())?;
                    Some((rank, index))
                })
                .collect();
            ranked.sort_unstable();
            ranked.into_iter().map(|(_, index)| index).collect()
        } else {
            let needle = self.query.to_lowercase();
            listing
                .iter()
                .enumerate()
                .filter_map(|(index, entry)| {
                    let found = needle.is_empty()
                        || search_fields(entry)
                            .iter()
                            .any(|(field, _)| field.to_lowercase().contains(&needle));
                    found.then_some(index)
                })
                .collect()
        }
    }

    fn unique(&self, listing: &Arc<[DiscoveredSession]>) -> Option<DurableReference> {
        if self.query.trim().is_empty() {
            return None;
        }
        let matches = self.matches(listing);
        let [index] = matches.indices.as_slice() else {
            return None;
        };
        Some(listing[*index].reference.clone())
    }
}

fn search_fields(entry: &DiscoveredSession) -> [(&str, bool); 5] {
    [
        (&entry.display_name, true),
        (&entry.reference.name, false),
        (backend_name(entry.reference.backend), false),
        (&entry.command, true),
        (&entry.directory, false),
    ]
}

fn backend_name(backend: Backend) -> &'static str {
    match backend {
        Backend::Zmx => "zmx",
        Backend::Tmux => "tmux",
        Backend::Herdr => "Herdr",
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ListVersion {
    listing: u64,
    query: u64,
}

pub enum Action {
    Discover { name: String, herdr: bool },
    Query(TabId, String),
    Fuzzy(TabId, bool),
    ToggleSearchHelp(TabId),
    Focus(TabId, u8),
    Reveal(TabId, ListVersion, usize),
    Page(TabId, ListVersion, usize),
    Pick(TabId, ListVersion, DurableAction),
}

pub(super) fn discovery_tab(
    name: String,
    mut options: SshOptions,
    preferences: impl Into<PanePreferences>,
    saved: Option<DurableReference>,
    herdr: bool,
) -> AppTab {
    options.enable_discovery();
    let size = TerminalSize::default();
    let source = Source::Ssh(options.clone());
    let session = match saved {
        Some(reference) => {
            Session::start_durable(source.clone(), size, preferences, None, Some(reference))
        }
        None if herdr => Session::discover_herdr(options, size, preferences),
        None => Session::discover_durable(options, size, preferences),
    };
    let mut tab = live_tab_for_session(name.clone(), source, session).with_profile(Some(name));
    if let Page::Terminal(live) = &mut tab.page {
        live.discovery = Some(Browser::default());
    }
    tab
}

pub(super) fn discovery_view(
    id: TabId,
    tab: &LiveTab,
    active: bool,
    keyboard: &KeyboardBridge,
    context: &ViewContext<TerminalApp>,
) -> Option<View> {
    let browser = tab.discovery.as_ref()?;
    let state = tab.session.durable_state()?;
    if !state.phase.is_browser() {
        return None;
    }
    let version = browser.version(state.listing_revision);
    let matches = browser.matches(&state.candidates);
    let count = matches.indices.len();
    let selection = browser
        .selection(version)
        .filter(|&i| i < count && state.phase == DurablePhase::Choosing);
    let target = selection.filter(|_| active).map(|i| (version, i));
    if browser.revealed.replace(target) != target
        && let Some((version, index)) = target
    {
        // The selected row may be on a new page. Reveal it after it mounts,
        // keeping keyboard focus in the search box.
        context
            .sender()
            .send(Message::Discovery(Action::Reveal(id, version, index)));
    }
    let header = vec![
        KeyedView::new(
            "heading",
            TextBlock::new().font_size(24.0).text(format!(
                "{} on {}",
                if state.herdr_browser {
                    "Herdr terminals"
                } else {
                    "Remote sessions"
                },
                source_label(&tab.source)
            )),
        ),
        KeyedView::new(
            "search",
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .children((
                    TextBox::new()
                        .element_ref(&browser.input)
                        .automation_name("Search remote sessions")
                        .automation_help_text("Use Up or Down to select a session, Enter to attach and Escape to clear the selection.")
                        .automation_id(keyboard.session_search_tag(id))
                        .placeholder_text("Search remote sessions")
                        .is_enabled(active)
                        .text(&browser.query)
                        .on_text_changed(
                            context.callback(move |query| {
                                Message::Discovery(Action::Query(id, query))
                            }),
                        ),
                    if active {
                        command_palette::search_help_button(
                            "remote session",
                            browser.show_help,
                            false,
                            context.callback(move |_| {
                                Message::Discovery(Action::ToggleSearchHelp(id))
                            }),
                        )
                    } else {
                        View::empty()
                    },
                )),
        ),
    ];
    let mut rows = vec![
        KeyedView::new(
            "status",
            TextBlock::new()
                .text(&state.detail)
                .text_wrapping(TextWrapping::Wrap),
        ),
        KeyedView::new(
            "controls",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((
                    CheckBox::new()
                        .automation_name("Fuzzy remote session search")
                        .is_enabled(active)
                        .is_checked(browser.fuzzy)
                        .on_is_checked_changed(context.callback(move |enabled| {
                            Message::Discovery(Action::Fuzzy(id, enabled))
                        }))
                        .content("Fuzzy search"),
                    Button::new()
                        .is_enabled(active && state.phase == DurablePhase::Choosing)
                        .on_click(context.callback(move |_| {
                            Message::Discovery(Action::Pick(id, version, DurableAction::Refresh))
                        }))
                        .content("Refresh"),
                )),
        ),
    ];
    if browser.show_help {
        rows.push(KeyedView::new(
            "search-help",
            command_palette::search_guide(
                148.0,
                "Remote session search syntax",
                [
                    "With Fuzzy search on, nghtsh matches Night shift by letters in order.",
                    "^tmux$ selects the tmux backend. tmux | herdr accepts either backend.",
                    "!archive excludes a term. 'build' matches a whole word.",
                    r"Use \ to escape a space or operator, as in ^night\ shift$.",
                    "Use ↑ or ↓ to select a result, Page Up or Page Down to jump, Enter to attach and Esc to clear the selection.",
                ],
            ),
        ));
    }
    if state.phase == DurablePhase::Choosing {
        let summary = match (browser.query.is_empty(), count) {
            (false, 0) => "No matching sessions".into(),
            (false, 1) => "1 match".into(),
            (false, n) => format!("{n} matches"),
            (true, 1) => "1 session".into(),
            (true, n) => format!("{n} sessions"),
        };
        rows.push(KeyedView::new(
            "count",
            TextBlock::new()
                .automation_id("session-search-count")
                .text(summary),
        ));
    }
    let last = count.saturating_sub(1) / PER_PAGE;
    let page = browser.page.min(last);
    if last > 0 {
        for (key, label, target, enabled) in [
            (
                "previous",
                "Previous sessions",
                page.saturating_sub(1),
                page > 0,
            ),
            ("next", "Next sessions", page + 1, page < last),
        ] {
            rows.push(KeyedView::new(
                key,
                Button::new()
                    .is_enabled(active && enabled)
                    .on_click(
                        context.callback(move |_| {
                            Message::Discovery(Action::Page(id, version, target))
                        }),
                    )
                    .content(label),
            ));
        }
    }
    for (position, &index) in matches
        .indices
        .iter()
        .enumerate()
        .skip(page * PER_PAGE)
        .take(PER_PAGE)
    {
        let entry = &state.candidates[index];
        let reference = entry.reference.clone();
        let clients = if entry.clients == 1 {
            "1 client".into()
        } else {
            format!("{} clients", entry.clients)
        };
        let backend = backend_name(reference.backend);
        let name = if reference.backend == Backend::Tmux && entry.display_name != reference.name {
            format!("{} ({})", entry.display_name, reference.name)
        } else {
            entry.display_name.clone()
        };
        let windows = match entry.windows {
            Some(1) => "1 window".into(),
            Some(n) => format!("{n} windows"),
            None => String::new(),
        };
        let label = [
            name.as_str(),
            backend,
            &entry.command,
            &entry.directory,
            &windows,
            if reference.backend == Backend::Herdr {
                ""
            } else {
                &clients
            },
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        let mut button = Button::new()
            .is_enabled(active && state.phase == DurablePhase::Choosing)
            .automation_name(format!("Attach to {label}"))
            .on_click(context.callback(move |_| {
                Message::Discovery(Action::Pick(
                    id,
                    version,
                    DurableAction::Choose(reference.clone()),
                ))
            }));
        if selection == Some(position) {
            button = button
                .element_ref(&browser.target)
                .style(ButtonStyle::Accent)
                .automation_item_status(format!("Selected {} of {count}", position + 1));
        }
        rows.push(KeyedView::new(
            format!(
                "{backend}-{}-{}",
                entry.reference.name, entry.reference.generation
            ),
            button.content(
                TextBlock::new()
                    .text(label)
                    .text_wrapping(TextWrapping::Wrap),
            ),
        ));
    }
    Some(
        Grid::new()
            .margin(16.0)
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                StackPanel::new().spacing(8.0).keyed_children(header),
                ScrollViewer::new().grid_row(1).content(
                    StackPanel::new()
                        .margin(8.0)
                        .spacing(8.0)
                        .keyed_children(rows),
                ),
            )),
    )
}

impl TerminalApp {
    #[cfg(feature = "ui-smoke")]
    pub(super) fn discovery_smoke_step(&mut self, step: u8, context: &ComponentContext<Self>) {
        let id = self.tabs.active_id().unwrap();
        let Page::Terminal(tab) = &self.tabs.get(id).unwrap().page else {
            panic!("expected a terminal")
        };
        let state = tab.session.durable_state();
        let next = match (step, state.as_ref().map(|s| s.phase)) {
            (0, None) => {
                let command = if std::env::var("W11TERM_DISCOVERY_SMOKE").as_deref() == Ok("herdr")
                {
                    "Browse Herdr terminals on fixture"
                } else {
                    "Find sessions on fixture"
                };
                self.update(tab_menu_message(command.into()), context);
                assert_ne!(self.tabs.active_id(), Some(id));
                1
            }
            (1, Some(DurablePhase::Choosing)) => {
                self.split_pane(Axis::Columns, Some("fixture".into()), context);
                assert_ne!(self.tabs.active_id(), Some(id));
                2
            }
            (2, None) if self.focused_pane_rect().is_some() => {
                self.update(Message::PaneNeighbor(Direction::Left), context);
                3
            }
            (3, Some(DurablePhase::Choosing)) => {
                let state = state.unwrap();
                assert!(state.reference.is_none());
                assert_eq!(state.candidates.len(), 1, "{}", state.detail);
                let action = DurableAction::Choose(state.candidates[0].reference.clone());
                let version = tab
                    .discovery
                    .as_ref()
                    .unwrap()
                    .version(state.listing_revision);
                self.update(
                    Message::Discovery(Action::Pick(id, version, action)),
                    context,
                );
                4
            }
            (4, Some(DurablePhase::Attached))
                if tab
                    .session
                    .frames
                    .load()
                    .rows
                    .iter()
                    .any(|row| row.as_str().contains("restore-screen")) =>
            {
                assert_eq!(tab.profile_name.as_deref(), Some("fixture"));
                eprintln!("Host discovery smoke passed");
                self.update(Message::CloseWindow, context);
                return;
            }
            (_, Some(DurablePhase::Failed | DurablePhase::Unavailable | DurablePhase::Missing)) => {
                panic!("Discovery smoke failed: {}", state.unwrap().detail)
            }
            _ => step,
        };
        context.spawn_background(move |_| {
            std::thread::sleep(Duration::from_millis(80));
            Message::Smoke(next)
        });
    }
    pub(super) fn discovery_menu(&self) -> MenuItem {
        let hosts: Vec<_> = self
            .catalog
            .profile_order
            .iter()
            .filter(|name| {
                self.catalog
                    .profiles
                    .get(*name)
                    .is_some_and(|options| !options.player.rustmush)
            })
            .flat_map(|name| {
                [
                    MenuItem::item(
                        format!("discover-{name}"),
                        format!("Find sessions on {name}"),
                    ),
                    MenuItem::item(
                        format!("herdr-{name}"),
                        format!("Browse Herdr terminals on {name}"),
                    ),
                ]
            })
            .collect();
        if hosts.is_empty() {
            MenuItem::disabled("discover", "Find remote sessions (no SSH shell profiles)")
        } else {
            MenuItem::submenu("discover", "Find remote sessions", hosts)
        }
    }
    pub(super) fn discovery_action(&mut self, action: Action, context: &ComponentContext<Self>) {
        let id = match &action {
            Action::Discover { name, herdr } => {
                if let Some(options) = self
                    .catalog
                    .profiles
                    .get(name)
                    .filter(|o| !o.player.rustmush)
                {
                    let preferences = self.appearance.read().unwrap().pane_preferences();
                    self.insert_tab(
                        discovery_tab(name.clone(), options.clone(), preferences, None, *herdr),
                        context,
                    );
                }
                return;
            }
            Action::Page(id, ..)
            | Action::Reveal(id, ..)
            | Action::Pick(id, ..)
            | Action::Query(id, _)
            | Action::Fuzzy(id, _)
            | Action::ToggleSearchHelp(id)
            | Action::Focus(id, _) => *id,
        };
        if !self.discovery_input_available(id) {
            return;
        }
        let Some(AppTab {
            page: Page::Terminal(live),
            ..
        }) = self.tabs.get_mut(id)
        else {
            return;
        };
        let Some(browser) = &mut live.discovery else {
            return;
        };
        let Some(state) = live.session.durable_state() else {
            return;
        };
        match action {
            Action::Query(_, text) => {
                browser.set_query(text);
                self.connection_ui(id);
            }
            Action::Fuzzy(_, enabled) => {
                browser.set_fuzzy(enabled);
                self.connection_ui(id);
            }
            Action::ToggleSearchHelp(_) => {
                browser.show_help = !browser.show_help;
            }
            Action::Focus(_, attempt) => {
                let sender = context.sender();
                let queued = browser.input.request_focus_result(move |result| {
                    if !result.unwrap_or(false) && attempt < 4 {
                        sender.send(Message::Discovery(Action::Focus(id, attempt + 1)));
                    }
                });
                if !queued && attempt < 4 {
                    context.spawn_background(move |_| {
                        std::thread::sleep(Duration::from_millis(20));
                        Message::Discovery(Action::Focus(id, attempt + 1))
                    });
                }
            }
            Action::Page(_, version, page) => {
                if version == browser.version(state.listing_revision) {
                    browser.set_page(page);
                }
            }
            Action::Reveal(_, version, index) => {
                if version == browser.version(state.listing_revision)
                    && browser.selection(version) == Some(index)
                {
                    let _ = browser.target.request_bring_into_view();
                }
            }
            Action::Pick(_, version, action) => {
                if version == browser.version(state.listing_revision) {
                    let _ = live
                        .session
                        .durable_action_for_listing(version.listing, action);
                }
            }
            Action::Discover { .. } => unreachable!(),
        }
    }

    fn discovery_input_available(&self, id: TabId) -> bool {
        self.tabs.active_id() == Some(id)
            && self.picker.is_none()
            && self.switcher.is_none()
            && self.title_editor.is_none()
            && !self.clipboard.is_open()
            && matches!(self.tabs.get(id).map(|t| &t.page), Some(Page::Terminal(live))
                if live.browsing_sessions() && live.session.frames.load().prompt.is_none() && live.session.prompts.current().is_none())
    }

    pub(super) fn session_search_key(
        &mut self,
        id: TabId,
        listing: u64,
        query: u64,
        key: SessionSearchKey,
    ) {
        if !self.discovery_input_available(id) {
            return;
        }
        let Some(AppTab {
            page: Page::Terminal(live),
            ..
        }) = self.tabs.get_mut(id)
        else {
            return;
        };
        let Some(browser) = &mut live.discovery else {
            return;
        };
        let version = ListVersion { listing, query };
        if let Some(state) = live.session.durable_state()
            && state.phase == DurablePhase::Choosing
            && browser.version(state.listing_revision) == version
            && let Some(reference) = browser.search_key(&state.candidates, version, key)
        {
            let _ = live
                .session
                .durable_action_for_listing(listing, DurableAction::Choose(reference));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(
        backend: Backend,
        id: &str,
        name: &str,
        directory: &str,
        command: &str,
    ) -> DiscoveredSession {
        DiscoveredSession {
            reference: DurableReference {
                backend,
                host: "fixture.invalid".into(),
                host_key_alias: None,
                port: 22,
                user: "tester".into(),
                host_key: "test-key".into(),
                name: id.into(),
                generation: "session-generation".into(),
            },
            display_name: name.into(),
            windows: None,
            clients: 1,
            directory: directory.into(),
            command: command.into(),
        }
    }

    #[test]
    fn session_search_filters_all_pages_and_fields_without_treating_names_as_patterns() {
        let mut entries: Vec<_> = (0..PER_PAGE)
            .map(|n| candidate(Backend::Tmux, &format!("${n}"), "running", "", ""))
            .collect();
        entries.push(candidate(
            Backend::Zmx,
            "remote-777",
            "Night Shift",
            "/tmp/ÉTÉ[1]",
            "Cargo WATCH",
        ));
        entries.push(candidate(Backend::Herdr, "t17", "Build (t17)", "", ""));
        let listing: Arc<[_]> = entries.into();
        let mut browser = Browser::default();
        assert_eq!(browser.matches(&listing).indices.len(), PER_PAGE + 2);
        browser.page = 1;
        for query in [
            "nIgHt ShIfT",
            "remote-777",
            "zMx",
            "cargo watch",
            "/TMP/été[1]",
        ] {
            browser.set_query(query.into());
            assert_eq!(browser.page, 0);
            assert_eq!(
                browser.unique(&listing),
                Some(listing[PER_PAGE].reference.clone())
            );
        }
        browser.set_query("herdr".into());
        assert_eq!(browser.matches(&listing).indices, [PER_PAGE + 1]);
        browser.set_query(".*".into());
        assert!(browser.matches(&listing).indices.is_empty());
        assert!(browser.unique(&listing).is_none());
    }

    #[test]
    fn keyboard_selection_follows_ranked_results_and_expires_on_refresh_or_edit() {
        use SessionSearchKey::*;
        let listing: Arc<[_]> = vec![
            candidate(Backend::Tmux, "$1", "server", "", ""),
            candidate(Backend::Tmux, "$2", "Night shift", "", ""),
            candidate(Backend::Tmux, "$3", "nghtsh", "", ""),
        ]
        .into();
        let mut browser = Browser::default();
        browser.set_query("nghtsh".into());
        browser.set_fuzzy(true);
        let version = browser.version(3);
        assert_eq!(browser.search_key(&listing, version, Attach), None);
        browser.search_key(&listing, version, Next);
        assert_eq!(
            browser.search_key(&listing, version, Attach),
            Some(listing[2].reference.clone())
        );
        browser.search_key(&listing, version, Next);
        assert_eq!(
            browser.search_key(&listing, version, Attach),
            Some(listing[1].reference.clone())
        );
        assert_eq!(
            browser.search_key(&listing, browser.version(4), Attach),
            None
        );
        browser.search_key(&listing, version, ClearSelection);
        assert_eq!(browser.search_key(&listing, version, Attach), None);
        browser.search_key(&listing, version, Next);
        browser.set_fuzzy(false);
        assert!(browser.selected.is_none());
        browser.search_key(&listing, browser.version(3), Next);
        browser.set_query("no such name".into());
        browser.search_key(&listing, browser.version(3), Previous);
        assert!(browser.selected.is_none());
    }

    #[test]
    fn keyboard_selection_crosses_pages_without_wrapping_or_selecting_on_a_manual_page_change() {
        use SessionSearchKey::*;
        let listing: Arc<[_]> = (0..PER_PAGE + 2)
            .map(|i| candidate(Backend::Herdr, &format!("t{i}"), "shell", "", ""))
            .collect();
        let mut browser = Browser::default();
        let version = browser.version(1);
        assert_eq!(browser.search_key(&listing, version, Attach), None);
        for (key, index) in [
            (Next, 0),
            (Previous, 0),
            (PageDown, PER_PAGE),
            (Previous, PER_PAGE - 1),
            (Next, PER_PAGE),
            (PageDown, PER_PAGE + 1),
            (Next, PER_PAGE + 1),
            (PageUp, 1),
        ] {
            assert_eq!(browser.search_key(&listing, version, key), None);
            assert_eq!(browser.selection(version), Some(index));
            assert_eq!(browser.page, index / PER_PAGE);
            assert_eq!(
                browser.search_key(&listing, version, Attach),
                Some(listing[index].reference.clone())
            );
        }
        browser.set_page(1);
        assert_eq!(browser.search_key(&listing, version, Attach), None);
        browser.search_key(&listing, version, Previous);
        assert_eq!(browser.selection(version), Some(PER_PAGE + 1));
    }

    #[test]
    fn session_search_refresh_keeps_query_and_enter_requires_one_verified_nonempty_match() {
        let first = candidate(Backend::Tmux, "$12", "ops", "", "");
        let second = candidate(Backend::Tmux, "$23", "ops", "", "");
        let both: Arc<[_]> = vec![first.clone(), second.clone()].into();
        let refreshed: Arc<[_]> = vec![second.clone()].into();
        let mut browser = Browser::default();
        assert!(browser.unique(&refreshed).is_none());
        browser.set_query("ops".into());
        let offered = browser.version(1);
        assert!(browser.unique(&both).is_none());
        assert_eq!(browser.unique(&refreshed), Some(second.reference.clone()));
        assert_ne!(
            offered,
            browser.version(2),
            "refresh invalidates the offered row"
        );
        browser.set_query("$12".into());
        assert_ne!(
            offered,
            browser.version(1),
            "editing invalidates the old query"
        );
        assert_eq!(browser.unique(&both), Some(first.reference));
        assert!(browser.unique(&refreshed).is_none());
        browser.set_query(" ".into());
        assert!(browser.unique(&both).is_none());
    }

    #[test]
    fn session_search_ranks_fuzzy_matches_and_invalidates_choices_on_mode_change() {
        let listing: Arc<[_]> = vec![
            candidate(Backend::Tmux, "$7", "Night shift", "", ""),
            candidate(Backend::Tmux, "$8", "Night shift archive", "", ""),
            candidate(Backend::Tmux, "$9", "Nghtsh", "", ""),
            candidate(
                Backend::Zmx,
                "w11term-001",
                "w11term-001",
                "/srv/build[2]",
                "Survey-Recorder",
            ),
            candidate(Backend::Herdr, "t17", "Build (t17)", "", ""),
        ]
        .into();
        let mut browser = Browser::default();
        browser.set_query("nghtsh".into());
        assert_eq!(browser.unique(&listing), Some(listing[2].reference.clone()));
        let literal = browser.version(1);
        browser.page = 1;
        browser.set_fuzzy(true);
        assert_ne!(literal, browser.version(1));
        assert_eq!(browser.page, 0);
        let matches = browser.matches(&listing);
        assert_eq!(matches.indices.len(), 3);
        assert_eq!(
            matches.indices[0], 2,
            "literal matches rank above abbreviations"
        );
        drop(matches);
        assert!(browser.unique(&listing).is_none());

        for (query, index) in [
            ("nghtsh ^tmux$ !archive !$9", 0),
            ("^$8$ ^tmux$", 1),
            ("srvyrcrdr ^zmx$ /srv/build[2]", 3),
            ("bld ^herdr$", 4),
        ] {
            browser.set_query(query.into());
            assert_eq!(
                browser.unique(&listing),
                Some(listing[index].reference.clone())
            );
        }
        browser.set_query("srbd ^zmx$".into());
        assert!(
            browser.matches(&listing).indices.is_empty(),
            "paths are literal fields"
        );
        browser.set_query("^tmux$ | ^herdr$".into());
        assert_eq!(browser.matches(&listing).indices, [0, 1, 2, 4]);
        browser.set_query("  ".into());
        assert_eq!(browser.matches(&listing).indices, [0, 1, 2, 3, 4]);
        assert!(browser.unique(&listing).is_none());

        browser.set_query("^tmux$".into());
        let fuzzy = browser.version(1);
        browser.set_fuzzy(false);
        assert_ne!(fuzzy, browser.version(1));
        assert!(browser.matches(&listing).indices.is_empty());
    }
}
