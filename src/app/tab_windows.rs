use super::*;
use std::{
    rc::Weak,
    sync::atomic::{AtomicU64, Ordering},
};
use w11term::control::{WindowMode, WindowPresentation};
use w11term::options::Options;
use w11term::shortcuts::Chord;
use w11term::tabs::TabTitle;
use w11term::{control::PaneTransfer, tabs::DetachedPane};
use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{
        GA_ROOT, GetAncestor, GetForegroundWindow, GetWindowTextW, IsIconic, IsWindow,
        IsWindowVisible, SW_RESTORE, SetForegroundWindow, ShowWindow,
    },
};

const WINDOW_LABEL: &str = "Window ";
const MOVE_ALL_PREFIX: &str = "Move all terminal tabs to ";
pub(super) const NEW_WINDOW_LABEL: &str = "Move tab to new window";
static NEXT_WINDOW: AtomicU64 = AtomicU64::new(2);

pub(super) fn menu_window(label: &str) -> Option<u64> {
    let (id, _) = label.strip_prefix(WINDOW_LABEL)?.split_once(" · ")?;
    id.parse().ok().filter(|id| *id != 0)
}

pub(super) fn menu_all_tabs_window(label: &str) -> Option<u64> {
    menu_window(label.strip_prefix(MOVE_ALL_PREFIX)?)
}

pub(super) fn window_label(window: u64, name: Option<&TabTitle>) -> String {
    match name {
        Some(name) => format!("{WINDOW_LABEL}{window} · {}", name.as_str()),
        None => format!("{WINDOW_LABEL}{window}"),
    }
}

struct WindowEndpoint {
    hwnd: HWND,
    sender: LocalSender<Message>,
    outgoing: Weak<Transfer>,
    name: Option<TabTitle>,
    summon: Option<Chord>,
    presentation: WindowPresentation,
    active_group: Option<TabId>,
    tabs: Rc<[command_palette::SearchTab]>,
    unread_panes: BTreeMap<u64, usize>,
    panes: Rc<[pane_picker::SearchPane]>,
    search: Option<(SearchScope, std::sync::Weak<()>)>,
}

#[derive(Clone)]
pub(super) struct WindowEntries<T> {
    pub(super) window: u64,
    pub(super) name: Option<TabTitle>,
    pub(super) entries: Rc<[T]>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SearchScope {
    Tabs,
    Panes,
}

pub enum SearchTarget {
    Window,
    Tab(TabId),
    Pane { group: TabId, pane: u64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaneDestination {
    pub(super) window: u64,
    pub(super) group: TabId,
    pub(super) pane: u64,
}

fn moved_pane_reply(
    pane: u64,
    target: PaneDestination,
    direction: Direction,
    active: bool,
) -> serde_json::Value {
    serde_json::json!({
        "pane": pane,
        "target_pane": target.pane,
        "window_id": target.window,
        "tab_id": target.group,
        "direction": direction,
        "active": active,
    })
}

#[derive(Clone, Copy, Default)]
struct WindowChoice<'a> {
    window: u64,
    name: Option<&'a TabTitle>,
    tabs: &'a [command_palette::SearchTab],
    active_group: Option<TabId>,
    summon: Option<Chord>,
    presentation: WindowPresentation,
    minimized: bool,
}

fn match_windows<'a>(
    query: &str,
    source: u64,
    windows: impl IntoIterator<Item = WindowChoice<'a>>,
) -> command_palette::CommandResults {
    use command_palette::query::{Query, SearchLevel};
    let mut results = command_palette::CommandResults::default();
    let Some((positions, query, pattern)) = Query::by_position(query, SearchLevel::Tab) else {
        return results;
    };
    let tab_filter = positions.tab.is_some() || pattern.has_tab_filters();
    let mut matches = Vec::new();
    for WindowChoice {
        window,
        name,
        tabs,
        active_group,
        summon,
        presentation,
        minimized,
    } in windows
    {
        if positions.window.is_some_and(|id| id != window) {
            continue;
        }
        let label = window_label(window, name);
        let name = name.map_or("", TabTitle::as_str);
        let folded_name = name.to_lowercase();
        let shortcut = summon.map_or_else(String::new, String::from);
        let (layout, height, auto_hide) = match presentation.mode {
            WindowMode::Normal => ("", String::new(), ""),
            WindowMode::Fullscreen => ("Fullscreen", String::new(), ""),
            WindowMode::DropDown {
                height_percent,
                auto_hide,
            } => (
                "Drop-down",
                format!("{height_percent}%"),
                if auto_hide { "Auto-hide" } else { "" },
            ),
        };
        let visibility = if minimized { "Minimized" } else { "" };
        let focus = if presentation.focus_mode {
            "Focus mode"
        } else {
            ""
        };
        let topmost = if presentation.always_on_top {
            "Always on top"
        } else {
            ""
        };
        let number = window_label(window, None);
        let active = tabs
            .iter()
            .position(|tab| Some(tab.group) == active_group)
            .unwrap_or_default();
        // Keep one result per window and require every tab term to match the
        // same tab. A window-only match stays on the current selection.
        let fields = [
            (name, true),
            (shortcut.as_str(), false),
            (layout, false),
            (height.as_str(), false),
            (auto_hide, false),
            (visibility, false),
            (focus, false),
            (topmost, false),
            (number.as_str(), false),
            (label.as_str(), false),
        ]
        .map(|(text, fuzzy)| (text, text.to_lowercase(), fuzzy));
        let fields = fields
            .each_ref()
            .map(|(text, folded, fuzzy)| (*text, folded.as_str(), *fuzzy));
        let Some((rank, inexact, background, index)) = tabs
            .iter()
            .enumerate()
            .filter_map(|(i, tab)| {
                if positions.tab.is_some_and(|n| n != i as u64 + 1)
                    || (i != active && !tab_filter && pattern.is_empty())
                {
                    return None;
                }
                let title = tab.title.to_lowercase();
                let status = tab.status_for(&pattern);
                let folded_status = status.to_lowercase();
                let (rank, used_title) = pattern.rank_window_tab(
                    tab.state,
                    fields.into_iter().chain([
                        (status, folded_status.as_str(), false),
                        (tab.title.as_str(), title.as_str(), true),
                    ]),
                )?;
                if i != active && !used_title && !tab_filter {
                    return None;
                }
                Some((rank, title != query, i != active, i))
            })
            .min()
        else {
            continue;
        };
        let tab = &tabs[index];
        let current = window == source;
        let exact_name = !name.is_empty() && folded_name == query;
        let mut detail = String::new();
        for (field, suffix) in [
            (shortcut.as_str(), ""),
            (visibility, ""),
            (layout, height.as_str()),
            (auto_hide, ""),
            (focus, ""),
            (topmost, ""),
        ] {
            if !field.is_empty() {
                detail.push_str(field);
                if !suffix.is_empty() {
                    detail.push(' ');
                    detail.push_str(suffix);
                }
                detail.push_str(" · ");
            }
        }
        if background || tab_filter {
            detail.push_str(&format!("Tab {} · ", index + 1));
            for label in pattern.tab_labels(tab.state, tab.status_for(&pattern)) {
                detail.push_str(label);
                detail.push_str(" · ");
            }
        }
        detail.push_str(&tab.title);
        if background {
            results.window_matches.insert(window, tab.group);
            detail.push_str(" · Active · ");
            detail.push_str(&tabs[active].title);
        }
        if current {
            detail.push_str(" · Current");
        }
        matches.push((
            (rank, !exact_name, inexact, background, current),
            command_palette::Row {
                id: command_palette::CommandId::FocusWindow(window),
                label,
                chord: detail,
                enabled: true,
            },
        ));
    }
    matches.sort_by_key(|(rank, _)| *rank);
    results.rows = matches.into_iter().map(|(_, row)| row).collect();
    results
}

thread_local! {
    static WINDOWS: RefCell<BTreeMap<u64, WindowEndpoint>> = const { RefCell::new(BTreeMap::new()) };
}

fn windows_changed() {
    let senders = WINDOWS.with_borrow(|windows| {
        windows
            .values()
            .map(|endpoint| endpoint.sender.clone())
            .collect::<Vec<_>>()
    });
    for sender in senders {
        sender.send(Message::WindowTargetsChanged);
    }
}

fn search_subscribers(
    windows: &BTreeMap<u64, WindowEndpoint>,
    skip: Option<u64>,
    scope: SearchScope,
) -> Vec<LocalSender<Message>> {
    windows
        .iter()
        .filter(|(id, endpoint)| {
            (Some(**id) != skip)
                && endpoint
                    .search
                    .as_ref()
                    // Tab searches also use the profiles and addresses of split panes.
                    .is_some_and(|(kind, launch)| {
                        (*kind == scope || scope == SearchScope::Panes) && launch.strong_count() > 0
                    })
        })
        .map(|(_, endpoint)| endpoint.sender.clone())
        .collect()
}

#[derive(Clone)]
pub struct WindowLaunch {
    pub(super) options: Options,
    pub(super) opening: Option<Rc<crate::workspace_window::Opening>>,
    pub(super) warning: Option<String>,
    pub(super) transfer: Option<Rc<Transfer>>,
    pub(super) child: Option<Rc<ChildWindow>>,
}

impl WindowLaunch {
    pub fn initial(launch: crate::workspace_window::Launch) -> Self {
        Self {
            options: launch.options,
            opening: launch.opening,
            warning: launch.warning,
            transfer: None,
            child: None,
        }
    }

    pub(super) fn preserves_desktop_focus(&self) -> bool {
        // Child windows wait for their input route, transfers for their payload.
        self.transfer.is_some() || self.child.is_some()
    }
}

impl PartialEq for WindowLaunch {
    fn eq(&self, other: &Self) -> bool {
        self.options == other.options
            && self.opening == other.opening
            && self.warning == other.warning
            && self.transfer.as_ref().map(|t| t.id()) == other.transfer.as_ref().map(|t| t.id())
            && self.child.as_ref().map(|w| w.window.registry.window_id())
                == other.child.as_ref().map(|w| w.window.registry.window_id())
    }
}

// Both components live on the same UI thread. Only the numeric ticket passes
// through Reactor messages; the owned sessions move once through this slot.
pub(super) struct Transfer {
    ticket: u64,
    destination: u64,
    pub(super) new_window: Option<NewWindow>,
    panes: Vec<u64>,
    kind: TransferKind,
    control: Option<Rc<ControlMove>>,
    source: LocalSender<Message>,
    foreground_source: Option<u64>,
    pub(super) target: RefCell<Option<LocalSender<Message>>>,
    payload: RefCell<Option<TransferPayload>>,
    pin: RefCell<Option<PaneTransfer>>,
    phase: Cell<TransferPhase>,
    started: Instant,
}

struct ControlMove {
    activate: bool,
    window_name: Option<TabTitle>,
    reply: RefCell<Option<WindowReply>>,
}

impl ControlMove {
    fn finish(&self, result: Result<serde_json::Value, String>) {
        if let Some(reply) = self.reply.borrow_mut().take() {
            let _ = reply.send(result);
        }
    }

