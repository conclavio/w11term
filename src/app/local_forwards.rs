use super::*;
use anyhow::{Context, ensure};
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU16;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::watch;
use w11term::options::LocalForwardPreset;
use w11term::ssh::{ConnectionShare, LocalForward, LocalForwardStatus};

mod automatic;
mod control;
pub(super) mod overview;
mod save;
mod web;
pub(super) use web::LoopbackUrl;

pub(super) const LABEL: &str = "Forward a local port…";
const TITLE: &str = "Local port forwards";
const PRESET_BUTTON: &str = "Use saved forward…";

pub(super) fn preset_label(preset: &LocalForwardPreset) -> String {
    format!(
        "Windows {} → remote {}",
        preset.local_port, preset.remote_port
    )
}

fn preset_description(preset: &LocalForwardPreset) -> String {
    let ports = preset_label(preset);
    match preset.display_name() {
        Some(name) => format!("{name} · {ports}"),
        None => ports,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Origin {
    pane: u64,
    generation: u64,
}

impl Origin {
    fn from_tab(tab: &LiveTab) -> Option<Self> {
        let session = &tab.session;
        Some(Self {
            pane: session.pane_id,
            generation: session.ssh_connection_generation()?,
        })
    }
}

struct Route {
    id: u64,
    generation: u64,
    handle: LocalForward,
    stopping: bool,
    shared: bool,
}

impl Route {
    fn preset_name<'a>(&self, source: &'a Source) -> Option<&'a str> {
        let Source::Ssh(options) = source else {
            return None;
        };
        let ports = (self.handle.local_port(), self.handle.remote_port());
        options
            .local_forwards
            .iter()
            .filter(|preset| preset.ports() == ports)
            .find_map(LocalForwardPreset::display_name)
    }

    fn state_label(&self, status: &LocalForwardStatus) -> String {
        if self.stopping {
            "Stopping…".into()
        } else if status.running {
            let count = status.active_clients;
            format!(
                "Listening · {count} active connection{}",
                if count == 1 { "" } else { "s" }
            )
        } else {
            "Stopped".into()
        }
    }

    fn copy_address(&self) -> Option<String> {
        if self.stopping || !self.handle.status().running {
            return None;
        }
        let address = windows_address(self.handle.local_port());
        Some(match w11term::clipboard::write(&address) {
            Ok(()) => format!("Copied Windows address {address}."),
            Err(error) => format!("Could not copy address · {error:#}"),
        })
    }

    fn stop(&mut self) {
        self.stopping = true;
        if self.shared {
            automatic::stop(
                self.handle.local_port(),
                self.id,
                ConnectionShare::last_authenticated_transport_id(),
            );
        }
        self.handle.stop();
    }
}

// Owned by the terminal pane. A manager can be opened and closed independently.
pub(super) struct Routes {
    entries: Vec<Route>,
    connection: watch::Receiver<()>,
    automatic_generation: Option<u64>,
    automatic_attempts: BTreeSet<(u16, u16)>,
    automatic_errors: BTreeMap<(u16, u16), String>,
    readiness: Option<watch::Sender<()>>,
}

impl Routes {
    pub(super) fn new(session: &Session) -> Self {
        Self {
            entries: Vec::new(),
            connection: session.ssh_connection_changes(),
            automatic_generation: None,
            automatic_attempts: BTreeSet::new(),
            automatic_errors: BTreeMap::new(),
            readiness: None,
        }
    }

    pub(super) fn connection_changed(&mut self) -> bool {
        if matches!(self.connection.has_changed(), Ok(true)) {
            self.connection.borrow_and_update();
            return true;
        }
        false
    }

    fn watch_readiness(&mut self) -> watch::Receiver<()> {
        self.readiness
            .get_or_insert_with(|| watch::channel(()).0)
            .subscribe()
    }

    fn notify_readiness(&self) {
        if let Some(changes) = &self.readiness {
            changes.send_replace(());
        }
    }

    fn start(
        &mut self,
        session: &Session,
        generation: u64,
        local: u16,
        remote: u16,
    ) -> anyhow::Result<&Route> {
        self.bind(session, generation, local, remote, None)
    }

    fn bind(
        &mut self,
        session: &Session,
        generation: u64,
        local: u16,
        remote: u16,
        claim: Option<(automatic::Key, Option<String>)>,
    ) -> anyhow::Result<&Route> {
        static NEXT_ROUTE: AtomicU64 = AtomicU64::new(1);
        let handle = session.start_local_forward(generation, local, remote)?;
        self.entries.retain(|route| {
            (route.generation == generation && !route.stopping) || route.handle.status().running
        });
        let id = NEXT_ROUTE.fetch_add(1, Ordering::Relaxed);
        let shared = claim.is_some_and(|(key, name)| {
            automatic::claim(
                key,
                automatic::Owner {
                    origin: Origin {
                        pane: session.pane_id,
                        generation,
                    },
                    id,
                    name,
                },
                handle.subscribe(),
            )
        });
        self.entries.push(Route {
            id,
            generation,
            handle,
            stopping: false,
            shared,
        });
        self.automatic_errors.remove(&(local, remote));
        self.notify_readiness();
        Ok(self.entries.last().expect("listener was just inserted"))
    }