    fn abandoned(&self) -> bool {
        self.reply
            .borrow()
            .as_ref()
            .is_some_and(|reply| reply.is_closed())
    }
}

enum TransferKind {
    Tab(TabId),
    AllTabs(Vec<TabId>),
    Pane {
        group: TabId,
        source: TabId,
        placement: Option<(PaneDestination, Direction)>,
    },
}

impl TransferKind {
    fn tab_groups(&self) -> &[TabId] {
        match self {
            Self::Tab(group) => std::slice::from_ref(group),
            Self::AllTabs(groups) => groups,
            Self::Pane { .. } => &[],
        }
    }
}

enum TransferPayload {
    Tabs(OfferedTabs<AppTab>),
    Pane(Box<DetachedPane<AppTab>>),
}

pub(super) struct NewWindow {
    pub(super) registry: Registry,
    pub(super) server: Arc<Server>,
}

pub(super) enum ChildLaunch {
    Profile {
        name: String,
        source: Box<Source>,
        grid: Option<(usize, usize)>,
    },
    Group(host_groups::WindowGroup),
    Workspace {
        opening: Rc<crate::workspace_window::Opening>,
        name: String,
    },
    Tab {
        layout: Box<workspace_view::PreparedTabLayout>,
        reopening: Option<Rc<workspace_view::ClosedTabWindow>>,
    },
}

pub(super) struct ChildWindow {
    window: NewWindow,
    pub(super) foreground_source: Option<u64>,
    pub(super) launch: ChildLaunch,
    pub(super) control: Option<Rc<WindowControlReply>>,
    claimed: Cell<bool>,
}

impl ChildWindow {
    pub(super) fn claim(&self) -> &NewWindow {
        self.claimed.set(true);
        &self.window
    }
}

impl Drop for ChildWindow {
    fn drop(&mut self) {
        if !self.claimed.get() {
            let _ = self.window.registry.unregister();
        }
    }
}

pub(super) type WindowReply = tokio::sync::oneshot::Sender<Result<serde_json::Value, String>>;

pub(super) struct WindowControlReply(RefCell<Option<WindowReply>>);

impl WindowControlReply {
    pub(super) fn finish(&self, result: Result<serde_json::Value, String>) {
        if let Some(reply) = self.0.borrow_mut().take() {
            let _ = reply.send(result);
        }
    }
}

impl Drop for WindowControlReply {
    fn drop(&mut self) {
        self.finish(Err(
            "Terminal window closed before it could be registered".into()
        ));
    }
}

impl TerminalApp {
    fn foreground_source(&self) -> Option<u64> {
        self.keyboard
            .hwnd()
            .filter(|&hwnd| Some(hwnd) == foreground_root())
            .map(|_| self.registry.window_id())
    }

    fn reserve_child_window(&self, workspace: Option<String>) -> anyhow::Result<NewWindow> {
        let id = NEXT_WINDOW.fetch_add(1, Ordering::Relaxed);
        Ok(NewWindow {
            registry: self.registry.register_window(id, workspace)?,
            server: self._control.clone(),
        })
    }

    pub(super) fn open_group_child_window(
        &self,
        group: host_groups::WindowGroup,
        ctx: &ComponentContext<Self>,
    ) -> anyhow::Result<()> {
        self.open_child_window(ChildLaunch::Group(group), ctx)
    }

    pub(super) fn open_child_window(
        &self,
        launch: ChildLaunch,
        ctx: &ComponentContext<Self>,
    ) -> anyhow::Result<()> {
        self.launch_child_window(launch, None, None, ctx)
    }

    pub(super) fn open_control_child_window(
        &self,
        launch: ChildLaunch,
        window_name: Option<TabTitle>,
        reply: WindowReply,
        ctx: &ComponentContext<Self>,
    ) {
        let control = Rc::new(WindowControlReply(RefCell::new(Some(reply))));
        if let Err(error) =
            self.launch_child_window(launch, window_name, Some(control.clone()), ctx)
        {
            control.finish(Err(format!("{error:#}")));
        }
    }

    fn launch_child_window(
        &self,
        launch: ChildLaunch,
        window_name: Option<TabTitle>,
        control: Option<Rc<WindowControlReply>>,
        ctx: &ComponentContext<Self>,
    ) -> anyhow::Result<()> {
        let workspace = match &launch {
            ChildLaunch::Workspace { opening, .. } => opening.key.clone(),
            _ => None,
        };
        let window = self.reserve_child_window(workspace)?;
        let launch = WindowLaunch {
            options: Options {
                window_name,
                ..self.window_launch.clone()
            },
            opening: None,
            warning: None,
            transfer: None,
            child: Some(Rc::new(ChildWindow {
                window,
                launch,
                foreground_source: if control.is_none() {
                    self.foreground_source()
                } else {
                    None
                },
                control,
                claimed: Cell::new(false),
            })),
        };
        anyhow::ensure!(
            ctx.open_window(View::component::<Self>(launch)),
            "The new terminal window could not be opened."
        );
        Ok(())
    }
}

struct OfferedTabs<T> {
    tabs: Vec<(usize, Tabs<T>)>,
    selected: Option<TabId>,
    fallback_group: Option<TabId>,
}

impl<T> OfferedTabs<T> {
    fn take(source: &mut Tabs<T>, groups: &[TabId]) -> Option<Self> {
        let positions: Vec<_> = source
            .headers()
            .into_iter()
            .map(|tab| tab.group_id())
            .enumerate()
            .filter(|(_, id)| groups.contains(id))
            .collect();
        if positions.is_empty() || positions.len() != groups.len() {
            return None;
        }
        let selected = source.active_id().filter(|_| {
            source
                .active_group_id()
                .is_some_and(|id| groups.contains(&id))
        });
        let tabs = positions
            .into_iter()
            .map(|(index, group)| (index, source.take_group(group).expect("all groups checked")))
            .collect();
        Some(Self {
            tabs,
            selected,
            fallback_group: source.active_group_id(),
        })
    }

    fn return_to(self, source: &mut Tabs<T>) {
        // The automatic fallback may still be active with a different focused split.
        // A different surviving tab reflects a newer choice in the source window.
        let restore_selection = source.active_group_id() == self.fallback_group;
        for (index, tab) in self.tabs {
            source.restore_group(tab, index, false);
        }
        if restore_selection && let Some(id) = self.selected {
            source.select(id);
        }
    }

    fn receive(self, destination: &mut Tabs<T>, select: bool) -> Vec<TabId> {
        let focused = self.selected.or_else(|| self.tabs.first()?.1.active_id());
        let mut leaves = Vec::new();
        let first_index = destination.headers().len();
        for (offset, (_, tab)) in self.tabs.into_iter().enumerate() {
            leaves.extend(tab.entries().iter().map(|entry| entry.id));
            destination.restore_group(tab, first_index + offset, false);
        }
        if select && let Some(id) = focused {
            destination.select(id);
        }
        leaves
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
enum TransferPhase {
    #[default]
    Opening,
    Ready,
    Offered,
    Claimed,
    Canceled,
}

impl TransferPhase {
    fn on_tick(self, elapsed: Duration) -> Self {
        if elapsed >= Duration::from_secs(10) && self != Self::Claimed {
            Self::Canceled
        } else {
            self
        }
    }
}

impl Transfer {
    fn id(&self) -> u64 {
        self.ticket
    }

    pub(super) fn includes_group(&self, group: TabId) -> bool {
        match &self.kind {
            TransferKind::Tab(id) | TransferKind::Pane { group: id, .. } => *id == group,
            TransferKind::AllTabs(groups) => groups.contains(&group),
        }
    }

    fn send_target(&self, message: Message) -> bool {
        self.target
            .borrow()
            .as_ref()
            .is_some_and(|sender| sender.send(message))
    }

    fn cancel_target(&self) {
        if !self.send_target(Message::TransferCanceled(self.id()))
            && let Some(window) = &self.new_window
        {
            let _ = window.registry.unregister();
        }
    }

    fn reply_to_control_move(&self) {
        let Some(control) = &self.control else { return };
        let reply = match self.kind {
            TransferKind::Tab(group) => serde_json::json!({
                "window_id": self.destination,
                "tab_id": group,
                "panes": self.panes,
                "active": control.activate,
            }),
            TransferKind::Pane {
                placement: Some((target, side)),
                ..
            } => moved_pane_reply(self.panes[0], target, side, control.activate),
            _ => return,
        };
        control.finish(Ok(reply));
    }
}

impl TerminalApp {
    pub(super) fn launch_warning(&mut self, warning: String) {
        self.window_error = Some(match self.window_error.take() {
            Some(previous) => format!("{previous} · {warning}"),
            None => warning,
        });
    }

    fn apply_launch_layout(&mut self) {
        let flags = self.window_launch.window_flags;
        if flags.always_on_top {
            let result = self.windows.borrow().set_always_on_top(true);
            if let Err(error) = result {
                self.launch_warning(format!("Couldn’t enable Always on top. {error:#}"));
            }
        }
        let drop_down = self.window_launch.drop_down.take();
        if !flags.fullscreen && drop_down.is_none() {
            return;
        }
        // Capture the profile placement before applying temporary monitor bounds.
        self.restore_window();
        self.window_restored = true;
        let result = if let Some(height) = drop_down {
            self.windows.borrow_mut().enter_drop_down(height)
        } else {
            self.windows.borrow_mut().toggle_fullscreen()
        };
        if let Err(error) = result {
            let mode = if flags.fullscreen {
                "fullscreen"
            } else {
                "drop-down mode"
            };
            self.launch_warning(format!("Couldn’t enter {mode}. {error:#}"));
        } else {
            if self.window_launch.drop_down_auto_hide {
                self.windows.borrow_mut().auto_hide.toggle();
            }
            self.initial_grid.set(None);
        }
    }

    pub(super) fn arm_window_tick(&mut self, ctx: &ComponentContext<Self>) {
        if self.window_timer.is_none() {
            let sender = ctx.sender();
            self.window_timer = crate::ui_timer::RetryTimer::new(move || {
                sender.send(Message::WindowTick);
            })
            .ok();
            if self.window_timer.is_none() {
                ctx.spawn_background(|_| {
                    std::thread::sleep(Duration::from_millis(100));
                    Message::WindowTick
                });
            }
        }
    }

    pub(super) fn window_tick(&mut self, ctx: &ComponentContext<Self>) {
        self.poll_running_interrupt();
        let already_bound = self.native_bound;
        if let Some(offer) = self
            .incoming
            .as_ref()
            .filter(|o| o.phase.get() == TransferPhase::Canceled)
        {
            self.cancel_transfer(offer.id(), ctx);
            return;
        }
        if !self.native_bound
            && let Some(hwnd) = self.keyboard.try_bind()
        {
            match self.registry.set_hwnd(hwnd.0 as usize) {
                Ok(()) => {
                    self.native_bound = true;
                    self.apply_launch_shortcut();
                    self.apply_launch_layout();
                    self.refresh_remote_clipboard_focus();
                    let unread = self.unread_counts();
                    let tabs = self.tab_search_entries(
                        self.appearance
                            .read()
                            .unwrap()
                            .interaction
                            .application_tab_titles,
                        &unread,
                        &taskbar::Reports::collect(&self.tabs),
                    );
                    let active_group = self.tabs.active_group_id();
                    let presentation = self.window_presentation();
                    self.publish_control_window(&tabs, active_group, presentation);
                    WINDOWS.with_borrow_mut(|windows| {
                        windows.insert(
                            self.registry.window_id(),
                            WindowEndpoint {
                                hwnd,
                                sender: ctx.sender(),
                                outgoing: Weak::new(),
                                name: self.window_name.clone(),
                                summon: self.keyboard.summon_chord(),
                                presentation,
                                active_group,
                                tabs,
                                unread_panes: unread.panes,
                                panes: self.pane_search_entries().into(),
                                search: self.active_window_search(),
                            },
                        );
                    });
                    windows_changed();
                    if let Some(opening) = self.opening.take() {
                        opening.published();
                    }
                    if let Some(reopening) = self.reopening_tab_window.take() {
                        reopening.published();
                    }
                    if let Some((control, result)) = self.child_open_reply.take() {
                        control.finish(Ok(result));
                    }
                    if let Some(offer) = &self.incoming {
                        if offer.phase.get() != TransferPhase::Opening
                            || !offer.source.send(Message::TransferReady(offer.id()))
                        {
                            let _ = ctx.window().request_close();
                        } else {
                            offer.phase.set(TransferPhase::Ready);
                        }
                    } else if !self.window_restored {
                        // Binding can win the race with the first WindowSize.
                        // A second delayed restore would undo a manual resize.
                        self.window_restored = true;
                        self.restore_window();
                    }
                    if let Some(launch) = self.window_launch.diagnostic.take() {
                        self.launch_diagnostic(launch, ctx);
                    }
                }
                Err(error) => {
                    let error = format!("Registering window: {error}");
                    if let Some((control, _)) = self.child_open_reply.take() {
                        control.finish(Err(error.clone()));
                    }
                    self.window_error = Some(error);
                }
            }
        }
        self.windows.borrow_mut().check_auto_hide();
        // The first SetWindowPos can still be clamped by the normal WinUI
        // minimum height. Recheck once after Reactor updates the presenter.
        if already_bound && let Err(error) = self.windows.borrow().refresh_drop_down() {
            log::warn!("Drop-down placement: {error:#}");
        }
        // Background CLI launches never receive an activation request.
        if self.native_bound
            && let Some(request) = self.child_activation.take()
            && let Some(child) = self.keyboard.hwnd()
            && !unsafe { IsIconic(child) }.as_bool()
        {
            let source = registered_hwnd(request.source);
            let ready = already_bound && unsafe { IsWindowVisible(child) }.as_bool();
            self.child_activation = request.advance(
                ready,
                source,
                child,
                foreground_root(),
                last_input_time(),
                || unsafe {
                    let _ = SetForegroundWindow(child);
                },
            );
        }
        if let Some(offer) = self.outgoing.clone() {
            match offer.phase.get().on_tick(offer.started.elapsed()) {
                TransferPhase::Claimed => self.finish_transfer(offer.id(), ctx),
                TransferPhase::Canceled => self.cancel_transfer(offer.id(), ctx),
                TransferPhase::Ready => self.offer_group(offer.id(), ctx),
                TransferPhase::Opening | TransferPhase::Offered => {}
            }
        }
        if self.native_bound
            && (already_bound || !self.windows.borrow().drop_down())
            && self.child_activation.is_none()
            && self.outgoing.is_none()
            && self.incoming.is_none()
            && self.running_interrupt_pending.is_none()
        {
            self.window_timer = None;
        } else {
            self.arm_window_tick(ctx);
        }
    }

    pub(super) fn tab_window_items(&self) -> [MenuItem; 2] {
        [
            command_menu_item(
                "move-tab-window",
                NEW_WINDOW_LABEL,
                self.outgoing.is_none() && self.incoming.is_none(),
            ),
            self.existing_window_menu(false),
        ]
    }

    pub(super) fn sibling_tab_search_entries(
        &self,
    ) -> Vec<WindowEntries<command_palette::SearchTab>> {
        let source = self.registry.window_id();
        WINDOWS.with_borrow(|windows| {
            windows
                .iter()
                .filter(|(id, endpoint)| {
                    **id != source && unsafe { IsWindow(Some(endpoint.hwnd)) }.as_bool()
                })
                .map(|(&window, endpoint)| WindowEntries {
                    window,
                    name: endpoint.name.clone(),
                    entries: endpoint.tabs.clone(),
                })
                .collect()
        })
    }

    pub(super) fn watch_window_search(&self, scope: SearchScope, launch: &Arc<()>) {
        WINDOWS.with_borrow_mut(|windows| {
            if let Some(endpoint) = windows.get_mut(&self.registry.window_id()) {
                endpoint.search = Some((scope, Arc::downgrade(launch)));
            }
        });
    }

    pub(super) fn window_tabs(&self, window: u64) -> Option<(usize, Option<TabId>)> {
        WINDOWS.with_borrow(|windows| {
            let endpoint = windows.get(&window)?;
            unsafe { IsWindow(Some(endpoint.hwnd)) }
                .as_bool()
                .then_some((endpoint.tabs.len(), endpoint.active_group))
        })
    }

    pub(super) fn window_search_rows(&self, query: &str) -> command_palette::CommandResults {
        WINDOWS.with_borrow(|windows| {
            let choices = windows
                .iter()
                .filter(|(_, endpoint)| unsafe { IsWindow(Some(endpoint.hwnd)) }.as_bool())
                .map(|(&window, endpoint)| WindowChoice {
                    window,
                    name: endpoint.name.as_ref(),
                    tabs: &endpoint.tabs,
                    active_group: endpoint.active_group,
                    summon: endpoint.summon,
                    presentation: endpoint.presentation,
                    minimized: unsafe { IsIconic(endpoint.hwnd) }.as_bool(),
                });
            match_windows(query, self.registry.window_id(), choices)
        })
    }

    fn window_presentation(&self) -> WindowPresentation {
        let windows = self.windows.borrow();
        let mode = if windows.fullscreen() {
            WindowMode::Fullscreen
        } else if windows.drop_down() {
            WindowMode::DropDown {
                height_percent: windows.drop_down_height().percent(),
                auto_hide: windows.auto_hide.enabled(),
            }
        } else {
            WindowMode::Normal
        };
        WindowPresentation {
            mode,
            focus_mode: windows.focus_mode(),
            always_on_top: windows.always_on_top().unwrap_or(false),
        }
    }

    pub(super) fn unread_panes_by_window(&self) -> BTreeMap<(u64, u64), usize> {
        let local = self.registry.window_id();
        let mut counts = BTreeMap::new();
        WINDOWS.with_borrow(|windows| {
            for (&window, peer) in windows {
                if window != local {
                    counts.extend(
                        peer.unread_panes
                            .iter()
                            .map(|(&pane, &n)| ((window, pane), n)),
                    );
                }
            }
        });
        // Validate local choices against the inbox even before the next header render.
        counts.extend(
            self.unread_counts()
                .panes
                .into_iter()
                .map(|(pane, n)| ((local, pane), n)),
        );
        counts
    }

    pub(super) fn publish_tab_search_entries(
        &self,
        entries: Rc<[command_palette::SearchTab]>,
        unread: &attention::UnreadCounts,
    ) {
        let source = self.registry.window_id();
        let active_group = self.tabs.active_group_id();
        let summon = self.keyboard.summon_chord();
        let presentation = self.window_presentation();
        let Some(subscribers) = WINDOWS.with_borrow_mut(|windows| {
            let endpoint = windows.get_mut(&source)?;
            // Per-pane counts can change while the tab still has its unread marker.
            let alerts_changed = endpoint.unread_panes != unread.panes;
            if alerts_changed {
                endpoint.unread_panes.clone_from(&unread.panes);
            }
            let tabs_changed = !(endpoint.tabs == entries
                && endpoint.active_group == active_group
                && endpoint.summon == summon
                && endpoint.presentation == presentation);
            if tabs_changed {
                self.publish_control_window(&entries, active_group, presentation);
                endpoint.summon = summon;
                endpoint.presentation = presentation;
                endpoint.tabs = entries;
                endpoint.active_group = active_group;
            }
            // Alert delivery is independent of picker actions, including in this window.
            if alerts_changed {
                Some(search_subscribers(windows, None, SearchScope::Panes))
            } else {
                tabs_changed.then(|| search_subscribers(windows, None, SearchScope::Tabs))
            }
        }) else {
            return;
        };
        for sender in subscribers {
            sender.send(Message::WindowSearchChanged);
        }
    }

    pub(super) fn place_tab(
        &mut self,
        choice: w11term::tabs::TabMove,
        ctx: &ComponentContext<Self>,
    ) -> bool {
        let changed = self.tabs.place_tab(choice);
        if changed {
            self.sync_selection(ctx);
            self.refresh_open_commands();
        }
        changed
    }

    pub(super) fn control_tab_order(
        &mut self,
        order: w11term::control::TabOrder,
        ctx: &ComponentContext<Self>,
    ) -> anyhow::Result<serde_json::Value> {
        use w11term::control::{TabEdge, TabOrder, TabPosition};

        if !matches!(order, TabOrder::List) {
            anyhow::ensure!(
                self.incoming.is_none() && self.outgoing.is_none(),
                "This window is busy moving a tab or pane"
            );
        }
        match order {
            TabOrder::List => Ok(self.control_list_tabs()),
            TabOrder::Reorder(ids) => self.control_reorder_tabs(&ids, ctx),
            TabOrder::Place(tab_id, position) => {
                let window_id = self.registry.window_id();
                let moves = self.tabs.tab_positions(tab_id);
                let (Some(first), Some(last)) = (moves.first(), moves.last()) else {
                    anyhow::bail!("unknown tab {tab_id} in window {window_id}");
                };
                let choice = match position {
                    TabPosition::Edge(TabEdge::First) => first,
                    TabPosition::Edge(TabEdge::Last) => last,
                    TabPosition::Number(n) => moves.iter().find(|m| m.to + 1 == n.get())
                        .with_context(|| {
                            let kind = if self.tabs.group_is_pinned(tab_id) { "pinned" } else { "unpinned" };
                            let start = first.to + 1;
                            let end = last.to + 1;
                            if start == end {
                                format!("The only valid position for {kind} tab {tab_id} is {start}")
                            } else {
                                format!("Choose one of positions {start} through {end} for {kind} tab {tab_id}")
                            }
                        })?,
                };
                let changed = self.place_tab(*choice, ctx);
                Ok(serde_json::json!({
                    "window_id": window_id, "tab_id": tab_id, "changed": changed,
                    "previous_position": choice.from + 1, "position": choice.to + 1
                }))
            }
        }
    }

    fn control_list_tabs(&self) -> serde_json::Value {
        let unread = self.unread_counts();
        let follow_titles = self
            .appearance
            .read()
            .unwrap()
            .interaction
            .application_tab_titles;
        let active_group = self.tabs.active_group_id();
        let tabs: Vec<_> = self
            .tabs
            .headers()
            .into_iter()
            .enumerate()
            .map(|(index, header)| {
                let tab_id = header.group_id();
                let focused_pane = header.value.pane_id();
                let pane_count = if focused_pane.is_some() {
                    self.tabs
                        .group_layout(tab_id)
                        .expect("a tab header has a layout")
                        .leaves()
                        .len()
                } else {
                    0
                };
                serde_json::json!({
                    "tab_id": tab_id,
                    "position": index + 1,
                    "unread_alerts": unread.tabs.get(&tab_id).copied().unwrap_or_default(),
                    "title": self.tab_label(header.id, follow_titles),
                    "selected": active_group == Some(tab_id),
                    "pinned": self.tabs.group_is_pinned(tab_id),
                    "color_override": self.tabs.group_color(tab_id),
                    "color": self.effective_tab_color(tab_id, &header.value.page),
                    "zoomed": self.tabs.group_zoomed(tab_id),
                    "pane_count": pane_count,
                    "focused_pane": focused_pane,
                })
            })
            .collect();
        serde_json::json!({ "window_id": self.registry.window_id(), "tabs": tabs })
    }

    fn control_reorder_tabs(
        &mut self,
        order: &[TabId],
        ctx: &ComponentContext<Self>,
    ) -> anyhow::Result<serde_json::Value> {
        let current: Vec<_> = self
            .tabs
            .headers()
            .into_iter()
            .map(|tab| tab.group_id())
            .collect();
        let valid = "Provide every current tab ID in this window exactly once. Use list-tabs to refresh the order.";
        anyhow::ensure!(
            !order.is_empty()
                && order.len() == current.len()
                && order
                    .iter()
                    .copied()
                    .collect::<std::collections::BTreeSet<_>>()
                    == current.iter().copied().collect(),
            valid
        );
        anyhow::ensure!(
            order
                .iter()
                .map(|&tab| !self.tabs.group_is_pinned(tab))
                .is_sorted(),
            "Pinned tabs must precede unpinned tabs"
        );
        let changed = current.as_slice() != order;
        if changed {
            let entries: Vec<_> = order
                .iter()
                .map(|&id| self.tabs.group_focus(id).expect("validated tab ID"))
                .collect();
            anyhow::ensure!(self.tabs.reorder(&entries), valid);
            self.sync_selection(ctx);
            self.refresh_open_commands();
        }
        Ok(
            serde_json::json!({ "window_id": self.registry.window_id(), "tab_ids": order, "changed": changed }),
        )
    }

    fn publish_control_window(
        &self,
        tabs: &[command_palette::SearchTab],
        active_group: Option<TabId>,
        presentation: WindowPresentation,
    ) {
        let selected = tabs.iter().find(|tab| Some(tab.group) == active_group);
        self.registry.set_window_details(
            self.window_name.as_ref().map(TabTitle::as_str),
            selected.map(|tab| tab.title.as_str()),
            tabs.len(),
            self.keyboard.summon_chord(),
            presentation,
        );
    }

    pub(super) fn sibling_pane_search_entries(
        &self,
    ) -> Vec<WindowEntries<pane_picker::SearchPane>> {
        let source = self.registry.window_id();
        WINDOWS.with_borrow(|windows| {
            windows
                .iter()
                .filter(|(id, endpoint)| {
                    **id != source && unsafe { IsWindow(Some(endpoint.hwnd)) }.as_bool()
                })
                .map(|(&window, endpoint)| WindowEntries {
                    window,
                    name: endpoint.name.clone(),
                    entries: endpoint.panes.clone(),
                })
                .collect()
        })
    }

    pub(super) fn rename_window(&mut self, name: Option<TabTitle>) {
        if self.window_name == name {
            return;
        }
        self.window_name = name.clone();
        WINDOWS.with_borrow_mut(|windows| {
            if let Some(endpoint) = windows.get_mut(&self.registry.window_id()) {
                endpoint.name = name;
                self.publish_control_window(
                    &endpoint.tabs,
                    endpoint.active_group,
                    endpoint.presentation,
                );
            }
        });
        windows_changed();
    }

    // Use the published snapshots while the user types. Counting a match
    // doesn't need a terminal frame, a directory lookup or a new login.
    pub(super) fn open_ssh_pane_count(&self, address: &str) -> usize {
        WINDOWS.with_borrow(|windows| {
            windows
                .values()
                .filter(|endpoint| unsafe { IsWindow(Some(endpoint.hwnd)) }.as_bool())
                .flat_map(|endpoint| endpoint.panes.iter())
                .filter(|pane| pane.matches_address(address))
                .count()
        })
    }

    pub(super) fn has_sibling_panes(&self) -> bool {
        let source = self.registry.window_id();
        WINDOWS.with_borrow(|windows| {
            windows.iter().any(|(&id, endpoint)| {
                id != source
                    && !endpoint.panes.is_empty()
                    && unsafe { IsWindow(Some(endpoint.hwnd)) }.as_bool()
            })
        })
    }

    pub(super) fn sibling_pane_preview(
        &self,
        window: u64,
        pane: u64,
    ) -> Option<pane_picker::PreviewSource> {
        WINDOWS.with_borrow(|windows| {
            let endpoint = windows.get(&window)?;
            if !unsafe { IsWindow(Some(endpoint.hwnd)) }.as_bool() {
                return None;
            }
            endpoint
                .panes
                .iter()
                .find(|entry| entry.pane() == pane)
                .map(|entry| entry.preview())
        })
    }

    // Progress can change frequently. Wake open searches without rebuilding
    // and publishing the entire window's pane index on each percentage.
    pub(super) fn notify_activity_searches(&self) {
        let source = self.registry.window_id();
        let subscribers = WINDOWS
            .with_borrow(|windows| search_subscribers(windows, Some(source), SearchScope::Panes));
        for sender in subscribers {
            sender.send(Message::PaneActivityChanged);
        }
    }

    pub(super) fn publish_pane_search_entries(&self) {
        if !self.native_bound {
            return;
        }
        let source = self.registry.window_id();
        let entries = self.pane_search_entries();
        let Some((availability_changed, subscribers)) = WINDOWS.with_borrow_mut(|windows| {
            let endpoint = windows.get_mut(&source)?;
            if endpoint.panes.as_ref() == entries {
                return None;
            }
            let availability_changed = endpoint.panes.is_empty() != entries.is_empty();
            endpoint.panes = entries.into();
            Some((
                availability_changed,
                search_subscribers(windows, Some(source), SearchScope::Panes),
            ))
        }) else {
            return;
        };
        if availability_changed {
            windows_changed();
        } else {
            for sender in subscribers {
                sender.send(Message::WindowSearchChanged);
            }
        }
    }

    pub(super) fn request_window_tab(
        &mut self,
        window: u64,
        group: TabId,
        ctx: &ComponentContext<Self>,
    ) {
        let source = self.registry.window_id();
        if window == source {
            self.select_switched_group(group, ctx);
            return;
        }
        self.request_window_result(window, SearchTarget::Tab(group));
    }

    pub(super) fn request_window_result(&mut self, window: u64, target: SearchTarget) {
        let source = self.registry.window_id();
        if !send_to_window(window, Message::FocusWindowResult(source, target)) {
            self.window_error = Some("That window is no longer available.".into());
        }
    }

    pub(super) fn focus_window_result(
        &mut self,
        source: u64,
        target: SearchTarget,
        ctx: &ComponentContext<Self>,
    ) {
        let entry = match target {
            SearchTarget::Window => {
                if let Some(hwnd) = self.keyboard.hwnd() {
                    foreground(hwnd);
                    return;
                }
                None
            }
            SearchTarget::Tab(group) => tab_title::switcher_leaf(&self.tabs.headers(), group),
            SearchTarget::Pane { group, pane } => self
                .tab_for_pane(pane)
                .filter(|&id| self.tabs.group_id(id) == Some(group)),
        };
        let error = match entry.zip(self.keyboard.hwnd()) {
            Some((entry, hwnd)) if self.tabs.active_id() == Some(entry) => {
                foreground(hwnd);
                return;
            }
            Some((entry, hwnd))
                if self.incoming.is_none() && !self.existing_destination_blocked() =>
            {
                self.tabs.select(entry);
                self.sync_selection(ctx);
                self.activate(ctx);
                foreground(hwnd);
                return;
            }
            Some(_) => "The other window is busy. Try again after its current action finishes.",
            None => match target {
                SearchTarget::Window => "That window is no longer available.",
                SearchTarget::Tab(_) => "That tab has closed or moved to another window.",
                SearchTarget::Pane { .. } => {
                    "That pane has closed or moved to another tab or window."
                }
            },
        };
        let sender = WINDOWS.with_borrow(|windows| windows.get(&source).map(|e| e.sender.clone()));
        if let Some(sender) = sender {
            sender.send(Message::WindowFocusFailed(error));
        }
    }

    pub(super) fn existing_window_menu(&self, all_tabs: bool) -> MenuItem {
        let (key, label, prefix) = if all_tabs {
            (
                "move-all-tabs-existing",
                "Move all terminal tabs to another window",
                MOVE_ALL_PREFIX,
            )
        } else {
            ("move-tab-existing", "Move tab to existing window", "")
        };
        let windows = if self.incoming.is_some()
            || self.outgoing.is_some()
            || (all_tabs && self.terminal_groups().is_empty())
        {
            Vec::new()
        } else {
            WINDOWS.with_borrow(|windows| {
                windows
                    .iter()
                    .filter(|(id, _)| **id != self.registry.window_id())
                    .filter_map(|(id, endpoint)| {
                        if !unsafe { IsWindow(Some(endpoint.hwnd)) }.as_bool() {
                            return None;
                        }
                        let mut title = [0; 256];
                        let len = unsafe { GetWindowTextW(endpoint.hwnd, &mut title) } as usize;
                        let title = String::from_utf16_lossy(&title[..len]);
                        let title = title
                            .strip_prefix("w11term · ")
                            .filter(|s| !s.is_empty())
                            .unwrap_or("Terminal");
                        Some(MenuItem::item(
                            format!("{key}-{id}"),
                            format!("{prefix}{WINDOW_LABEL}{id} · {title}"),
                        ))
                    })
                    .collect()
            })
        };
        if windows.is_empty() {
            MenuItem::disabled(key, label)
        } else {
            MenuItem::submenu(key, label, windows)
        }
    }

    fn terminal_groups(&self) -> Vec<TabId> {
        self.tabs
            .headers()
            .into_iter()
            .filter(|tab| tab.value.pane_id().is_some())
            .map(|tab| tab.group_id())
            .collect()
    }

    fn tab_move_blocker(&self, leaves: &[TabId]) -> Option<&'static str> {
        leaves.iter().find_map(|id| {
            let Page::Terminal(tab) = &self.tabs.get(*id)?.page else {
                return None;
            };
            if (self.tabs.active_id() == Some(*id) && tab.prompt_id.is_some())
                || tab.session.prompts.current().is_some()
            {
                Some("Answer or cancel the SSH prompt before moving the session.")
            } else if tab.files.awaiting_native_result() {
                Some("Finish choosing or preparing files before moving the session.")
            } else if tab.draft.insert_pending() {
                // The acknowledgement belongs to this window's event loop.
                Some("Wait for the draft insert to finish before moving the session.")
            } else if tab.device_busy {
                Some("Wait for the SSH key operation to finish before moving the session.")
            } else {
                None
            }
        })
    }

    pub(super) fn move_tab_window(
        &mut self,
        destination: Option<u64>,
        ctx: &ComponentContext<Self>,
    ) {
        if let Some(group) = self.tabs.active_group_id() {
            self.move_tab_group_to_window(group, destination, ctx);
        }
    }

    pub(super) fn move_tab_group_to_window(
        &mut self,
        group: TabId,
        destination: Option<u64>,
        ctx: &ComponentContext<Self>,
    ) {
        self.start_tab_transfer(destination, TransferKind::Tab(group), ctx);
    }

    pub(super) fn move_all_terminal_tabs(
        &mut self,
        destination: u64,
        ctx: &ComponentContext<Self>,
    ) {
        let groups = self.terminal_groups();
        self.start_tab_transfer(Some(destination), TransferKind::AllTabs(groups), ctx);
    }

    fn group_leaves(&self, groups: &[TabId]) -> Option<Vec<TabId>> {
        let mut leaves = Vec::new();
        for group in groups {
            leaves.extend(self.tabs.group_layout(*group)?.leaves());
        }
        Some(leaves)
    }

    fn start_tab_transfer(
        &mut self,
        destination: Option<u64>,
        kind: TransferKind,
        ctx: &ComponentContext<Self>,
    ) {
        let groups = kind.tab_groups();
        if self.outgoing.is_some() || self.incoming.is_some() || groups.is_empty() {
            return;
        }
        let Some(leaves) = self.group_leaves(groups) else {
            return;
        };
        if let Some(reason) = self.tab_move_blocker(&leaves) {
            self.window_error = Some(reason.into());
            return;
        }
        let Some(panes) = leaves
            .into_iter()
            .map(|leaf| self.tabs.get(leaf)?.pane_id())
            .collect::<Option<Vec<_>>>()
        else {
            return;
        };
        if let Err(error) = self.start_window_transfer(panes, destination, kind, None, ctx) {
            self.window_error = Some(format!("{error:#}"));
        }
    }

    pub(super) fn move_pane_to_window(
        &mut self,
        source: TabId,
        placement: Option<(PaneDestination, Direction)>,
        ctx: &ComponentContext<Self>,
    ) {
        if self.incoming.is_some() || self.outgoing.is_some() || self.move_source() != Some(source)
        {
            return;
        }
        if placement.is_none() && !self.active_tab_has_split() {
            return;
        }
        if let Some(reason) = self.tab_move_blocker(&[source]) {
            self.window_error = Some(reason.into());
            return;
        }
        let Some(group) = self.tabs.group_id(source) else {
            return;
        };
        let Some(pane) = self.tabs.get(source).and_then(AppTab::pane_id) else {
            return;
        };
        let result = self.start_window_transfer(
            vec![pane],
            placement.map(|(target, _)| target.window),
            TransferKind::Pane {
                group,
                source,
                placement,
            },
            None,
            ctx,
        );
        if let Err(error) = result {
            self.window_error = Some(format!("{error:#}"));
        }
    }

    pub(super) fn control_move_pane(
        &mut self,
        pane: u64,
        target_pane: u64,
        direction: Direction,
        activate: bool,
        reply: WindowReply,
        ctx: &ComponentContext<Self>,
    ) {
        let placement = (|| -> anyhow::Result<_> {
            anyhow::ensure!(
                self.incoming.is_none() && self.outgoing.is_none(),
                "This window already has a transfer in progress"
            );
            let source = self
                .tab_for_pane(pane)
                .with_context(|| format!("unknown pane {pane}"))?;
            let group = self
                .tabs
                .group_id(source)
                .context("The source pane has no tab")?;
            if let Some(reason) = self.tab_move_blocker(&[source]) {
                anyhow::bail!(reason);
            }
            let (window, target_group) = self.registry.pane_location(target_pane)?;
            let target = PaneDestination {
                window,
                group: target_group,
                pane: target_pane,
            };
            anyhow::ensure!(
                window != self.registry.window_id() || target_group != group,
                "Choose a target pane in another tab"
            );
            anyhow::ensure!(
                window == self.registry.window_id() || self.tabs.entries().len() > 1,
                "Moving the last pane would close its window"
            );
            Ok((source, group, target))
        })();
        let (source, group, target) = match placement {
            Ok(placement) => placement,
            Err(error) => {
                let _ = reply.send(Err(format!("{error:#}")));
                return;
            }
        };
        if target.window == self.registry.window_id() {
            let result = self
                .control_move_local_pane(source, group, target, direction, activate, ctx)
                .map(|()| moved_pane_reply(pane, target, direction, activate));
            let _ = reply.send(result.map_err(|error| format!("{error:#}")));
        } else {
            let control = Rc::new(ControlMove {
                activate,
                window_name: None,
                reply: RefCell::new(Some(reply)),
            });
            if let Err(error) = self.start_window_transfer(
                vec![pane],
                Some(target.window),
                TransferKind::Pane {
                    group,
                    source,
                    placement: Some((target, direction)),
                },
                Some(control.clone()),
                ctx,
            ) {
                control.finish(Err(format!("{error:#}")));
            }
        }
    }

    pub(super) fn control_move_tab(
        &mut self,
        pane: u64,
        destination: Option<u64>,
        window_name: Option<TabTitle>,
        activate: bool,
        reply: WindowReply,
        ctx: &ComponentContext<Self>,
    ) {
        let control = Rc::new(ControlMove {
            activate: activate || destination.is_none(),
            window_name,
            reply: RefCell::new(Some(reply)),
        });
        let result = (|| -> anyhow::Result<()> {
            anyhow::ensure!(
                self.incoming.is_none() && self.outgoing.is_none(),
                "This window already has a transfer in progress"
            );
            anyhow::ensure!(
                destination != Some(self.registry.window_id()),
                "Choose a different destination window"
            );
            let entry = self
                .tab_for_pane(pane)
                .with_context(|| format!("unknown pane {pane}"))?;
            let group = self
                .tabs
                .group_id(entry)
                .context("The source pane has no tab")?;
            let leaves = self
                .group_leaves(&[group])
                .context("The source tab is closed")?;
            anyhow::ensure!(
                self.tabs.entries().len() > leaves.len(),
                "Moving the last tab would close its window"
            );
            if let Some(reason) = self.tab_move_blocker(&leaves) {
                anyhow::bail!(reason);
            }
            let panes = leaves
                .into_iter()
                .map(|leaf| self.tabs.get(leaf)?.pane_id())
                .collect::<Option<Vec<_>>>()
                .context("The source tab has a missing pane")?;
            self.start_window_transfer(
                panes,
                destination,
                TransferKind::Tab(group),
                Some(control.clone()),
                ctx,
            )
        })();
        if let Err(error) = result {
            control.finish(Err(format!("{error:#}")));
        }
    }

    fn control_move_local_pane(
        &mut self,
        source: TabId,
        group: TabId,
        destination: PaneDestination,
        side: Direction,
        activate: bool,
        ctx: &ComponentContext<Self>,
    ) -> anyhow::Result<()> {
        let target = self
            .pane_transfer_target(destination)
            .context("The target pane is busy")?;
        let active_group = self.tabs.active_group_id();
        let before = self.tabs.active_id();
        if self.pointer_over == Some(source) {
            self.change_pointer_pane(None);
        }
        let moved = if activate {
            self.tabs.move_to_existing_tab(source, target, side)
        } else {
            self.tabs.move_to_tab_in_background(source, target, side)
        };
        anyhow::ensure!(moved, "Could not move the pane into its target tab");
        self.mru_groups
            .retain(|g| self.tabs.group_layout(*g).is_some());
        self.refresh_after_transfer(
            self.tabs.active_id() != before,
            active_group.is_some_and(|active| active == group || active == destination.group),
            ctx,
        );
        Ok(())
    }

    fn active_tab_has_split(&self) -> bool {
        matches!(
            self.tabs.active_layout(),
            Some(w11term::pane_layout::Layout::Split { .. })
        )
    }

    pub(super) fn can_detach_pane_to_window(&self) -> bool {
        self.incoming.is_none()
            && self.outgoing.is_none()
            && self.active_tab_has_split()
            && self
                .move_source()
                .is_some_and(|id| self.tab_move_blocker(&[id]).is_none())
    }

    fn start_window_transfer(
        &mut self,
        panes: Vec<u64>,
        destination: Option<u64>,
        kind: TransferKind,
        control: Option<Rc<ControlMove>>,
        ctx: &ComponentContext<Self>,
    ) -> anyhow::Result<()> {
        let source = self.registry.window_id();
        let foreground_source = if destination.is_none() && control.is_none() {
            self.foreground_source()
        } else {
            None
        };
        let (destination, new_window, target) = if let Some(destination) = destination {
            let target = WINDOWS.with_borrow(|windows| {
                let endpoint = windows.get(&destination)?;
                (destination != source
                    && windows.contains_key(&source)
                    && unsafe { IsWindow(Some(endpoint.hwnd)) }.as_bool())
                .then(|| endpoint.sender.clone())
            });
            let target = target.context("That window is no longer available.")?;
            (destination, None, Some(target))
        } else {
            let new_window = self
                .reserve_child_window(None)
                .context("Opening another window")?;
            (new_window.registry.window_id(), Some(new_window), None)
        };
        static NEXT_TRANSFER: AtomicU64 = AtomicU64::new(1);
        let transfer = Rc::new(Transfer {
            ticket: NEXT_TRANSFER.fetch_add(1, Ordering::Relaxed),
            destination,
            new_window,
            panes,
            kind,
            control,
            source: ctx.sender(),
            foreground_source,
            target: RefCell::new(target),
            payload: Default::default(),
            pin: Default::default(),
            phase: Default::default(),
            started: Instant::now(),
        });
        self.window_error = None;
        self.outgoing = Some(transfer.clone());
        let started = if transfer.new_window.is_some() {
            let launch = WindowLaunch {
                options: Options {
                    window_name: transfer
                        .control
                        .as_ref()
                        .and_then(|control| control.window_name.clone()),
                    ..self.window_launch.clone()
                },
                opening: None,
                warning: None,
                transfer: Some(transfer.clone()),
                child: None,
            };
            ctx.open_window(View::component::<Self>(launch))
        } else {
            WINDOWS.with_borrow_mut(|windows| {
                if let Some(endpoint) = windows.get_mut(&source) {
                    endpoint.outgoing = Rc::downgrade(&transfer);
                }
            });
            transfer.send_target(Message::TransferRequest(source, transfer.id()))
        };
        if started {
            self.arm_window_tick(ctx);
        } else {
            self.cancel_transfer(transfer.id(), ctx);
        }
        Ok(())
    }

    pub(super) fn existing_destination_blocked(&self) -> bool {
        self.tabs.entries().is_empty()
            || self.outgoing.is_some()
            || self.title_editor.is_some()
            || self.close_review.is_some()
            || self.clipboard.is_open()
            || self
                .tabs
                .active_id()
                .is_some_and(|id| self.tab_move_blocker(&[id]).is_some())
    }

    fn pane_transfer_target(&self, target: PaneDestination) -> Option<TabId> {
        let id = self.tab_for_pane(target.pane)?;
        (target.window == self.registry.window_id()
            && self.tabs.group_id(id) == Some(target.group)
            && self.tab_move_blocker(&[id]).is_none())
        .then_some(id)
    }

    pub(super) fn accept_transfer(&mut self, source: u64, id: u64, ctx: &ComponentContext<Self>) {
        let offer = WINDOWS.with_borrow(|windows| windows.get(&source)?.outgoing.upgrade());
        let Some(offer) = offer.filter(|offer| {
            offer.id() == id
                && offer.destination == self.registry.window_id()
                && offer.phase.get() == TransferPhase::Opening
        }) else {
            return;
        };
        if self.incoming.is_some()
            || self.existing_destination_blocked()
            || matches!(offer.kind, TransferKind::Pane { placement: Some((target, _)), .. } if self.pane_transfer_target(target).is_none())
        {
            offer.phase.set(TransferPhase::Canceled);
            offer.source.send(Message::TransferCanceled(id));
            return;
        }
        offer.phase.set(TransferPhase::Ready);
        offer.source.send(Message::TransferReady(id));
        self.incoming = Some(offer);
        self.arm_window_tick(ctx);
    }

    pub(super) fn offer_group(&mut self, id: u64, ctx: &ComponentContext<Self>) {
        let Some(offer) = self.outgoing.clone().filter(|o| o.id() == id) else {
            return;
        };
        if offer.phase.get() != TransferPhase::Ready {
            return;
        }
        if offer
            .control
            .as_ref()
            .is_some_and(|control| control.abandoned())
        {
            self.cancel_transfer(id, ctx);
            return;
        }
        let groups = offer.kind.tab_groups();
        let leaves = match &offer.kind {
            TransferKind::AllTabs(groups) if *groups != self.terminal_groups() => None,
            TransferKind::Tab(_) | TransferKind::AllTabs(_) => self.group_leaves(groups),
            TransferKind::Pane {
                group,
                source,
                placement,
            } if self.tabs.group_id(*source) == Some(*group)
                && (if offer.control.is_some() {
                    self.tabs.entries().len() > 1
                } else {
                    self.move_source() == Some(*source)
                })
                && (placement.is_some() || self.active_tab_has_split()) =>
            {
                Some(vec![*source])
            }
            TransferKind::Pane { .. } => None,
        };
        let Some(leaves) = leaves else {
            self.cancel_transfer(id, ctx);
            return;
        };
        if offer.control.is_some()
            && matches!(offer.kind, TransferKind::Tab(_))
            && self.tabs.entries().len() == leaves.len()
        {
            self.cancel_transfer(id, ctx);
            return;
        }
        let panes: Vec<_> = leaves
            .iter()
            .filter_map(|leaf| self.tabs.get(*leaf)?.pane_id())
            .collect();
        if panes != offer.panes {
            self.cancel_transfer(id, ctx);
            return;
        }
        if let Some(reason) = self.tab_move_blocker(&leaves) {
            self.cancel_transfer(id, ctx);
            self.window_error = Some(reason.into());
            return;
        }
        let Ok(pin) = self.registry.begin_transfer(&panes) else {
            self.cancel_transfer(id, ctx);
            return;
        };
        offer.pin.replace(Some(pin));
        for leaf in leaves {
            if let Some(AppTab {
                page: Page::Terminal(tab),
                ..
            }) = self.tabs.get_mut(leaf)
            {
                tab.end_pointer_gesture();
            }
        }
        let before = self.tabs.active_id();
        let changed_layout = self
            .tabs
            .active_group_id()
            .is_some_and(|group| offer.includes_group(group));
        let payload = match &offer.kind {
            TransferKind::Tab(_) | TransferKind::AllTabs(_) => {
                OfferedTabs::take(&mut self.tabs, groups).map(TransferPayload::Tabs)
            }
            TransferKind::Pane { source, .. } => {
                self.tabs.detach_pane(*source).map(TransferPayload::Pane)
            }
        };
        let Some(payload) = payload else {
            self.cancel_transfer(id, ctx);
            return;
        };
        let source_selection_changed = self.tabs.active_id() != before;
        if source_selection_changed {
            self.keyboard.set_target(None);
        }
        offer.payload.replace(Some(payload));
        offer.phase.set(TransferPhase::Offered);
        self.mru_groups
            .retain(|g| self.tabs.group_layout(*g).is_some());
        self.refresh_after_transfer(source_selection_changed, changed_layout, ctx);
        if !offer.send_target(Message::TransferClaim(id)) {
            self.cancel_transfer(id, ctx);
        }
    }

    fn refresh_after_transfer(
        &mut self,
        selection_changed: bool,
        layout_changed: bool,
        ctx: &ComponentContext<Self>,
    ) {
        self.sync_selection(ctx);
        if selection_changed {
            self.activate(ctx);
        } else if layout_changed {
            self.initial_grid.set(None);
            self.refresh_split_layout(ctx);
        } else {
            self.publish_panes();
            self.refresh_open_commands();
        }
    }

    pub(super) fn claim_group(&mut self, id: u64, ctx: &ComponentContext<Self>) {
        let Some(offer) = self
            .incoming
            .clone()
            .filter(|o| o.id() == id && o.phase.get() == TransferPhase::Offered)
        else {
            return;
        };
        let existing = offer.new_window.is_none();
        let placement = match offer.kind {
            TransferKind::Pane { placement, .. } => placement,
            TransferKind::Tab(_) | TransferKind::AllTabs(_) => None,
        };
        let target = placement
            .and_then(|(target, side)| self.pane_transfer_target(target).map(|id| (id, side)));
        if (existing && self.existing_destination_blocked())
            || (placement.is_some() && target.is_none())
            || offer
                .control
                .as_ref()
                .is_some_and(|control| control.abandoned())
        {
            self.reject_claim(&offer, ctx);
            return;
        }
        let Some(payload) = offer.payload.take() else {
            return;
        };
        let select = offer
            .control
            .as_ref()
            .is_none_or(|control| control.activate);
        let leaves = match payload {
            TransferPayload::Tabs(payload) => payload.receive(&mut self.tabs, select),
            TransferPayload::Pane(pane) => {
                if let Some((target, side)) = target {
                    match self
                        .tabs
                        .insert_detached_pane_with_focus(pane, target, side, select)
                    {
                        Ok(id) => vec![id],
                        Err(pane) => {
                            offer.payload.replace(Some(TransferPayload::Pane(pane)));
                            self.reject_claim(&offer, ctx);
                            return;
                        }
                    }
                } else {
                    vec![self.tabs.open_detached_pane_as_tab(*pane)]
                }
            }
        };
        let changed_layout = leaves.iter().any(|id| self.tabs.visible(*id));
        let cursor_shape = self.appearance.read().unwrap().default_cursor_style.shape();
        for leaf in leaves {
            if let Some(AppTab {
                page: Page::Terminal(live),
                ..
            }) = self.tabs.get_mut(leaf)
            {
                live.surface.window_hidden();
                let _ = live
                    .session
                    .input
                    .send(Command::SetDefaultCursorShape(cursor_shape));
                live.surface = PaneSurface::default();
                live.last_size = Default::default();
                live.files.bind_window(ctx.sender());
                live.hover = Default::default();
                live.find.input = ElementRef::new();
                live.find.focused = false;
                live.find.epoch += 1;
                live.last_click = None;
            }
        }
        self.refresh_after_transfer(select, changed_layout, ctx);
        offer.phase.set(TransferPhase::Claimed);
        offer.pin.take();
        self.incoming = None;
        let foreground_source = offer.foreground_source.and_then(registered_hwnd);
        if let Some(hwnd) = self.keyboard.hwnd()
            && activate_on_ready(
                existing,
                offer.control.is_none(),
                foreground_source,
                foreground_root(),
            )
        {
            foreground(hwnd);
        }
        if !offer.source.send(Message::TransferDone(id)) {
            offer.reply_to_control_move();
        }
    }

    fn reject_claim(&mut self, offer: &Transfer, ctx: &ComponentContext<Self>) {
        offer.phase.set(TransferPhase::Canceled);
        offer.source.send(Message::TransferCanceled(offer.id()));
        self.cancel_transfer(offer.id(), ctx);
    }

    pub(super) fn finish_transfer(&mut self, id: u64, ctx: &ComponentContext<Self>) {
        if let Some(offer) = self
            .outgoing
            .take_if(|o| o.id() == id && o.phase.get() == TransferPhase::Claimed)
        {
            if self.tabs.entries().is_empty() {
                let _ = ctx.window().request_close();
            }
            offer.reply_to_control_move();
        }
    }

    pub(super) fn cancel_transfer(&mut self, id: u64, ctx: &ComponentContext<Self>) {
        if let Some(offer) = self.incoming.take_if(|o| o.id() == id) {
            if offer.new_window.is_some() && self.tabs.entries().is_empty() {
                let _ = ctx.window().request_close();
            }
            return;
        }
        let Some(offer) = self.outgoing.as_ref().filter(|o| o.id() == id).cloned() else {
            return;
        };
        if offer.phase.get() == TransferPhase::Claimed {
            self.finish_transfer(id, ctx);
            return;
        }
        offer.phase.set(TransferPhase::Canceled);
        self.outgoing = None;
        if let Some(payload) = offer.payload.take() {
            let before = self.tabs.active_id();
            match payload {
                TransferPayload::Tabs(tabs) => tabs.return_to(&mut self.tabs),
                TransferPayload::Pane(pane) => self.tabs.return_detached_pane(*pane),
            }
            let changed_layout = self
                .tabs
                .active_group_id()
                .is_some_and(|group| offer.includes_group(group));
            self.refresh_after_transfer(self.tabs.active_id() != before, changed_layout, ctx);
        }
        offer.pin.take();
        offer.cancel_target();
        if let Some(control) = &offer.control {
            let message = match offer.kind {
                TransferKind::Tab(_) => "Could not move the tab to the target window",
                _ => "Could not move the pane to the target tab",
            };
            control.finish(Err(message.into()));
        }
        self.window_error = Some(
            match offer.kind {
                TransferKind::Tab(_) => {
                    "The tab could not move. It is still available in this window."
                }
                TransferKind::AllTabs(_) => {
                    "The tabs could not move. They are still available in this window."
                }
                TransferKind::Pane { .. } => {
                    "The pane could not move. It is still available in this window."
                }
            }
            .into(),
        );
    }
}

pub(super) fn send_to_window(window: u64, message: Message) -> bool {
    let sender = WINDOWS.with_borrow(|windows| {
        let endpoint = windows.get(&window)?;
        unsafe { IsWindow(Some(endpoint.hwnd)) }
            .as_bool()
            .then(|| endpoint.sender.clone())
    });
    sender.is_some_and(|sender| sender.send(message))
}

fn foreground_root() -> Option<HWND> {
    let foreground = unsafe { GetForegroundWindow() };
    if foreground.is_invalid() {
        return None;
    }
    let root = unsafe { GetAncestor(foreground, GA_ROOT) };
    (!root.is_invalid()).then_some(root)
}

fn registered_hwnd(id: u64) -> Option<HWND> {
    WINDOWS.with_borrow(|windows| windows.get(&id).map(|endpoint| endpoint.hwnd))
}

fn activate_on_ready(
    existing: bool,
    interactive: bool,
    foreground_source: Option<HWND>,
    current_foreground: Option<HWND>,
) -> bool {
    interactive
        && (existing || foreground_source.is_some_and(|source| Some(source) == current_foreground))
}

fn last_input_time() -> Option<u32> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut input = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        ..Default::default()
    };
    unsafe { GetLastInputInfo(&mut input) }
        .as_bool()
        .then_some(input.dwTime)
}