    fn shared_forward(
        &self,
        session: &Session,
        generation: u64,
        source: &Source,
        local: u16,
        remote: Option<u16>,
    ) -> Option<automatic::Ready> {
        let Source::Ssh(options) = source else {
            return None;
        };
        let (identity, _) = session.ssh_connection_at(generation)?.forwarding_identity();
        options
            .local_forwards
            .iter()
            .filter(|preset| {
                preset.start_on_connect
                    && preset.local_port.get() == local
                    && remote.is_none_or(|port| preset.remote_port.get() == port)
            })
            .find_map(|preset| {
                automatic::lookup(&automatic::Key::new(
                    local,
                    preset.remote_port.get(),
                    identity.clone(),
                ))
                .filter(|ready| {
                    ready.owner.origin.pane != session.pane_id
                        || ready.owner.origin.generation == generation
                })
            })
    }

    fn start_saved(
        &mut self,
        session: &Session,
        origin: Origin,
        preset: &LocalForwardPreset,
    ) -> anyhow::Result<&Route> {
        let (local, remote) = preset.ports();
        if !preset.start_on_connect {
            return self.start(session, origin.generation, local, remote);
        }
        let (identity, transport) = session
            .ssh_connection_at(origin.generation)
            .context("The original SSH connection is no longer available")?
            .forwarding_identity();
        let key = automatic::Key::new(local, remote, identity);
        ensure!(
            !matches!(
                automatic::decide(&key, transport),
                automatic::Decision::Releasing
            ),
            "The previous local listener is still closing"
        );
        self.bind(
            session,
            origin.generation,
            local,
            remote,
            Some((key, preset.display_name().map(str::to_owned))),
        )
    }

    // Return true while a revoked listener is still releasing its port or permit.
    fn start_automatic(&mut self, session: &Session, presets: &[LocalForwardPreset]) -> bool {
        let Some(generation) = session.ssh_connection_generation() else {
            return false;
        };
        let Some(connection) = session.ssh_connection_at(generation) else {
            return true;
        };
        let (identity, transport) = connection.forwarding_identity();
        if self.automatic_generation != Some(generation) {
            self.entries
                .retain(|route| route.generation == generation || route.handle.status().running);
            if self
                .entries
                .iter()
                .any(|route| route.generation != generation)
            {
                return true;
            }
            self.automatic_generation = Some(generation);
            self.automatic_attempts.clear();
            self.automatic_errors.clear();
        }
        for preset in presets.iter().filter(|preset| preset.start_on_connect) {
            let (local, remote) = preset.ports();
            let pair = (local, remote);
            let key = automatic::Key::new(local, remote, identity.clone());
            if self.automatic_attempts.contains(&pair) {
                if self.automatic_errors.contains_key(&pair) && automatic::lookup(&key).is_some() {
                    self.automatic_attempts.remove(&pair);
                    self.automatic_errors.remove(&pair);
                }
                continue;
            }
            if self.entries.iter().any(|route| {
                (route.handle.local_port(), route.handle.remote_port()) == (local, remote)
            }) {
                self.automatic_attempts.insert(pair);
                continue;
            }
            match automatic::decide(&key, transport) {
                // A sibling can take over this pair later in the same generation.
                automatic::Decision::Shared | automatic::Decision::Releasing => continue,
                automatic::Decision::Suppressed => {
                    self.automatic_attempts.insert(pair);
                    continue;
                }
                automatic::Decision::TryBind => {}
            }
            self.automatic_attempts.insert(pair);
            if let Err(error) = self.bind(
                session,
                generation,
                local,
                remote,
                Some((key, preset.display_name().map(str::to_owned))),
            ) {
                self.automatic_errors.insert(
                    pair,
                    format!(
                        "Could not start {} on connect · {error:#}",
                        preset_description(preset)
                    ),
                );
            }
        }
        false
    }

    fn automatic_errors(&self, generation: u64) -> impl Iterator<Item = (&(u16, u16), &String)> {
        self.automatic_errors
            .iter()
            .filter(move |_| self.automatic_generation == Some(generation))
    }

    fn failed_preset<'a>(
        &self,
        generation: u64,
        source: &'a Source,
        ports: (u16, u16),
    ) -> Option<&'a LocalForwardPreset> {
        if self.automatic_generation != Some(generation)
            || !self.automatic_errors.contains_key(&ports)
        {
            return None;
        }
        automatic_preset(source, ports)
    }

    fn retry_failed(
        &mut self,
        session: &Session,
        origin: Origin,
        source: &Source,
        pair: (u16, u16),
    ) {
        // The launch profile can differ from the underlying shared SSH session.
        // Never turn an expired error row into an arbitrary manual listener.
        let Some(preset) = self.failed_preset(origin.generation, source, pair) else {
            return;
        };
        if self
            .shared_forward(session, origin.generation, source, pair.0, Some(pair.1))
            .is_some()
        {
            self.automatic_attempts.remove(&pair);
            self.automatic_errors.remove(&pair);
            self.notify_readiness();
        } else if let Err(error) = self.start_saved(session, origin, preset) {
            self.automatic_errors.insert(
                pair,
                format!(
                    "Retry failed for {} · {error:#}",
                    preset_description(preset)
                ),
            );
            self.notify_readiness();
        }
    }
}

#[derive(Default)]
struct Draft {
    remote: String,
    local: String,
}