pub(super) struct ChildActivation {
    source: u64,
    bound_at: Option<Instant>,
    input_at_bind: Option<u32>,
    idle_since: Option<u32>,
    verifying: bool,
}

impl ChildActivation {
    pub(super) fn new(source: u64) -> Self {
        Self {
            source,
            bound_at: None,
            input_at_bind: None,
            idle_since: None,
            verifying: false,
        }
    }

    fn advance(
        mut self,
        ready: bool,
        source: Option<HWND>,
        child: HWND,
        current: Option<HWND>,
        last_input: Option<u32>,
        activate: impl FnOnce(),
    ) -> Option<Self> {
        let source = source?;
        // WindowTick runs both immediately and on a timer. The first two
        // observations can be adjacent, before XAML finishes its focus work.
        let binding = self.bound_at.is_none();
        if binding {
            self.input_at_bind = last_input;
        }
        let age = self.bound_at.get_or_insert_with(Instant::now).elapsed();
        if self.idle_since.is_some() && self.idle_since != last_input {
            return None;
        }
        if age >= Duration::from_millis(600) {
            // A busy UI thread can spend the entire retry interval presenting
            // the first frame. Allow just the first attempt, and only if the
            // original window still owns input and the desktop stayed idle.
            if !self.verifying
                && age < Duration::from_secs(2)
                && current == Some(source)
                && self.input_at_bind.is_some()
                && self.input_at_bind == last_input
            {
                if !ready {
                    return Some(self);
                }
                activate();
            }
            return None;
        }
        if current == Some(child) {
            // Observing the child once does not rule out a delayed bounce to
            // the opener. Keep watching without issuing another activation.
            return self.verify(last_input);
        }
        if current != Some(source) {
            return None;
        }
        if !ready {
            // A normal bind defers activation until the first rendered frame.
            // Extra ticks waiting on visibility must also respect user input.
            if !binding {
                self.idle_since = Some(last_input?);
            }
            return Some(self);
        }
        // A pending XAML focus change can return focus to the source even
        // after SetForegroundWindow succeeds. Allow one follow-up attempt
        // only if the user has not interacted with the desktop since then.
        activate();
        if self.verifying {
            return None;
        }
        self.verify(last_input)
    }