pub(super) fn parse_port(value: &str) -> Option<NonZeroU16> {
    let value = value.trim();
    if !value.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

impl Draft {
    fn ports(&self) -> Result<(u16, u16), &'static str> {
        let remote =
            parse_port(&self.remote).ok_or("Enter a remote TCP port between 1 and 65535.")?;
        let local = if self.local.trim().is_empty() {
            0
        } else {
            parse_port(&self.local)
                .ok_or("Enter a Windows TCP port between 1 and 65535, or leave it blank.")?
                .get()
        };
        Ok((local, remote.get()))
    }
}

pub(super) struct Panel {
    origin: Origin,
    endpoint: String,
    presets: Vec<LocalForwardPreset>,
    preset_button: RefCell<Option<View>>,
    draft: Draft,
    previous: Option<Draft>,
    url: Option<Arc<LoopbackUrl>>,
    feedback: String,
}

impl Panel {
    fn new(origin: Origin, connection: &SshOptions, launch: &Source) -> Self {
        // A different profile may have opened the shared SSH connection.
        let presets = match launch {
            Source::Ssh(options) => options.local_forwards.clone(),
            _ => Vec::new(),
        };
        Self {
            origin,
            endpoint: format!(
                "{}@{}:{}",
                connection.user, connection.host, connection.port
            ),
            presets,
            preset_button: RefCell::default(),
            draft: Draft::default(),
            previous: None,
            url: None,
            feedback: String::new(),
        }
    }

    fn prepare_listener(&mut self, port: NonZeroU16) {
        let next = Draft {
            local: String::new(),
            remote: port.to_string(),
        };
        if self.draft.local != next.local || self.draft.remote != next.remote {
            let old = std::mem::replace(&mut self.draft, next);
            if !old.remote.is_empty() || !old.local.is_empty() {
                self.previous = Some(old);
            }
        }
        self.feedback.clear();
    }

    fn choose_preset(&mut self, ports: (u16, u16)) {
        if self.presets.iter().any(|preset| preset.ports() == ports) {
            self.url = None;
            self.draft.local = ports.0.to_string();
            self.draft.remote = ports.1.to_string();
            self.feedback.clear();
        }
    }

    fn preset_picker(&self, id: TabId, ctx: &ViewContext<TerminalApp>) -> Option<View> {
        if self.presets.is_empty() {
            return None;
        }
        // Keep the native flyout open across listener status updates in this manager.
        let mut button = self.preset_button.borrow_mut();
        Some(
            button
                .get_or_insert_with(|| {
                    let origin = self.origin;
                    let choices: Vec<_> = self
                        .presets
                        .iter()
                        .map(|preset| (preset_description(preset), preset.ports()))
                        .collect();
                    let items = choices
                        .iter()
                        .enumerate()
                        .map(|(index, (label, _))| {
                            MenuItem::item(format!("preset-{index}"), label.clone())
                        })
                        .collect::<Vec<_>>();
                    Button::new()
                        .automation_name(PRESET_BUTTON)
                        .content(PRESET_BUTTON)
                        .menu(Menu::new(
                            items,
                            ctx.callback(move |label: String| {
                                choices
                                    .iter()
                                    .find(|(name, _)| *name == label)
                                    .map_or(Message::ControlIdle, |(_, p)| {
                                        edit(id, origin, Edit::Preset(*p))
                                    })
                            }),
                        ))
                })
                .clone(),
        )
    }
}

pub enum Seed {
    Listener(NonZeroU16),
    Web(Arc<LoopbackUrl>),
}

pub enum Action {
    SavePreset(TabId, Origin, u64, String),
    Open(Origin, Option<Seed>),
    Panel(TabId, Origin, Edit),
    Retry(TabId, Origin, (u16, u16)),
    OpenOverview,
    Overview(TabId, overview::Edit),
    ReconcileAutomatic,
}

pub enum Edit {
    Restore,
    Remote(String),
    Local(String),
    Preset((u16, u16)),
    Start { local: u16, remote: u16 },
    Stop(u64),
    Copy(u64),
    CopyUrl(u64, Arc<LoopbackUrl>),
    Refresh,
    Back,
}

pub(super) fn open(origin: Option<Origin>) -> Message {
    origin.map_or(Message::ControlIdle, |origin| {
        Message::LocalForward(Action::Open(origin, None))
    })
}

fn edit(id: TabId, origin: Origin, edit: Edit) -> Message {
    Message::LocalForward(Action::Panel(id, origin, edit))
}

fn windows_address(port: u16) -> String {
    format!("127.0.0.1:{port}")
}

fn automatic_preset(source: &Source, ports: (u16, u16)) -> Option<&LocalForwardPreset> {
    match source {
        Source::Ssh(options) => options
            .local_forwards
            .iter()
            .find(|preset| preset.start_on_connect && preset.ports() == ports),
        _ => None,
    }
}

fn failed_row(
    id: TabId,
    origin: Origin,
    ports: (u16, u16),
    description: &str,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let (local, remote) = ports;
    Grid::new()
        .columns([GridLength::STAR, GridLength::Auto])
        .column_spacing(8.0)
        .children((
            TextBlock::new()
                .text(description)
                .text_wrapping(TextWrapping::Wrap)
                .vertical_alignment(VerticalAlignment::Center),
            Button::new()
                .grid_column(1)
                .automation_name(format!(
                    "Retry Windows {local} to remote {remote} in pane {}",
                    origin.pane
                ))
                .on_click(
                    ctx.callback(move |_| Message::LocalForward(Action::Retry(id, origin, ports))),
                )
                .content("Retry"),
        ))
}

fn start_from_panel(tab: &mut LiveTab, origin: Origin, local: u16, remote: u16) -> String {
    let result = if let Some(preset) = automatic_preset(&tab.source, (local, remote)) {
        if let Some(ready) = tab.forwards.shared_forward(
            &tab.session,
            origin.generation,
            &tab.source,
            local,
            Some(remote),
        ) {
            return format!(
                "{} is already forwarded by pane {}.",
                windows_address(local),
                ready.owner.origin.pane,
            );
        }
        tab.forwards.start_saved(&tab.session, origin, preset)
    } else {
        tab.forwards
            .start(&tab.session, origin.generation, local, remote)
    };
    match result {
        Ok(_) => String::new(),
        Err(error) => format!("Could not start forwarding · {error:#}"),
    }
}

fn draft_route(local: u16, remote: u16) -> String {
    let endpoint = if local == 0 {
        "127.0.0.1 (automatic port)".into()
    } else {
        windows_address(local)
    };
    format!("Windows {endpoint} → remote 127.0.0.1:{remote}")
}

// A receiver can close immediately after publishing its final status. Report that
// change once, so the view also sees the final state of a stopped listener.
fn changed<T>(watches: &mut Vec<watch::Receiver<T>>) -> bool {
    let mut changed = false;
    watches.retain_mut(|watch| match watch.has_changed() {
        Ok(false) => true,
        Ok(true) => {
            watch.borrow_and_update();
            changed = true;
            true
        }
        Err(_) => {
            changed = true;
            false
        }
    });
    changed
}

pub(super) struct AutomaticWatch {
    panes: Vec<(TabId, u64)>,
    pending: Rc<Cell<bool>>,
    _timer: crate::ui_timer::RetryTimer,
}

fn watch_updates(
    ctx: &ComponentContext<TerminalApp>,
    mut connections: Vec<watch::Receiver<()>>,
    mut listeners: Vec<watch::Receiver<LocalForwardStatus>>,
    refresh: impl Fn() -> Message + 'static,
) -> Option<crate::ui_timer::RetryTimer> {
    if connections.is_empty() && listeners.is_empty() {
        return None;
    }
    let sender = ctx.sender();
    const INTERVAL: u32 = 250;
    crate::ui_timer::RetryTimer::with_next_delay(INTERVAL, move || {
        let connection_changed = changed(&mut connections);
        if changed(&mut listeners) || connection_changed {
            sender.send(refresh());
        }
        INTERVAL
    })
    .ok()
}

impl TerminalApp {
    pub(super) fn watch_automatic_forwards(&mut self, ctx: &ComponentContext<Self>) {
        let panes: Vec<_> = self
            .tabs
            .entries()
            .iter()
            .filter_map(|entry| {
                let Page::Terminal(tab) = &entry.value.page else {
                    return None;
                };
                let Source::Ssh(options) = &tab.source else {
                    return None;
                };
                options
                    .local_forwards
                    .iter()
                    .any(|preset| preset.start_on_connect)
                    .then_some((entry.id, tab.session.pane_id))
            })
            .collect();
        if panes.is_empty() {
            self.automatic_forward_watch = None;
            return;
        }
        if self
            .automatic_forward_watch
            .as_ref()
            .is_some_and(|watch| watch.panes == panes)
        {
            return;
        }
        let mut connections = panes
            .iter()
            .filter_map(|(id, _)| match &self.tabs.get(*id)?.page {
                Page::Terminal(tab) => Some(tab.session.ssh_connection_changes()),
                _ => None,
            })
            .collect();
        let mut shared = automatic::subscribe();
        let pending = Rc::new(Cell::new(true));
        let retry = pending.clone();
        let sender = ctx.sender();
        const INTERVAL: u32 = 250;
        self.automatic_forward_watch =
            crate::ui_timer::RetryTimer::with_next_delay(INTERVAL, move || {
                let due = retry.replace(false);
                automatic::reap();
                let shared_changed = matches!(shared.has_changed(), Ok(true));
                if shared_changed {
                    shared.borrow_and_update();
                }
                if changed(&mut connections) || shared_changed || due {
                    sender.send(Message::LocalForward(Action::ReconcileAutomatic));
                }
                INTERVAL
            })
            .ok()
            .map(|timer| AutomaticWatch {
                panes,
                pending,
                _timer: timer,
            });
    }

    fn reconcile_automatic_forwards(&mut self, ctx: &ComponentContext<Self>) {
        let Some(watch) = &self.automatic_forward_watch else {
            return;
        };
        let mut retry = false;
        for &(id, pane) in &watch.panes {
            if let Some(Page::Terminal(tab)) = self.tabs.get_mut(id).map(|entry| &mut entry.page)
                && tab.session.pane_id == pane
                && let Source::Ssh(options) = &tab.source
            {
                retry |= tab
                    .forwards
                    .start_automatic(&tab.session, &options.local_forwards);
                tab.forwards.notify_readiness();
            }
        }
        watch.pending.set(retry);
        self.watch_forward_panel(ctx);
    }

    pub(super) fn forward_origin(&self) -> Option<Origin> {
        let Page::Terminal(tab) = &self.tabs.active()?.page else {
            return None;
        };
        Origin::from_tab(tab)
    }