    fn verify(self, last_input: Option<u32>) -> Option<Self> {
        Some(Self {
            idle_since: Some(last_input?),
            verifying: true,
            ..self
        })
    }
}

pub(super) fn foreground(hwnd: HWND) {
    // Both terminal windows are owned by this UI thread. Restore before activating.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

impl Drop for TerminalApp {
    fn drop(&mut self) {
        if WINDOWS
            .try_with(|windows| windows.borrow_mut().remove(&self.registry.window_id()))
            .is_ok_and(|window| window.is_some())
        {
            windows_changed();
        }
        if let Some(offer) = &self.incoming {
            offer.phase.set(TransferPhase::Canceled);
            offer.source.send(Message::TransferCanceled(offer.id()));
        }
        if let Some(offer) = &self.outgoing
            && offer.phase.get() != TransferPhase::Claimed
            && offer.payload.borrow().is_none()
        {
            offer.phase.set(TransferPhase::Canceled);
            offer.cancel_target();
        }
        let _ = self.registry.unregister();
        // Only the entries still owned by this window are being dropped.
        // A tab in a transfer payload may already belong to another window.
        for entry in self.tabs.entries() {
            entry.value.request_shutdown();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn child_focus_waits_for_the_bound_window_and_rechecks_the_initiator() {
        let source = Some(HWND(std::ptr::without_provenance_mut(1)));
        let other = Some(HWND(std::ptr::without_provenance_mut(2)));
        let child = HWND(std::ptr::without_provenance_mut(3));
        let unexpected = || panic!("unexpected activation");
        let request = ChildActivation::new(1)
            .advance(false, source, child, source, Some(1), unexpected)
            .unwrap();
        let mut activated = false;
        let check = request
            .advance(true, source, child, source, Some(2), || activated = true)
            .unwrap();
        assert!(activated);
        assert!(
            check
                .advance(true, source, child, Some(child), Some(2), unexpected)
                .is_some()
        );
        for bound in [false, true] {
            for (owner, current) in [
                (source, other),
                (source, None),
                (None, source),
                (None, None),
            ] {
                assert!(
                    ChildActivation::new(1)
                        .advance(bound, owner, child, current, Some(1), unexpected)
                        .is_none()
                );
            }
        }
    }

    #[test]
    fn child_focus_retries_once_only_for_the_idle_source() {
        let source = Some(HWND(std::ptr::without_provenance_mut(1)));
        let child = HWND(std::ptr::without_provenance_mut(2));
        let other = Some(HWND(std::ptr::without_provenance_mut(3)));
        for (current, input, retry) in [
            (source, Some(10), true),
            (source, Some(11), false),
            (source, None, false),
            (other, Some(10), false),
            (None, Some(10), false),
            (Some(child), Some(11), false),
        ] {
            let mut attempts = 0;
            let check = ChildActivation::new(1)
                .advance(true, source, child, source, Some(10), || attempts += 1)
                .unwrap();
            assert_eq!(attempts, 1);
            assert!(
                check
                    .advance(true, source, child, current, input, || attempts += 1)
                    .is_none()
            );
            assert_eq!(attempts, if retry { 2 } else { 1 });
        }
        assert!(
            ChildActivation::new(1)
                .advance(true, source, child, source, None, || {})
                .is_none()
        );
    }

    #[test]
    fn child_focus_waits_for_visibility_and_recovers_one_delayed_idle_bounce() {
        let source = Some(HWND(std::ptr::without_provenance_mut(1)));
        let child = HWND(std::ptr::without_provenance_mut(2));
        let mut attempts = 0;
        let mut pending = Some(ChildActivation::new(1));
        for (ready, current, expected) in [
            (false, source, 0),
            (false, source, 0),
            (false, source, 0),
            (true, source, 1),
            (true, Some(child), 1),
            (true, Some(child), 1),
            (true, source, 2),
        ] {
            pending = pending
                .unwrap()
                .advance(ready, source, child, current, Some(10), || attempts += 1);
            assert_eq!(attempts, expected);
        }
        assert!(pending.is_none());
    }

    #[test]
    fn child_focus_expires_and_never_follows_a_user_back_to_the_source() {
        let source = Some(HWND(std::ptr::without_provenance_mut(1)));
        let child = HWND(std::ptr::without_provenance_mut(2));
        let unexpected = || panic!("unexpected activation");
        let waiting = ChildActivation::new(1)
            .advance(false, source, child, source, Some(10), unexpected)
            .unwrap()
            .advance(false, source, child, source, Some(10), unexpected)
            .unwrap();
        assert!(
            waiting
                .advance(true, source, child, source, Some(11), unexpected)
                .is_none()
        );
        for current in [source, Some(child)] {
            let pending = ChildActivation::new(1)
                .advance(true, source, child, Some(child), Some(10), unexpected)
                .unwrap();
            assert!(
                pending
                    .advance(true, source, child, current, Some(11), unexpected)
                    .is_none()
            );
        }
        for ready in [false, true] {
            let mut pending = ChildActivation::new(1);
            pending.bound_at = Some(Instant::now() - Duration::from_secs(1));
            assert!(
                pending
                    .advance(ready, source, child, source, Some(10), unexpected)
                    .is_none()
            );
        }
    }

    #[test]
    fn child_focus_allows_one_late_first_frame_only_for_an_idle_opener() {
        let source = Some(HWND(std::ptr::without_provenance_mut(1)));
        let child = HWND(std::ptr::without_provenance_mut(2));
        let other = Some(HWND(std::ptr::without_provenance_mut(3)));
        let unexpected = || panic!("unexpected activation");
        let after_binding = |input, age| {
            let mut request = ChildActivation::new(1)
                .advance(false, source, child, source, input, unexpected)
                .unwrap();
            request.bound_at = Some(Instant::now() - age);
            request
        };
        let late = Duration::from_millis(800);
        let mut attempts = 0;
        let waiting = after_binding(Some(10), late)
            .advance(false, source, child, source, Some(10), unexpected)
            .expect("still waiting on first presentation");
        assert!(
            waiting
                .advance(true, source, child, source, Some(10), || attempts += 1)
                .is_none()
        );
        assert_eq!(attempts, 1);

        for (at_bind, current, input) in [
            (Some(10), source, Some(11)),
            (Some(10), source, None),
            (None, source, Some(10)),
            (None, source, None),
            (Some(10), None, Some(10)),
            (Some(10), other, Some(10)),
            (Some(10), Some(child), Some(10)),
        ] {
            assert!(
                after_binding(at_bind, late)
                    .advance(true, source, child, current, input, unexpected)
                    .is_none()
            );
        }
        assert!(
            after_binding(Some(10), Duration::from_secs(3))
                .advance(true, source, child, source, Some(10), unexpected)
                .is_none()
        );
        let mut attempted = ChildActivation::new(1)
            .advance(false, source, child, source, Some(10), unexpected)
            .unwrap()
            .advance(true, source, child, source, Some(10), || attempts += 1)
            .unwrap();
        attempted.bound_at = Some(Instant::now() - late);
        assert!(
            attempted
                .advance(true, source, child, source, Some(10), unexpected)
                .is_none()
        );
        assert_eq!(attempts, 2);
    }

    #[test]
    fn child_focus_can_settle_after_early_activation_during_binding() {
        let source = Some(HWND(std::ptr::without_provenance_mut(1)));
        let child = HWND(std::ptr::without_provenance_mut(2));
        let mut activated = false;
        let check = ChildActivation::new(1)
            .advance(false, source, child, Some(child), Some(10), || {
                panic!("already active")
            })
            .unwrap();
        assert!(
            check
                .advance(true, source, child, source, Some(10), || activated = true)
                .is_none()
        );
        assert!(activated);
    }

    #[test]
    fn a_new_window_only_activates_if_its_source_kept_foreground() {
        let source = HWND(std::ptr::without_provenance_mut(1));
        let other = HWND(std::ptr::without_provenance_mut(2));

        assert!(activate_on_ready(false, true, Some(source), Some(source)));
        assert!(!activate_on_ready(false, true, Some(source), Some(other)));
        assert!(!activate_on_ready(false, true, Some(source), None));
        assert!(!activate_on_ready(false, true, None, Some(source)));
        assert!(!activate_on_ready(false, true, None, None));
        assert!(!activate_on_ready(false, false, Some(source), Some(source)));
        assert!(activate_on_ready(true, true, None, Some(other)));
        assert!(!activate_on_ready(true, false, None, Some(other)));
    }

    use command_palette::SearchTab;

    fn search_windows<'a>(
        query: &str,
        source: u64,
        windows: impl IntoIterator<Item = WindowChoice<'a>>,
    ) -> Vec<command_palette::Row> {
        match_windows(query, source, windows).rows
    }

    fn choice<'a>(
        (window, name, tab, summon): (u64, Option<&'a TabTitle>, &'a SearchTab, Option<Chord>),
    ) -> WindowChoice<'a> {
        WindowChoice {
            window,
            name,
            tabs: std::slice::from_ref(tab),
            active_group: Some(tab.group),
            summon,
            ..Default::default()
        }
    }

    #[test]
    fn window_search_selects_one_coherent_tab_and_preserves_the_active_title() {
        let mut tabs = [
            SearchTab::fixture(17, "conclav.dev"),
            SearchTab::fixture(31, "Windows PowerShell"),
            SearchTab::fixture(42, "conclav.io"),
        ];
        tabs[0].state.split = true;
        tabs[0].state.unread = true;
        tabs[2].state.color = TabColor::Blue;
        tabs[0].state.activity = Some(taskbar::ActivityKind::Error);
        tabs[0].activity = Some(taskbar::Activity {
            kind: taskbar::ActivityKind::Error,
            label: "Reply interrupted".into(),
        });
        let name = TabTitle::try_from("Production".to_owned()).unwrap();
        let search = |query| {
            match_windows(
                query,
                1,
                [WindowChoice {
                    window: 2,
                    name: Some(&name),
                    active_group: Some(31),
                    tabs: &tabs,
                    minimized: true,
                    ..Default::default()
                }],
            )
        };
        for q in ["", "Window 2", "prod !dev", "minimized pwrsh", "powershell"] {
            let results = search(q);
            assert_eq!(results.rows.len(), 1, "{q}");
            assert!(results.window_matches.is_empty());
            assert!(results.match_offer(0).is_none(), "{q}");
            assert_eq!(results.rows[0].chord, "Minimized · Windows PowerShell");
        }
        for q in [
            "prod .dev$",
            "Tab 1",
            "Window 2 clvdev minimized",
            "conclav",
            "is:unread is:split",
        ] {
            let results = search(q);
            assert_eq!(results.rows.len(), 1, "{q}");
            assert_eq!(results.window_matches.get(&2), Some(&17));
            assert!(matches!(
                results.match_offer(0),
                Some((
                    command_palette::CommandId::FocusWindow(2),
                    pane_picker::CommandAction::FocusTabMatch(17)
                ))
            ));
            assert!(results.rows[0].chord.contains("Tab 1 · "));
            assert!(
                results.rows[0]
                    .chord
                    .ends_with("conclav.dev · Active · Windows PowerShell")
            );
        }
        assert_eq!(search("color:blue").window_matches.get(&2), Some(&42));
        let interrupted = search("minimized is:error interrupted");
        assert_eq!(interrupted.window_matches.get(&2), Some(&17));
        assert_eq!(
            interrupted.rows[0].chord,
            "Minimized · Tab 1 · Reply interrupted · conclav.dev · Active · Windows PowerShell"
        );
        assert!(search("has:status color:blue").rows.is_empty());
        assert!(search("is:working").rows.is_empty());
        assert!(matches!(
            search("color:blue").match_offer(0),
            Some((_, pane_picker::CommandAction::FocusTabMatch(42)))
        ));
        assert_eq!(
            search("Tab 3 color:blue").rows[0].chord,
            "Minimized · Tab 3 · Blue · conclav.io · Active · Windows PowerShell"
        );
        for q in [
            "Tab 2 .dev$",
            "Window 1 is:split",
            "is:unread color:blue",
            ".dev$ .io$",
            "!powershell",
            "Tab 10",
        ] {
            assert!(search(q).rows.is_empty(), "{q}");
        }
    }

    #[test]
    fn window_picker_combines_names_and_active_titles_and_keeps_window_ids_exact() {
        use command_palette::CommandId;

        let name = TabTitle::try_from("Production Fleet".to_string()).unwrap();
        let console = SearchTab::fixture(1, "Local console");
        let logs = SearchTab::fixture(2, "Build logs");
        let windows = [
            (1, Some(&name), &console, None),
            (2, Some(&name), &logs, None),
            (12, None, &logs, None),
        ]
        .map(choice);
        let rows = search_windows("fleet BUILD", 1, windows);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, CommandId::FocusWindow(2));
        assert_eq!(rows[0].label, "Window 2 · Production Fleet");
        assert_eq!(rows[0].chord, "Build logs");

        let rows = search_windows("prdflt BLG", 1, windows);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, CommandId::FocusWindow(2));

        let rows = search_windows("window 2 build", 1, windows);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, CommandId::FocusWindow(2));
        assert!(search_windows("window 2 window 12", 1, windows).is_empty());

        let rows = search_windows(
            r"^production\ fleet$ ^build | ^compile !console",
            1,
            windows,
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, CommandId::FocusWindow(2));
        let rows = search_windows(r"^window\ 2$ 'logs'", 1, windows);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, CommandId::FocusWindow(2));

        let rows = search_windows("production fleet", 1, windows);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, CommandId::FocusWindow(2));
        assert_eq!(rows[1].id, CommandId::FocusWindow(1));
        assert_eq!(rows[1].chord, "Local console · Current");

        let rows = search_windows(
            "blg",
            1,
            [
                (2, None, &logs, None),
                (12, None, &SearchTab::fixture(3, "Old blg"), None),
            ]
            .map(choice),
        );
        assert_eq!(rows[0].id, CommandId::FocusWindow(12));
        assert_eq!(rows[1].id, CommandId::FocusWindow(2));
    }

    #[test]
    fn window_shortcuts_are_searchable_separately_from_the_name_and_title() {
        use command_palette::CommandId;
        let name = TabTitle::try_from("Production".to_string()).unwrap();
        let ssh = SearchTab::fixture(1, "SSH");
        let windows = [
            (1, Some(&name), &ssh, Some("Ctrl+Alt+F8".parse().unwrap())),
            (2, Some(&name), &ssh, Some("Ctrl+Alt+F9".parse().unwrap())),
            (3, None, &ssh, None),
        ]
        .map(choice);
        let rows = search_windows("^production$ ^ctrl+alt+f8$ ^ssh$", 1, windows);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, CommandId::FocusWindow(1));
        assert_eq!(rows[0].label, "Window 1 · Production");
        assert_eq!(rows[0].chord, "Ctrl+Alt+F8 · SSH · Current");
        let rows = search_windows("window 2 f9", 1, windows);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].chord, "Ctrl+Alt+F9 · SSH");
        assert!(search_windows("window 3 f9", 1, windows).is_empty());
        assert_eq!(search_windows("!ctrl+alt", 1, windows).len(), 1);
    }

    #[test]
    fn window_picker_matches_focus_mode_and_always_on_top_independently() {
        let tabs = [SearchTab::fixture(1, "Logs")];
        let choice = |window, focus_mode, always_on_top| WindowChoice {
            window,
            tabs: &tabs,
            presentation: WindowPresentation {
                mode: WindowMode::Fullscreen,
                focus_mode,
                always_on_top,
            },
            ..Default::default()
        };
        let windows = [
            choice(1, false, false),
            choice(2, true, false),
            choice(3, false, true),
            choice(4, true, true),
        ];
        let matches = search_windows(r"fullscreen ^focus\ mode$ ^always\ on\ top$", 1, windows);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].label, "Window 4");
        assert_eq!(
            matches[0].chord,
            "Fullscreen · Focus mode · Always on top · Logs"
        );
        for (query, label) in [
            ("!focus !always", "Window 1"),
            ("focus !always", "Window 2"),
            ("always on top !focus", "Window 3"),
        ] {
            let rows = search_windows(query, 1, windows);
            assert_eq!(rows.len(), 1, "{query}");
            assert_eq!(rows[0].label, label);
        }
    }

    #[test]
    fn find_minimized_windows_by_mode_height_and_auto_hide() {
        let tabs = [SearchTab::fixture(1, "SSH")];
        let windows = [
            WindowChoice {
                window: 1,
                tabs: &tabs,
                ..Default::default()
            },
            WindowChoice {
                window: 2,
                tabs: &tabs,
                presentation: WindowMode::Fullscreen.into(),
                ..Default::default()
            },
            WindowChoice {
                window: 3,
                tabs: &tabs,
                presentation: WindowMode::DropDown {
                    height_percent: 37,
                    auto_hide: true,
                }
                .into(),
                minimized: true,
                ..Default::default()
            },
        ];
        let rows = search_windows("^minimized$ ^drop-down$ ^37%$ ^auto-hide$ ssh", 1, windows);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].chord, "Minimized · Drop-down 37% · Auto-hide · SSH");
        assert_eq!(
            search_windows("fullscreen !minimized", 1, windows)[0].label,
            "Window 2"
        );
        assert_eq!(
            search_windows("!minimized !fullscreen", 1, windows).len(),
            1
        );
        assert!(search_windows("fullscreen 37%", 1, windows).is_empty());
    }

    #[test]
    fn existing_window_menu_routes_by_id_and_binds_the_selected_tab() {
        let label = "Window 27 · Work: pane · Window 12    F7";
        assert_eq!(menu_window(label), Some(27));
        assert_eq!(menu_window("Window 0 · Terminal"), None);
        assert_eq!(menu_window("Window 27"), None);
        assert!(matches!(
            bind_tab_action(tab_menu_message(label.into()), Some(42)),
            Message::MoveTabToExistingWindow(Some(42), 27)
        ));
        assert!(matches!(
            bind_tab_action(
                tab_menu_message(format!("Move all terminal tabs to {label}")),
                None,
            ),
            Message::MoveAllTerminalTabs(27)
        ));
    }

    #[test]
    fn rollback_keeps_a_newer_source_tab_and_recognizes_the_fallback_by_group() {
        let mut source = Tabs::default();
        let first = source.insert("first");
        let moving = source.insert("moving");
        let fallback = source.insert("fallback");
        let sibling = source.split(fallback, "second pane", Axis::Rows).unwrap();
        let group = source.group_id(moving).unwrap();
        source.select(moving);

        let offer = OfferedTabs::take(&mut source, &[group]).unwrap();
        assert_eq!(source.active_id(), Some(sibling));
        source.select(first);
        offer.return_to(&mut source);
        assert_eq!(source.active_id(), Some(first));
        assert_eq!(source.headers()[1].id, moving);

        source.select(moving);
        let offer = OfferedTabs::take(&mut source, &[group]).unwrap();
        source.select(fallback);
        offer.return_to(&mut source);
        assert_eq!(source.active_id(), Some(moving));
        assert_eq!(source.headers()[1].id, moving);

        source.select(first);
        let background = OfferedTabs::take(&mut source, &[group]).unwrap();
        background.return_to(&mut source);
        assert_eq!(source.active_id(), Some(first));
    }

    #[test]
    fn receiving_a_background_tab_preserves_both_windows_selections() {
        let mut source = Tabs::default();
        let left = source.insert("SSH");
        let right = source.split(left, "PowerShell", Axis::Columns).unwrap();
        assert!(source.set_ratio(&[], 0.625));
        assert_eq!(source.set_zoom(right, true), Some(true));
        let group = source.group_id(left).unwrap();
        let layout = source.group_layout(group).unwrap().clone();
        let fallback = source.insert("source tab");
        let mut destination = Tabs::default();
        let selected = destination.insert("destination tab");

        let offer = OfferedTabs::take(&mut source, &[group]).unwrap();
        assert_eq!(offer.receive(&mut destination, false), [left, right]);
        assert_eq!(source.active_id(), Some(fallback));
        assert_eq!(destination.active_id(), Some(selected));
        assert_eq!(destination.group_layout(group), Some(&layout));
        assert_eq!(destination.group_focus(group), Some(right));
        assert!(destination.group_zoomed(group));
        assert!(!destination.visible(left) && !destination.visible(right));
    }

    #[test]
    fn batch_preserves_order_pins_and_split_focus_on_claim_or_rollback() {
        let mut source = Tabs::default();
        let first = source.insert("first");
        let utility = source.insert("utility");
        let last = source.insert("last");
        let focused = source.split(last, "split", Axis::Rows).unwrap();
        source.set_group_pinned(first, true);
        let header_ids = |tabs: &Tabs<&str>| {
            tabs.headers()
                .iter()
                .map(|tab| tab.group_id())
                .collect::<Vec<_>>()
        };
        assert!(OfferedTabs::take(&mut source, &[first, last, u64::MAX]).is_none());
        assert_eq!(header_ids(&source), [first, utility, last]);
        assert_eq!(source.active_id(), Some(focused));

        let offer = OfferedTabs::take(&mut source, &[first, last]).unwrap();
        assert_eq!(header_ids(&source), [utility]);
        offer.return_to(&mut source);
        assert_eq!(header_ids(&source), [first, utility, last]);
        assert!(source.group_is_pinned(first));
        assert_eq!(source.active_id(), Some(focused));

        let mut destination = Tabs::default();
        let old_pin = destination.insert("old pin");
        let old_tab = destination.insert("old tab");
        destination.set_group_pinned(old_pin, true);
        let offer = OfferedTabs::take(&mut source, &[first, last]).unwrap();
        assert_eq!(
            offer.receive(&mut destination, true),
            [first, last, focused]
        );
        assert_eq!(header_ids(&destination), [old_pin, first, old_tab, last]);
        assert_eq!(destination.active_id(), Some(focused));
    }

    #[test]
    fn transfer_deadline_covers_window_binding_offer_and_unclaimed_payload() {
        for phase in [
            TransferPhase::Opening,
            TransferPhase::Ready,
            TransferPhase::Offered,
        ] {
            assert_eq!(phase.on_tick(Duration::from_secs(9)), phase);
            assert_eq!(
                phase.on_tick(Duration::from_secs(10)),
                TransferPhase::Canceled
            );
        }
        assert_eq!(
            TransferPhase::Claimed.on_tick(Duration::from_secs(11)),
            TransferPhase::Claimed
        );
    }

    #[tokio::test]
    async fn ending_source_capture_keeps_selection_and_balances_reported_mouse_input() {
        use w11term::terminal::{TransportInput, create};
        let Page::Terminal(mut tab) = live_tab("pointer test".into(), Source::Demo, false).page
        else {
            unreachable!()
        };
        let point = Point { col: 1, row: 0 };
        let end = Point { col: 4, row: 0 };
        let mut selection = Selection::new(point, false, false);
        selection.update(end);
        tab.selection.replace(Some(selection));
        tab.scroll_direction = 2;
        tab.scroll_tick = true;
        tab.clicked_link = Some(Box::new(pointer_links::Click::Url("example".into())));

        let press = MouseEvent {
            kind: MouseEventKind::Press,
            button: MouseButton::Left,
            modifiers: KeyModifiers::NONE,
            x: 1,
            y: 3,
            x_pixel_offset: 0,
            y_pixel_offset: 1,
        };
        let motion = MouseEvent {
            kind: MouseEventKind::Move,
            x: 4,
            ..press
        };
        let release = MouseEvent {
            kind: MouseEventKind::Release,
            button: MouseButton::None,
            ..motion
        };
        let (wire, mut replies) = tokio::sync::mpsc::unbounded_channel();
        let mut terminal = create(TerminalSize::default(), wire);
        terminal.advance_bytes(b"\x1b[?1002h\x1b[?1006h");
        terminal
            .mouse_event(tab.remote_mouse.event(press).unwrap())
            .unwrap();
        terminal
            .mouse_event(tab.remote_mouse.event(motion).unwrap())
            .unwrap();

        // Intercept the production teardown command and feed it to the actual VT encoder.
        let (input, mut commands) = tokio::sync::mpsc::unbounded_channel();
        let worker = std::mem::replace(&mut tab.session.input, input);
        tab.end_pointer_gesture();
        tab.end_pointer_gesture();
        tab.session.input = worker;
        let Command::Mouse(up) = commands.try_recv().unwrap() else {
            panic!("expected a mouse release")
        };
        terminal.mouse_event(up).unwrap();
        assert!(commands.try_recv().is_err());
        assert_eq!(
            tab.remote_mouse.event(release),
            None,
            "late native release after handoff"
        );
        terminal
            .mouse_event(tab.remote_mouse.event(press).unwrap())
            .unwrap();
        terminal
            .mouse_event(tab.remote_mouse.event(release).unwrap())
            .unwrap();
        // Dropping the terminal closes the input queue after the last mouse report.
        drop(terminal);
        let bytes = tokio::time::timeout(Duration::from_secs(2), async {
            let mut bytes = Vec::new();
            while let Some(message) = replies.recv().await {
                let TransportInput::Data(part) = message else {
                    panic!("expected mouse input, got {message:?}");
                };
                bytes.extend(part);
            }
            bytes
        })
        .await
        .expect("mouse input queue did not drain");
        assert_eq!(
            bytes,
            b"\x1b[<0;2;4M\x1b[<32;5;4M\x1b[<0;5;4m\x1b[<0;2;4M\x1b[<0;5;4m"
        );
        let selected = tab.selection.borrow();
        let selected = selected.as_ref().unwrap();
        assert!(!selected.dragging && selected.active);
        assert_eq!((selected.anchor, selected.end), (point, end));
        assert_eq!(tab.scroll_direction, 0);
        assert!(!tab.scroll_tick && tab.clicked_link.is_none());
    }
}