    fn forward_source(&self, origin: Origin) -> Option<TabId> {
        let id = self.tab_for_pane(origin.pane)?;
        let Page::Terminal(tab) = &self.tabs.get(id)?.page else {
            return None;
        };
        (Origin::from_tab(tab) == Some(origin)).then_some(id)
    }

    pub(super) fn live_forward_return(&self, id: TabId, pane: u64, generation: u64) -> bool {
        let origin = Origin { pane, generation };
        matches!(self.tabs.get(id).map(|tab| &tab.page),
            Some(Page::LocalForwards(panel)) if panel.origin == origin)
            && self.forward_source(origin).is_some()
    }

    pub(super) fn prepare_health_forward(
        &mut self,
        pane: u64,
        generation: u64,
        port: NonZeroU16,
        ctx: &ComponentContext<Self>,
    ) {
        self.forward_action(
            Action::Open(Origin { pane, generation }, Some(Seed::Listener(port))),
            ctx,
        );
    }

    pub(super) fn watch_forward_panel(&mut self, ctx: &ComponentContext<Self>) {
        self.forward_watch.take();
        let Some(id) = self.tabs.active_id() else {
            return;
        };
        if matches!(
            self.tabs.get(id).map(|tab| &tab.page),
            Some(Page::ForwardOverview(_))
        ) {
            self.watch_forward_overview(id, ctx);
            return;
        }
        let Some(AppTab {
            page: Page::LocalForwards(panel),
            ..
        }) = self.tabs.get(id)
        else {
            return;
        };
        let origin = panel.origin;
        let Some(source) = self.forward_source(origin) else {
            return;
        };
        let Page::Terminal(tab) = &self.tabs.get(source).unwrap().page else {
            return;
        };
        let connections = vec![tab.session.ssh_connection_changes()];
        let mut listeners = Vec::new();
        for route in &tab.forwards.entries {
            let watch = route.handle.subscribe();
            let running = watch.borrow().running;
            if running {
                listeners.push(watch);
            }
        }
        // A profile edit can add a manual preset while this tab is in the
        // background. Refresh only the picker, never the running SSH login.
        if let Some((_, profile)) = self.forward_profile(tab, origin)
            && panel.presets != profile.local_forwards
        {
            let presets = profile.local_forwards.clone();
            if let Some(Page::LocalForwards(panel)) = self.tabs.get_mut(id).map(|t| &mut t.page) {
                panel.presets = presets;
                panel.preset_button.get_mut().take();
            }
        }
        self.finish_stopped_forwards(id, source);
        self.forward_watch = watch_updates(ctx, connections, listeners, move || {
            edit(id, origin, Edit::Refresh)
        });
    }

    fn finish_stopped_forwards(&mut self, panel_id: TabId, source: TabId) {
        let Page::Terminal(tab) = &mut self.tabs.get_mut(source).unwrap().page else {
            return;
        };
        let mut stopped = None;
        tab.forwards.entries.retain(|route| {
            if route.stopping && !route.handle.status().running {
                stopped = Some(route.handle.local_port());
                return false;
            }
            true
        });
        if let Some(port) = stopped
            && let Page::LocalForwards(panel) = &mut self.tabs.get_mut(panel_id).unwrap().page
        {
            panel.feedback = format!("Stopped forwarding port {port}.");
        }
    }

    pub(super) fn forward_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        let (id, origin, action) = match action {
            Action::SavePreset(id, origin, route, profile) => {
                self.save_forward_preset(id, origin, route, &profile, ctx);
                return;
            }
            Action::Open(origin, seed) => {
                if self.forward_origin() != Some(origin) {
                    return;
                }
                let existing = self.tabs.entries().iter().find_map(|entry| {
                    matches!(&entry.value.page, Page::LocalForwards(p) if p.origin.pane == origin.pane)
                        .then_some(entry.id)
                });
                let active = self.tabs.active_id().unwrap();
                let Page::Terminal(tab) = &mut self.tabs.get_mut(active).unwrap().page else {
                    return;
                };
                let Some(link) = tab.session.ssh_connection_at(origin.generation) else {
                    return;
                };
                tab.forwards
                    .entries
                    .retain(|r| r.generation == origin.generation || r.handle.status().running);
                let fresh = AppTab {
                    label: TITLE.into(),
                    page: Page::LocalForwards(Panel::new(origin, link.options(), &tab.source)),
                };
                let manager = if let Some(existing) = existing {
                    let page = self.tabs.get_mut(existing).unwrap();
                    if !matches!(&page.page, Page::LocalForwards(p) if p.origin == origin) {
                        *page = fresh;
                    }
                    self.tabs.select(existing);
                    existing
                } else {
                    self.tabs.insert(fresh)
                };
                if let Page::LocalForwards(panel) = &mut self.tabs.get_mut(manager).unwrap().page {
                    panel.url = None;
                    match seed {
                        Some(Seed::Listener(port)) => {
                            panel.prepare_listener(port);
                            self.preserve_health_for_capture(health::Capture::Forward(manager));
                        }
                        Some(Seed::Web(url)) => {
                            panel.prepare_listener(url.remote());
                            panel.url = Some(url);
                        }
                        None => {}
                    }
                }
                self.sync_selection(ctx);
                self.activate(ctx);
                return;
            }
            Action::Panel(id, origin, action) => (id, origin, action),
            Action::Retry(id, origin, pair) => {
                if self.tabs.active_id() != Some(id) {
                    return;
                }
                match self.tabs.get(id).map(|t| &t.page) {
                    Some(Page::ForwardOverview(_)) => {}
                    Some(Page::LocalForwards(panel)) if panel.origin == origin => {}
                    _ => return,
                }
                if let Some(source) = self.forward_source(origin)
                    && let Some(Page::Terminal(tab)) =
                        self.tabs.get_mut(source).map(|t| &mut t.page)
                {
                    tab.forwards
                        .retry_failed(&tab.session, origin, &tab.source, pair);
                    self.watch_forward_panel(ctx);
                }
                return;
            }
            Action::OpenOverview => return self.open_forward_overview(ctx),
            Action::Overview(id, action) => return self.edit_forward_overview(id, action, ctx),
            Action::ReconcileAutomatic => return self.reconcile_automatic_forwards(ctx),
        };
        if self.tabs.active_id() != Some(id) {
            return;
        }
        let Some(AppTab {
            page: Page::LocalForwards(panel),
            ..
        }) = self.tabs.get(id)
        else {
            return;
        };
        if panel.origin != origin {
            return;
        }
        if matches!(action, Edit::Back) {
            if let Page::LocalForwards(panel) = &mut self.tabs.get_mut(id).unwrap().page {
                panel.url = None;
            }
            if self.health_forward_active(id) {
                self.health_action(health::Action::ReturnFromCapture, ctx);
                return;
            }
            if let Some(source) = self.tab_for_pane(origin.pane) {
                self.tabs.select(source);
                self.sync_selection(ctx);
                self.activate(ctx);
            }
            return;
        }
        if matches!(action, Edit::Refresh) {
            if let Some(source) = self.forward_source(origin) {
                self.finish_stopped_forwards(id, source);
            } else {
                self.forward_watch.take();
            }
            return;
        }
        let Some(source) = self.forward_source(origin) else {
            return;
        };
        if let Edit::CopyUrl(key, ref link) = action {
            let Page::Terminal(tab) = &self.tabs.get(source).unwrap().page else {
                return;
            };
            if let Some(feedback) = tab
                .forwards
                .entries
                .iter()
                .find(|r| r.id == key)
                .and_then(|route| panel.copy_forwarded_url(route, link))
                && let Page::LocalForwards(current) = &mut self.tabs.get_mut(id).unwrap().page
            {
                current.feedback = feedback;
            }
            return;
        }
        let Page::LocalForwards(panel) = &mut self.tabs.get_mut(id).unwrap().page else {
            return;
        };
        match action {
            Edit::Restore => {
                if let Some(previous) = panel.previous.take() {
                    panel.draft = previous;
                    panel.url = None;
                    panel.feedback.clear();
                }
                return;
            }
            Edit::Preset(preset) => {
                panel.choose_preset(preset);
                return;
            }
            Edit::Remote(text) => {
                if text != panel.draft.remote {
                    panel.url = None;
                }
                panel.draft.remote = text;
                panel.feedback.clear();
                return;
            }
            Edit::Local(text) => {
                panel.draft.local = text;
                panel.feedback.clear();
                return;
            }
            Edit::Start { local, remote } if panel.draft.ports() != Ok((local, remote)) => {
                panel.feedback = "The ports changed. Check the route and start again.".into();
                return;
            }
            _ => {}
        }
        let Page::Terminal(tab) = &mut self.tabs.get_mut(source).unwrap().page else {
            return;
        };
        let feedback =
            match action {
                Edit::Start { local, remote } => start_from_panel(tab, origin, local, remote),
                Edit::Copy(route) | Edit::Stop(route) => {
                    let Some(route) = tab.forwards.entries.iter_mut().find(|r| {
                        r.id == route && r.generation == origin.generation && !r.stopping
                    }) else {
                        return;
                    };
                    if matches!(action, Edit::Copy(_)) {
                        let Some(feedback) = route.copy_address() else {
                            return;
                        };
                        feedback
                    } else {
                        route.stop();
                        format!("Stopping forwarding port {}…", route.handle.local_port())
                    }
                }
                _ => return,
            };
        let Page::LocalForwards(panel) = &mut self.tabs.get_mut(id).unwrap().page else {
            return;
        };
        panel.feedback = feedback;
        self.watch_forward_panel(ctx);
    }

    pub(super) fn forward_view(&self, id: TabId, panel: &Panel, ctx: &ViewContext<Self>) -> View {
        let origin = panel.origin;
        let source =
            self.forward_source(origin)
                .and_then(|source| match &self.tabs.get(source)?.page {
                    Page::Terminal(tab) => Some(tab),
                    _ => None,
                });
        let action = move |e| edit(id, origin, e);
        let mut items = vec![
            KeyedView::new("title", TextBlock::new().font_size(26.0).text(TITLE)),
            KeyedView::new("endpoint", TextBlock::new().text(&panel.endpoint)),
            KeyedView::new(
                "back",
                Button::new()
                    .is_enabled(self.tab_for_pane(origin.pane).is_some())
                    .on_click(ctx.callback(move |_| action(Edit::Back)))
                    .content(if self.health_forward_active(id) {
                        "Back to SSH Health"
                    } else {
                        "Back to terminal"
                    }),
            ),
        ];
        if let Some(tab) = source {
            let draft = &panel.draft;
            let validation = draft.ports();
            if let Some(url) = &panel.url {
                let forwarded = tab.forwards.entries.iter().any(|r| {
                    r.generation == origin.generation
                        && r.handle.remote_port() == url.remote().get()
                        && !r.stopping
                        && r.handle.status().running
                });
                items.push(KeyedView::new(
                    "web-link",
                    TextBlock::new()
                        .text(url.description(forwarded))
                        .text_wrapping(TextWrapping::Wrap),
                ));
            }
            if let Some(picker) = panel.preset_picker(id, ctx) {
                items.push(KeyedView::new("presets", picker));
            }
            if panel.previous.is_some() {
                items.push(KeyedView::new(
                    "restore-ports",
                    Button::new()
                        .style(ButtonStyle::Subtle)
                        .on_click(ctx.callback(move |_| action(Edit::Restore)))
                        .content("Restore previous ports"),
                ));
            }
            items.extend([
                KeyedView::new(
                    "remote-label",
                    TextBlock::new().text("Remote localhost port"),
                ),
                KeyedView::new(
                    "remote",
                    TextBox::new()
                        .automation_name("Remote localhost port")
                        .text(&draft.remote)
                        .on_text_changed(ctx.callback(move |s| action(Edit::Remote(s)))),
                ),
                KeyedView::new(
                    "local-label",
                    TextBlock::new().text("Windows local port (blank assigns an available port)"),
                ),
                KeyedView::new(
                    "local",
                    TextBox::new()
                        .automation_name("Windows local port")
                        .text(&draft.local)
                        .on_text_changed(ctx.callback(move |s| action(Edit::Local(s)))),
                ),
            ]);
            match validation {
                Ok((local, remote)) => items.push(KeyedView::new(
                    "preview",
                    TextBlock::new()
                        .text(draft_route(local, remote))
                        .text_wrapping(TextWrapping::Wrap),
                )),
                Err(error) if !draft.remote.is_empty() => {
                    items.push(KeyedView::new("validation", TextBlock::new().text(error)));
                }
                Err(_) => {}
            }
            items.push(KeyedView::new(
                "start",
                Button::new()
                    .style(ButtonStyle::Accent)
                    .is_enabled(validation.is_ok())
                    .on_click(ctx.callback(move |_| {
                        validation.map_or(Message::ControlIdle, |(local, remote)| {
                            action(Edit::Start { local, remote })
                        })
                    }))
                    .content("Start forwarding"),
            ));
            if !tab.forwards.entries.is_empty() {
                items.push(KeyedView::new(
                    "route-heading",
                    TextBlock::new().text("Windows address → remote localhost"),
                ));
            }
            for route in tab
                .forwards
                .entries
                .iter()
                .filter(|r| r.generation == origin.generation)
            {
                let key = route.id;
                let local = route.handle.local_port();
                let remote = route.handle.remote_port();
                let status = route.handle.status();
                let state = route.state_label(&status);
                let mut details = Vec::new();
                if let Some(name) = self.forward_display_name(tab, origin, route) {
                    details.push(KeyedView::new(
                        "name",
                        TextBlock::new()
                            .text(name)
                            .text_wrapping(TextWrapping::Wrap),
                    ));
                }
                details.extend([
                    KeyedView::new(
                        "address",
                        TextBlock::new()
                            .text(format!("{} → 127.0.0.1:{remote}", windows_address(local))),
                    ),
                    KeyedView::new("status", TextBlock::new().text(state)),
                ]);
                if let Some(reason) = status.last_error {
                    details.push(KeyedView::new(
                        "error",
                        TextBlock::new()
                            .text(reason)
                            .text_wrapping(TextWrapping::Wrap),
                    ));
                }
                details.push(KeyedView::new(
                    "actions",
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            Button::new()
                                .automation_name(format!("Copy Windows address for port {local}"))
                                .is_enabled(status.running && !route.stopping)
                                .on_click(ctx.callback(move |_| action(Edit::Copy(key))))
                                .content("Copy address"),
                            panel.url_button(id, route, ctx),
                            self.save_forward_button(id, origin, tab, route, ctx),
                            Button::new()
                                .automation_name(format!("Stop forwarding port {local}"))
                                .is_enabled(!route.stopping)
                                .on_click(ctx.callback(move |_| action(Edit::Stop(key))))
                                .content(if status.running { "Stop" } else { "Remove" }),
                        )),
                ));
                items.push(KeyedView::new(
                    format!("route/{key}"),
                    StackPanel::new().spacing(4.0).keyed_children(details),
                ));
            }
            if let Source::Ssh(options) = &tab.source {
                let ports: BTreeSet<_> = options
                    .local_forwards
                    .iter()
                    .filter(|preset| preset.start_on_connect)
                    .map(LocalForwardPreset::ports)
                    .collect();
                for (local, remote) in ports {
                    if let Some(ready) = tab.forwards.shared_forward(
                        &tab.session,
                        origin.generation,
                        &tab.source,
                        local,
                        Some(remote),
                    ) && ready.owner.origin.pane != origin.pane
                    {
                        items.push(KeyedView::new(
                            format!("shared/{local}/{remote}"),
                            TextBlock::new()
                                .text(format!(
                                    "{} → 127.0.0.1:{remote} · Shared from pane {}",
                                    windows_address(local),
                                    ready.owner.origin.pane,
                                ))
                                .text_wrapping(TextWrapping::Wrap),
                        ));
                    }
                }
            }
            for (&(local, remote), error) in tab.forwards.automatic_errors(origin.generation) {
                items.push(KeyedView::new(
                    format!("automatic/{local}/{remote}"),
                    failed_row(id, origin, (local, remote), error, ctx),
                ));
            }
            if !panel.feedback.is_empty() {
                items.push(KeyedView::new(
                    "feedback",
                    TextBlock::new()
                        .text(&panel.feedback)
                        .text_wrapping(TextWrapping::Wrap),
                ));
            }
        } else {
            items.push(KeyedView::new("expired", TextBlock::new()
                .text("This SSH connection is no longer available in this window. Open Forward a local port… from a connected SSH pane.")
                .text_wrapping(TextWrapping::Wrap)));
        }
        ScrollViewer::new().content(
            StackPanel::new()
                .margin(16.0)
                .spacing(8.0)
                .keyed_children(items),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_requires_a_current_error_on_the_exact_automatic_pair() {
        let pair = (15432, 5432);
        let mut routes = Routes {
            entries: Vec::new(),
            connection: watch::channel(()).1,
            automatic_generation: Some(8),
            automatic_attempts: BTreeSet::from([pair]),
            automatic_errors: BTreeMap::from([(pair, "port busy".to_string())]),
            readiness: None,
        };
        let launch = |auto: bool, remote: u16| {
            let options = serde_json::json!({
                "host": "host", "user": "dev", "auth": "none",
                "local_forwards": [{
                    "local_port": 15432, "remote_port": remote, "start_on_connect": auto
                }]
            });
            Source::Ssh(serde_json::from_value(options).unwrap())
        };
        let source = launch(true, 5432);
        assert_eq!(
            routes.failed_preset(8, &source, pair).unwrap().ports(),
            pair
        );
        assert!(routes.failed_preset(9, &source, pair).is_none());
        assert!(routes.failed_preset(8, &launch(true, 5433), pair).is_none());
        assert!(
            routes
                .failed_preset(8, &launch(false, 5432), pair)
                .is_none()
        );
        routes.automatic_errors.clear();
        assert!(routes.failed_preset(8, &source, pair).is_none());
    }

    #[test]
    fn choosing_a_saved_pair_only_fills_the_draft_and_an_unoffered_pair_cannot_overwrite_manual_edits()
     {
        let preset = |local: u16, remote: u16| LocalForwardPreset {
            local_port: local.try_into().unwrap(),
            remote_port: remote.try_into().unwrap(),
            start_on_connect: false,
            name: None,
        };
        let first = preset(15432, 5432);
        let second = preset(15432, 8080);
        let mut connection: SshOptions =
            serde_json::from_value(serde_json::json!({"host":"host","user":"dev","auth":"none"}))
                .unwrap();
        let link_only = preset(6543, 443);
        connection.local_forwards.push(link_only.clone());
        let launch = Source::Ssh(SshOptions {
            local_forwards: vec![first.clone(), second.clone()],
            ..connection.clone()
        });
        let mut panel = Panel::new(
            Origin {
                pane: 31,
                generation: 2,
            },
            &connection,
            &launch,
        );
        assert_eq!(panel.presets, [first.clone(), second.clone()]);
        assert!(panel.draft.ports().is_err());
        assert_eq!(preset_label(&first), "Windows 15432 → remote 5432");
        panel.choose_preset(first.ports());
        assert_eq!(panel.draft.ports(), Ok((15432, 5432)));
        panel.draft.local.clear();
        panel.draft.remote = "443".into();
        panel.choose_preset(link_only.ports());
        assert_eq!(panel.draft.ports(), Ok((0, 443)));
        panel.choose_preset(second.ports());
        assert_eq!(panel.draft.ports(), Ok((15432, 8080)));
    }

    #[test]
    fn blank_windows_port_requests_assignment_and_supplied_ports_are_decimal_tcp_ports() {
        let mut form = Draft {
            remote: " 65535 ".into(),
            local: String::new(),
        };
        assert_eq!(form.ports(), Ok((0, 65535)));
        form.local = " 00001 ".into();
        assert_eq!(form.ports(), Ok((1, 65535)));
        for bad in [
            "0",
            "65536",
            "-5",
            "+7",
            "0x50",
            "localhost:80",
            "８０",
            "8 0",
        ] {
            form.local = bad.into();
            assert!(form.ports().unwrap_err().contains("Windows"), "{bad}");
            form.local.clear();
            form.remote = bad.into();
            assert!(form.ports().unwrap_err().contains("remote"), "{bad}");
            form.remote = "42".into();
        }
        assert!(Draft::default().ports().is_err());
        assert_eq!(windows_address(50432), "127.0.0.1:50432");
    }

    #[test]
    fn watcher_updates_on_status_change_or_close_and_sleeps_between_changes() {
        let (first, rx1) = watch::channel(0);
        let (second, rx2) = watch::channel(4);
        let mut watches = vec![rx1, rx2];
        assert!(!changed(&mut watches));
        first.send_replace(1);
        first.send_replace(2);
        assert!(changed(&mut watches));
        assert_eq!(*watches[0].borrow(), 2);
        assert!(!changed(&mut watches));
        second.send_replace(0);
        drop(second);
        assert!(changed(&mut watches));
        assert_eq!(watches.len(), 1);
        assert!(!changed(&mut watches));
    }
}
