use super::*;
use crate::events::{Inbox, NoticeSource};
use std::collections::BTreeSet;
use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};
use windows::core::w;

mod alerts;

pub type WindowId = u64;
const LEGACY_WINDOW: WindowId = 1;

/// The layout currently applied to the window, independent of minimization.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum WindowMode {
    #[default]
    Normal,
    Fullscreen,
    DropDown {
        height_percent: u8,
        auto_hide: bool,
    },
}

/// These switches can coexist with any layout, including fullscreen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct WindowPresentation {
    #[serde(flatten)]
    pub mode: WindowMode,
    pub focus_mode: bool,
    pub always_on_top: bool,
}

impl From<WindowMode> for WindowPresentation {
    fn from(mode: WindowMode) -> Self {
        Self {
            mode,
            ..Self::default()
        }
    }
}

#[derive(Default)]
struct Window {
    workspace: Option<String>,
    inbox: Option<Inbox>,
    hwnd: usize,
    ui: Option<UiHandler>,
    capture: Option<CapturePng>,
    details: Option<WindowDetails>,
}

struct WindowDetails {
    name: Option<String>,
    active_tab_title: Option<String>,
    summon_shortcut: Option<crate::shortcuts::Chord>,
    presentation: WindowPresentation,
    tab_count: usize,
}

#[derive(Serialize)]
struct WindowListing {
    window_id: WindowId,
    name: Option<String>,
    active_tab_title: Option<String>,
    #[serde(skip)]
    inbox: Option<Inbox>,
    #[serde(skip_serializing_if = "Option::is_none")]
    summon_shortcut: Option<crate::shortcuts::Chord>,
    #[serde(flatten)]
    presentation: WindowPresentation,
    minimized: bool,
    tab_count: usize,
    pane_count: usize,
    active: bool,
}

impl WindowListing {
    // Read the inbox only after releasing the registry lock.
    fn into_json(self) -> Value {
        let mut row = json!(self);
        row["unread_alerts"] = self.inbox.as_ref().map_or(0, Inbox::unread_count).into();
        row
    }
}

impl Window {
    fn listing(&self, id: WindowId, pane_count: usize, active: bool) -> Option<WindowListing> {
        let details = self.details.as_ref()?;
        Some(WindowListing {
            window_id: id,
            name: details.name.clone(),
            active_tab_title: details.active_tab_title.clone(),
            inbox: self.inbox.clone(),
            summon_shortcut: details.summon_shortcut,
            presentation: details.presentation,
            // The shell can minimize a window without changing the tab snapshot.
            minimized: self.hwnd != 0 && unsafe { IsIconic(HWND(self.hwnd as _)) }.as_bool(),
            tab_count: details.tab_count,
            pane_count,
            active,
        })
    }
}

#[derive(Default)]
struct State {
    windows: BTreeMap<WindowId, Window>,
    name_changes: Option<tokio::sync::watch::Sender<()>>,
    used: BTreeSet<WindowId>,
    recent: Vec<WindowId>,
    // Each pane has one authoritative owner, including through a live move.
    panes: BTreeMap<u64, (WindowId, Pane)>,
    moving: BTreeMap<u64, bool>, // true once removed from the source's local view
    pending_pane_requests: BTreeMap<u64, Vec<UiRequest>>,
    manifest: Option<PathBuf>,
}

impl State {
    fn listing(&self) -> Vec<(WindowId, Pane)> {
        let active = self.recent.last();
        self.panes
            .values()
            .cloned()
            .map(|(id, mut pane)| {
                pane.active &= active == Some(&id);
                (id, pane)
            })
            .collect()
    }

    fn named_window(&self, name: &str) -> Result<Option<WindowId>> {
        let mut matches = self.windows.iter().filter_map(|(&id, window)| {
            (window.details.as_ref()?.name.as_deref() == Some(name)).then_some(id)
        });
        let id = matches.next();
        ensure!(
            matches.next().is_none(),
            "multiple windows named {name:?}. Use list-windows and a numeric ID"
        );
        Ok(id)
    }

    fn notify_name_change(&self) {
        if let Some(changes) = &self.name_changes {
            changes.send_replace(());
        }
    }

    fn legacy_workspace(&self) -> Option<String> {
        (self.windows.len() == 1)
            .then(|| self.windows.values().next()?.workspace.clone())
            .flatten()
    }

    fn publish(&self) -> Result<()> {
        let Some(manifest) = &self.manifest else {
            return Ok(());
        };
        let pid = std::process::id();
        let record = Instance {
            version: VERSION,
            pid,
            pipe: pipe_name(pid),
            workspace: self.legacy_workspace(),
            workspace_windows: Some(
                self.windows
                    .iter()
                    .filter_map(|(id, w)| {
                        Some(WorkspaceHint {
                            window_id: *id,
                            workspace: w.workspace.clone()?,
                        })
                    })
                    .collect(),
            ),
        };
        let mut file = tempfile::NamedTempFile::new_in(
            manifest.parent().context("Invalid discovery directory")?,
        )?;
        serde_json::to_writer(&mut file, &record)?;
        file.persist(manifest)?;
        Ok(())
    }
}

#[derive(Clone)]
pub struct Registry {
    id: WindowId,
    state: Arc<Mutex<State>>,
}

impl Default for Registry {
    fn default() -> Self {
        Self::for_workspace(None)
    }
}

pub struct PaneTransfer {
    state: Arc<Mutex<State>>,
    ids: Vec<u64>,
}
impl Drop for PaneTransfer {
    fn drop(&mut self) {
        let mut state = self.state.lock().unwrap();
        let mut pending = Vec::new();
        for id in &self.ids {
            if state.moving.remove(id) == Some(true) {
                state.panes.remove(id);
            }
            if let Some(requests) = state.pending_pane_requests.remove(id) {
                let ui = state
                    .panes
                    .get(id)
                    .and_then(|(owner, _)| state.windows.get(owner))
                    .and_then(|w| w.ui.clone());
                pending.push((ui, requests));
            }
        }
        drop(state);
        for (ui, requests) in pending {
            for request in requests {
                if request.pane_reply_closed() {
                    continue;
                }
                match &ui {
                    Some(handler) => handler(request),
                    None => request.fail("Pane closed during its window transfer"),
                }
            }
        }
    }
}

impl Registry {
    pub fn for_workspace(key: Option<String>) -> Self {
        Self::window(LEGACY_WINDOW, key)
    }

    pub fn window(id: WindowId, workspace: Option<String>) -> Self {
        assert_ne!(id, 0, "window ID zero is reserved");
        let mut state = State::default();
        state.windows.insert(
            id,
            Window {
                workspace,
                ..Window::default()
            },
        );
        state.used.insert(id);
        state.recent.push(id);
        Self {
            id,
            state: Arc::new(Mutex::new(state)),
        }
    }

    pub fn window_id(&self) -> WindowId {
        self.id
    }

    pub fn register_window(&self, id: WindowId, workspace: Option<String>) -> Result<Self> {
        let mut state = self.state.lock().unwrap();
        ensure!(
            id != 0 && state.used.insert(id),
            "Window ID {id} already used or invalid"
        );
        state.windows.insert(
            id,
            Window {
                workspace,
                ..Window::default()
            },
        );
        state.recent.insert(0, id);
        if let Err(error) = state.publish() {
            state.windows.remove(&id);
            state.used.remove(&id);
            state.recent.retain(|w| *w != id);
            return Err(error);
        }
        Ok(Self {
            id,
            state: self.state.clone(),
        })
    }

    pub fn activate(&self) {
        let mut state = self.state.lock().unwrap();
        if state.windows.contains_key(&self.id) {
            state.recent.retain(|w| *w != self.id);
            state.recent.push(self.id);
        }
    }

    pub fn unregister(&self) -> Result<()> {
        let mut state = self.state.lock().unwrap();
        let Some(window) = state.windows.remove(&self.id) else {
            return Ok(());
        };
        clear_tag(window.hwnd, self.id);
        if let Some(inbox) = &window.inbox {
            inbox.notify_change();
        }
        state.notify_name_change();
        state.recent.retain(|w| *w != self.id);
        let State { panes, moving, .. } = &mut *state;
        panes.retain(|id, (owner, pane)| {
            if *owner != self.id {
                return true;
            }
            if let Some(detached) = moving.get_mut(id) {
                *detached = true;
                pane.active = false;
                pane.visible = false;
                return true;
            }
            false
        });
        state.publish()
    }

    pub fn set_hwnd(&self, raw: usize) -> Result<()> {
        let mut state = self.state.lock().unwrap();
        let window = state
            .windows
            .get_mut(&self.id)
            .context("Window already closed")?;
        if raw != 0 {
            let hwnd = HWND(raw as _);
            let mut pid = 0;
            unsafe {
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                ensure!(
                    pid == std::process::id() && GetAncestor(hwnd, GA_ROOT) == hwnd,
                    "Invalid native window"
                );
                let old = GetPropW(hwnd, w!("w11term.control.windowId.v1"));
                ensure!(
                    old.is_invalid() || old.0 as usize as u64 == self.id,
                    "Native window already registered"
                );
                SetPropW(
                    hwnd,
                    w!("w11term.control.windowId.v1"),
                    Some(HANDLE(usize::try_from(self.id)? as _)),
                )?;
            }
        }
        if window.hwnd != raw {
            clear_tag(window.hwnd, self.id);
            window.hwnd = raw;
        }
        Ok(())
    }

    pub fn set_ui(&self, handler: impl Fn(UiRequest) + Send + Sync + 'static) {
        if let Some(window) = self.state.lock().unwrap().windows.get_mut(&self.id) {
            window.ui = Some(Arc::new(handler));
        }
    }

    pub fn set_inbox(&self, inbox: Inbox) {
        if let Some(window) = self.state.lock().unwrap().windows.get_mut(&self.id)
            && let Some(old) = window.inbox.replace(inbox)
        {
            old.notify_change();
        }
    }

    pub fn set_window_details(
        &self,
        name: Option<&str>,
        active_tab_title: Option<&str>,
        tab_count: usize,
        summon_shortcut: Option<crate::shortcuts::Chord>,
        presentation: impl Into<WindowPresentation>,
    ) {
        let mut state = self.state.lock().unwrap();
        if let Some(window) = state.windows.get_mut(&self.id) {
            let changed = window
                .details
                .as_ref()
                .and_then(|details| details.name.as_deref())
                != name;
            window.details = Some(WindowDetails {
                name: name.map(str::to_owned),
                active_tab_title: active_tab_title.map(str::to_owned),
                summon_shortcut,
                presentation: presentation.into(),
                tab_count,
            });
            if changed {
                state.notify_name_change();
            }
        }
    }

    pub fn set_capture(&self, capture: CapturePng) {
        if let Some(window) = self.state.lock().unwrap().windows.get_mut(&self.id) {
            window.capture = Some(capture);
        }
    }

    pub(super) fn capture_for(&self, id: u64, fallback: CapturePng) -> Result<(Pane, CapturePng)> {
        let state = self.state.lock().unwrap();
        let (owner, pane) = state
            .panes
            .get(&id)
            .with_context(|| format!("unknown pane {id}"))?;
        let capture = pane
            .capture
            .clone()
            .or_else(|| state.windows.get(owner).and_then(|w| w.capture.clone()))
            .unwrap_or(fallback);
        Ok((pane.clone(), capture))
    }

    pub(super) fn active_ui(&self) -> Result<UiHandler> {
        let state = self.state.lock().unwrap();
        let owner = *state.recent.last().context("No terminal windows remain")?;
        state
            .windows
            .get(&owner)
            .and_then(|window| window.ui.clone())
            .context("Window's GUI control handler is unavailable")
    }

    // Resolve once before dispatch. The registry never reuses IDs, so even
    // closing a window and reusing its name cannot redirect a queued action.
    pub(super) fn target_id(&self, target: WindowTarget) -> Result<WindowId> {
        match target {
            WindowTarget::Id(id) => Ok(id),
            WindowTarget::Named { name } => self
                .state
                .lock()
                .unwrap()
                .named_window(name.as_str())?
                .with_context(|| format!("no window named {:?}", name.as_str())),
        }
    }

    pub(super) fn window_ui(&self, id: WindowId) -> Result<UiHandler> {
        self.state
            .lock()
            .unwrap()
            .windows
            .get(&id)
            .with_context(|| format!("unknown window {id}"))?
            .ui
            .clone()
            .with_context(|| format!("GUI control handler for window {id} is unavailable"))
    }

    pub(super) fn all_window_uis(&self) -> Result<Vec<(WindowId, UiHandler)>> {
        self.state
            .lock()
            .unwrap()
            .windows
            .iter()
            .map(|(&id, window)| {
                let ui = window.ui.clone().with_context(|| {
                    format!("GUI control handler for window {id} is unavailable")
                })?;
                Ok((id, ui))
            })
            .collect()
    }

    /// Recheck an already-queued request on the GUI thread. A transfer may
    /// have completed since the control worker first chose this window.
    pub fn for_this_window(&self, request: UiRequest) -> Option<UiRequest> {
        if let Some(pane) = request.routed_pane() {
            self.route_pane_request(pane, request, true)
        } else {
            Some(request)
        }
    }

    pub(super) fn post_pane_request(&self, id: u64, request: UiRequest) {
        let _ = self.route_pane_request(id, request, false);
    }

    fn route_pane_request(
        &self,
        id: u64,
        request: UiRequest,
        accept_local: bool,
    ) -> Option<UiRequest> {
        if request.pane_reply_closed() {
            return None;
        }
        let mut state = self.state.lock().unwrap();
        let Some(owner) = state.panes.get(&id).map(|(owner, _)| *owner) else {
            request.fail(&format!("unknown pane {id}"));
            return None;
        };
        if state.moving.contains_key(&id) {
            let waiting = state.pending_pane_requests.entry(id).or_default();
            waiting.retain(|request| !request.pane_reply_closed());
            if waiting.len() >= 8 {
                request.fail("Too many requests waiting on the pane transfer");
            } else {
                waiting.push(request);
            }
            return None;
        }
        if accept_local && owner == self.id {
            return Some(request);
        }
        let ui = state.windows.get(&owner).and_then(|w| w.ui.clone());
        drop(state);
        if let Some(ui) = ui {
            ui(request);
        } else {
            request.fail("Window's GUI control handler is unavailable");
        }
        None
    }

    pub fn begin_transfer(&self, ids: &[u64]) -> Result<PaneTransfer> {
        let mut state = self.state.lock().unwrap();
        ensure!(
            !ids.is_empty()
                && ids.iter().all(|id| !state.moving.contains_key(id)
                    && state
                        .panes
                        .get(id)
                        .is_some_and(|(owner, _)| *owner == self.id)),
            "Pane closed, moved, or already in transfer"
        );
        state.moving.extend(ids.iter().map(|id| (*id, false)));
        Ok(PaneTransfer {
            state: self.state.clone(),
            ids: ids.to_vec(),
        })
    }

    pub fn replace(&self, panes: impl IntoIterator<Item = Pane>) {
        // Evaluate UI data outside the global lock.
        let mut next: BTreeMap<_, _> = panes.into_iter().map(|pane| (pane.id, pane)).collect();
        let mut state = self.state.lock().unwrap();
        if !state.windows.contains_key(&self.id) {
            return;
        }
        let mut layout_changed = false;
        let State { panes, moving, .. } = &mut *state;
        panes.retain(|id, (owner, old)| {
            if let Some(new) = next.remove(id) {
                if *owner == self.id || moving.contains_key(id) {
                    layout_changed |= *owner != self.id || new.tab_id != old.tab_id;
                    *owner = self.id;
                    *old = new;
                    if let Some(detached) = moving.get_mut(id) {
                        *detached = false;
                    }
                }
                return true;
            }
            if *owner != self.id {
                return true;
            }
            if let Some(detached) = moving.get_mut(id) {
                *detached = true;
                old.active = false;
                old.visible = false;
                return true;
            }
            false
        });
        layout_changed |= !next.is_empty();
        panes.extend(next.into_iter().map(|(id, pane)| (id, (self.id, pane))));
        // An existing unread notice can start matching --tab after a split moves.
        if layout_changed && let Some(inbox) = &state.windows[&self.id].inbox {
            inbox.notify_change();
        }
    }

    pub(super) fn pane(&self, id: u64) -> Result<Pane> {
        self.state
            .lock()
            .unwrap()
            .panes
            .get(&id)
            .map(|(_, pane)| pane.clone())
            .with_context(|| format!("unknown pane {id}"))
    }

    pub fn pane_location(&self, id: u64) -> Result<(WindowId, u64)> {
        let state = self.state.lock().unwrap();
        ensure!(!state.moving.contains_key(&id), "pane {id} is moving");
        let (window, pane) = state
            .panes
            .get(&id)
            .with_context(|| format!("unknown pane {id}"))?;
        Ok((*window, pane.tab_id))
    }

    pub(super) fn listing(&self) -> Vec<(WindowId, Pane)> {
        self.state.lock().unwrap().listing()
    }

    pub(super) fn sessions_with_unread(&self) -> Vec<(WindowId, Pane, usize)> {
        let (sessions, inboxes) = {
            let state = self.state.lock().unwrap();
            let inboxes = state
                .windows
                .iter()
                .filter_map(|(&id, window)| Some((id, window.inbox.clone()?)))
                .collect::<Vec<_>>();
            (state.listing(), inboxes)
        };
        // Read each bounded inbox once. Counts belong to the current owner,
        // even when the same pane has just moved to a sibling window.
        let mut counts = BTreeMap::new();
        for (window, inbox) in inboxes {
            for target in inbox.unread_targets() {
                if let NoticeSource::Pane(pane) = target.source() {
                    *counts.entry((window, pane)).or_insert(0) += 1;
                }
            }
        }
        sessions
            .into_iter()
            .map(|(id, pane)| {
                let unread = counts.get(&(id, pane.id)).copied().unwrap_or_default();
                (id, pane, unread)
            })
            .collect()
    }

    pub(super) fn list_windows(&self) -> Value {
        let state = self.state.lock().unwrap();
        let mut pane_counts = BTreeMap::new();
        for (owner, _) in state.panes.values() {
            *pane_counts.entry(*owner).or_insert(0) += 1;
        }
        let active = state.recent.last();
        let windows: Vec<_> = state
            .windows
            .iter()
            .filter_map(|(id, window)| {
                window.listing(
                    *id,
                    pane_counts.get(id).copied().unwrap_or(0),
                    active == Some(id),
                )
            })
            .collect();
        drop(state);
        let windows: Vec<_> = windows.into_iter().map(WindowListing::into_json).collect();
        json!({ "windows": windows })
    }

    pub(super) async fn find_window(
        &self,
        name: &str,
        timeout_seconds: Option<u64>,
    ) -> Result<Value> {
        let deadline = if let Some(seconds) = timeout_seconds {
            ensure!(
                (1..=3600).contains(&seconds),
                "find-window timeout must be 1..=3600 seconds"
            );
            Some(tokio::time::Instant::now() + Duration::from_secs(seconds))
        } else {
            None
        };
        loop {
            let (deadline, mut changes) = {
                let mut state = self.state.lock().unwrap();
                if let Some(id) = state.named_window(name)? {
                    let count = state
                        .panes
                        .values()
                        .filter(|(owner, _)| *owner == id)
                        .count();
                    let listing = state.windows[&id]
                        .listing(id, count, state.recent.last() == Some(&id))
                        .context("window is not published")?;
                    drop(state);
                    return Ok(listing.into_json());
                }
                let deadline = deadline.with_context(|| format!("no window named {name:?}"))?;
                ensure!(!state.windows.is_empty(), "GUI is closed");
                // Subscribe under the lookup lock so a concurrent rename cannot be missed.
                let changes = state
                    .name_changes
                    .get_or_insert_with(|| tokio::sync::watch::channel(()).0);
                (deadline, changes.subscribe())
            };
            tokio::time::timeout_at(deadline, changes.changed())
                .await
                .with_context(|| format!("timed out waiting for window {name:?}"))?
                .context("GUI is closed")?;
        }
    }

    pub fn pane_input_in_window(
        &self,
        window: WindowId,
        id: u64,
    ) -> Option<tokio::sync::mpsc::UnboundedSender<Command>> {
        let state = self.state.lock().unwrap();
        let (owner, pane) = state.panes.get(&id)?;
        (*owner == window && !state.moving.contains_key(&id)).then(|| pane.input.clone())
    }

    pub(super) fn legacy_workspace(&self) -> Option<String> {
        self.state.lock().unwrap().legacy_workspace()
    }

    pub(super) fn workspace_windows(&self, key: &str) -> Vec<WorkspaceMatch> {
        self.state
            .lock()
            .unwrap()
            .windows
            .iter()
            .filter(|(_, w)| w.workspace.as_deref() == Some(key))
            .map(|(id, w)| WorkspaceMatch {
                window_id: *id,
                hwnd: w.hwnd,
            })
            .collect()
    }

    pub(super) fn set_manifest(&self, path: PathBuf) -> Result<()> {
        let mut state = self.state.lock().unwrap();
        state.manifest = Some(path);
        state.publish()
    }

    pub(super) fn stop_publishing(&self) {
        self.state.lock().unwrap().manifest = None;
    }

    pub(super) fn publish_workspace(&self, id: WindowId, workspace: Option<String>) -> Result<()> {
        let mut state = self.state.lock().unwrap();
        let window = state
            .windows
            .get_mut(&id)
            .context("Workspace window closed")?;
        let previous = std::mem::replace(&mut window.workspace, workspace);
        if let Err(e) = state.publish() {
            state.windows.get_mut(&id).unwrap().workspace = previous;
            return Err(e);
        }
        Ok(())
    }
}

fn clear_tag(raw: usize, id: WindowId) {
    let mut pid = 0;
    if raw != 0 {
        unsafe {
            GetWindowThreadProcessId(HWND(raw as _), Some(&mut pid));
        }
    }
    if pid == std::process::id() && native_window_matches(raw, id) {
        unsafe {
            let _ = RemovePropW(HWND(raw as _), w!("w11term.control.windowId.v1"));
        }
    }
}

/// Used only for an explicit user workspace switch. The registry never focuses a window.
pub fn native_window_matches(raw: usize, id: WindowId) -> bool {
    let tag = unsafe { GetPropW(HWND(raw as _), w!("w11term.control.windowId.v1")) };
    !tag.is_invalid() && tag.0 as usize as u64 == id
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window_control(registry: &Registry) {
        let id = registry.window_id();
        registry.set_ui(move |request| {
            let reply = match request {
                UiRequest::Open { reply, .. }
                | UiRequest::Resize { reply, .. }
                | UiRequest::ClosePane { reply, .. }
                | UiRequest::OpenSshShell { reply, .. }
                | UiRequest::SplitPane { reply, .. }
                | UiRequest::MoveTab { reply, .. }
                | UiRequest::SelectPaneView { reply, .. }
                | UiRequest::RenamePane { reply, .. }
                | UiRequest::GetTabLayout { reply, .. } => reply,
                _ => unreachable!("unexpected window control request"),
            };
            let _ = reply.send(Ok(json!(id)));
        });
    }

    fn pane(id: u64) -> Pane {
        Pane {
            id,
            tab_id: id + 10,
            tab_title: None,
            pane_name: None,
            label: "fixture".into(),
            active: true,
            visible: true,
            read_only: false,
            capture: None,
            input: mpsc::unbounded_channel().0,
        }
    }

    fn capture() -> CapturePng {
        Arc::new(|_, _, _| unreachable!())
    }

    #[tokio::test(start_paused = true)]
    async fn diagnostic_tool_check_uses_wait_capacity_and_requests_only_the_selected_ssh_pane() {
        let registry = Registry::default();
        let (input, mut jobs) = mpsc::unbounded_channel();
        registry.replace([
            pane(1),
            Pane {
                input,
                active: false,
                ..pane(7)
            },
        ]);
        let request: Request = serde_json::from_value(json!({
            "verb": "check-diagnostic-tools", "pane": 7
        }))
        .unwrap();
        assert!(uses_wait_capacity(&request));
        let running = registry.execute(request, capture());
        tokio::pin!(running);
        let job = tokio::select! {
            msg = jobs.recv() => msg.unwrap(),
            _ = &mut running => panic!("request finished before dispatch"),
        };
        let Command::TriageTarget {
            generation: None,
            reply,
        } = job
        else {
            panic!("expected a diagnostic request for the current SSH connection");
        };
        assert!(reply.send(Err("SSH unavailable".into())).is_ok());
        assert_eq!(running.await.unwrap_err().to_string(), "SSH unavailable");
    }

    #[tokio::test(start_paused = true)]
    async fn a_disconnected_sftp_caller_cancels_without_using_command_capacity() {
        let registry = Registry::default();
        let (input, mut jobs) = mpsc::unbounded_channel();
        registry.replace([Pane { input, ..pane(1) }]);
        let request = Request::Sftp {
            pane: 1,
            timeout_seconds: 3600,
            operation: crate::sftp::Operation::Stat {
                path: "/example".into(),
            },
        };
        assert!(uses_wait_capacity(&request));
        assert!(uses_wait_capacity(&Request::LinuxTriage {
            pane: 1,
            stream_kib: None,
            connection_generation: None,
            output_file: None
        }));
        assert!(uses_wait_capacity(&Request::ListPacketInterfaces {
            pane: 1
        }));
        assert!(!uses_wait_capacity(&Request::List));
        assert!(!uses_wait_capacity(&Request::ClosePane { pane: 1 }));
        assert!(!uses_wait_capacity(&Request::StopCpuProfile {
            pane: 1,
            connection_generation: 1.try_into().unwrap(),
            job_id: "job".into()
        }));
        let (peer, mut pipe) = tokio::io::duplex(8);
        let running = while_client_waits(&mut pipe, registry.execute(request, capture()));
        tokio::pin!(running);
        let job = tokio::select! {
            msg = jobs.recv() => match msg.unwrap() {
                Command::Sftp(job) => job,
                _ => panic!("expected an SFTP job"),
            },
            _ = &mut running => panic!("request finished before dispatch"),
        };
        let cancel = job.cancel.unwrap();
        assert!(!cancel.is_cancelled());
        drop(peer);
        assert!(running.await.is_none());
        assert!(cancel.is_cancelled());
        assert!(job.reply.is_closed());
    }

    #[tokio::test(start_paused = true)]
    async fn local_forward_wait_rechecks_only_after_updates_and_keeps_the_generation() {
        use super::super::{LocalForwardOperation, LocalForwardReply, LocalForwardTarget};
        use std::num::NonZeroU64;
        use tokio::sync::watch;

        let registry = Registry::default();
        registry.replace([pane(3)]);
        let (sent, mut requests) = mpsc::unbounded_channel();
        registry.set_ui(move |request| sent.send(request).unwrap());
        let wait = tokio::spawn(async move {
            registry
                .execute(
                    Request::WaitLocalForward {
                        pane: 3,
                        local_port: Some(8080.try_into().unwrap()),
                        name: None,
                        timeout_seconds: 10,
                        connection_generation: None,
                    },
                    capture(),
                )
                .await
        });
        let (routes, _) = watch::channel(());
        let (connection, _) = watch::channel(());
        let generation = NonZeroU64::new(7).unwrap();

        for expected in [None, Some(generation)] {
            let UiRequest::LocalForward {
                pane: 3,
                connection_generation,
                operation,
                reply,
            } = requests.recv().await.unwrap()
            else {
                panic!("unexpected GUI request")
            };
            assert_eq!(connection_generation, expected);
            assert!(
                matches!(operation, LocalForwardOperation::Wait { target: LocalForwardTarget::Port(port), .. } if port.get() == 8080)
            );
            reply
                .send(Ok(LocalForwardReply::Waiting {
                    generation,
                    routes: routes.subscribe(),
                    connection: connection.subscribe(),
                }))
                .unwrap();

            tokio::time::advance(std::time::Duration::from_millis(600)).await;
            assert!(matches!(
                requests.try_recv(),
                Err(mpsc::error::TryRecvError::Empty)
            ));
            match expected {
                None => {
                    routes.send_replace(());
                }
                Some(_) => {
                    connection.send_replace(());
                }
            }
        }

        let UiRequest::LocalForward {
            pane: 3,
            connection_generation: Some(expected),
            reply,
            ..
        } = requests.recv().await.unwrap()
        else {
            panic!("connection change lost the pinned generation")
        };
        assert_eq!(expected, generation);
        reply
            .send(Err("The SSH connection generation changed".into()))
            .unwrap();
        assert_eq!(
            wait.await.unwrap().unwrap_err().to_string(),
            "The SSH connection generation changed"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn local_forward_wait_keeps_its_requester_scope_and_returns_the_shared_owner() {
        use super::super::LocalForwardReply;
        use std::num::NonZeroU64;
        use tokio::sync::watch;

        let registry = Registry::default();
        registry.replace([pane(3), pane(9)]);
        let (sent, mut requests) = mpsc::unbounded_channel();
        registry.set_ui(move |request| sent.send(request).unwrap());
        let waiting = tokio::spawn(async move {
            registry
                .execute(
                    Request::WaitLocalForward {
                        pane: 3,
                        local_port: None,
                        name: Some("Dashboard".into()),
                        timeout_seconds: 10,
                        connection_generation: None,
                    },
                    capture(),
                )
                .await
        });
        let UiRequest::LocalForward {
            pane: 3,
            connection_generation: None,
            reply,
            ..
        } = requests.recv().await.unwrap()
        else {
            panic!("expected the initial forward request for the requesting pane");
        };
        let (routes, _) = watch::channel(());
        let (connection, _) = watch::channel(());
        let generation = NonZeroU64::new(7).unwrap();
        reply
            .send(Ok(LocalForwardReply::Waiting {
                generation,
                routes: routes.subscribe(),
                connection: connection.subscribe(),
            }))
            .unwrap();

        routes.send_replace(());
        let UiRequest::LocalForward {
            pane: 3,
            connection_generation: Some(pinned),
            reply,
            ..
        } = requests.recv().await.unwrap()
        else {
            panic!("expected the forward retry to retain the requesting pane and generation");
        };
        assert_eq!(pinned, generation);
        let owner_receipt = serde_json::json!({
            "pane": 9,
            "connection_generation": 13,
            "forward": {"id": 42},
        });
        reply
            .send(Ok(LocalForwardReply::Ready(owner_receipt.clone())))
            .unwrap();
        assert_eq!(waiting.await.unwrap().unwrap(), owner_receipt);
    }

    #[tokio::test(start_paused = true)]
    async fn local_forward_wait_times_out_when_no_listener_starts() {
        use super::super::LocalForwardReply;
        use std::num::NonZeroU64;
        use tokio::{sync::watch, time::Instant};

        let registry = Registry::default();
        registry.replace([pane(3)]);
        let (routes, _) = watch::channel(());
        let (connection, _) = watch::channel(());
        let (watched_routes, watched_connection) = (routes.subscribe(), connection.subscribe());
        registry.set_ui(move |request| {
            let UiRequest::LocalForward { reply, .. } = request else {
                panic!("unexpected GUI request")
            };
            reply
                .send(Ok(LocalForwardReply::Waiting {
                    generation: NonZeroU64::new(7).unwrap(),
                    routes: watched_routes.clone(),
                    connection: watched_connection.clone(),
                }))
                .unwrap();
        });
        let started = Instant::now();
        let error = registry
            .execute(
                Request::WaitLocalForward {
                    pane: 3,
                    local_port: Some(8080.try_into().unwrap()),
                    name: None,
                    timeout_seconds: 2,
                    connection_generation: None,
                },
                capture(),
            )
            .await
            .unwrap_err();
        assert_eq!(started.elapsed(), std::time::Duration::from_secs(2));
        assert_eq!(
            error.to_string(),
            "Timed out waiting for local forward 127.0.0.1:8080 in pane 3"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn inspect_reports_a_missing_closed_or_unresponsive_pane() {
        let registry = Registry::default();
        let inspect = || registry.execute(Request::Inspect { pane: 7 }, capture());
        assert!(
            inspect()
                .await
                .unwrap_err()
                .to_string()
                .contains("unknown pane 7")
        );
        registry.replace([pane(7)]);
        assert!(
            inspect()
                .await
                .unwrap_err()
                .to_string()
                .contains("pane is closed")
        );
        let (input, _unresponsive) = mpsc::unbounded_channel();
        registry.replace([Pane { input, ..pane(7) }]);
        assert!(
            inspect()
                .await
                .unwrap_err()
                .to_string()
                .contains("inspection timed out")
        );
    }

    #[tokio::test]
    async fn open_uses_last_active_window_and_each_window_keeps_its_visible_panes() {
        let one = Registry::default();
        let two = one.register_window(2, None).unwrap();
        window_control(&one);
        window_control(&two);
        one.replace([pane(11)]);
        two.replace([pane(22)]);
        two.activate();
        let list = one.execute(Request::List, capture()).await.unwrap();
        let panels = list["sessions"].as_array().unwrap();
        assert_eq!(panels[0]["window_id"], 1);
        assert_eq!(panels[1]["window_id"], 2);
        assert!(panels.iter().all(|p| p["visible"] == true));
        assert_eq!(panels[0]["active"], false);
        assert_eq!(panels[1]["active"], true);
        let open = |window_id| Request::Open {
            profile: "fixture".into(),
            directory: None,
            window_id,
            cols: None,
            rows: None,
            activate: false,
        };
        assert_eq!(one.execute(open(None), capture()).await.unwrap(), 2);
        assert_eq!(
            one.execute(open(Some(WindowTarget::Id(1))), capture())
                .await
                .unwrap(),
            1
        );
        assert_eq!(one.execute(open(None), capture()).await.unwrap(), 2);
        assert_eq!(
            two.execute(
                Request::Resize {
                    pane: 11,
                    cols: 80,
                    rows: 32
                },
                capture()
            )
            .await
            .unwrap(),
            1
        );
        two.unregister().unwrap();
        assert_eq!(two.execute(open(None), capture()).await.unwrap(), 1);
        assert_eq!(
            two.execute(open(Some(WindowTarget::Id(2))), capture())
                .await
                .unwrap_err()
                .to_string(),
            "unknown window 2"
        );
        assert!(one.register_window(2, None).is_err());
    }

    #[tokio::test]
    async fn exact_window_lookup_rejects_ambiguous_names_and_ignores_titles() {
        let first = Registry::default();
        let second = first.register_window(2, None).unwrap();
        first.set_window_details(None, Some("Ops 夜"), 1, None, WindowMode::Normal);
        let find = || Request::FindWindow {
            name: TabTitle::try_from("Ops 夜".to_owned()).unwrap(),
            timeout_seconds: None,
        };
        assert!(first.execute(find(), capture()).await.is_err());
        second.set_window_details(
            Some("Ops 夜"),
            Some("Build"),
            2,
            None,
            WindowMode::Fullscreen,
        );
        second.replace([pane(22)]);
        let found = first.execute(find(), capture()).await.unwrap();
        assert_eq!(found, first.list_windows()["windows"][1]);
        assert_eq!(found["pane_count"], 1);
        assert_eq!(found["active"], false);
        for name in ["ops 夜", "Ops", "Build"] {
            assert!(first.find_window(name, None).await.is_err());
        }
        first.set_window_details(Some("Ops 夜"), None, 1, None, WindowMode::Normal);
        let error = first.find_window("Ops 夜", Some(30)).await.unwrap_err();
        assert!(error.to_string().contains("multiple windows"));
        second.unregister().unwrap();
        assert_eq!(
            first.find_window("Ops 夜", None).await.unwrap()["window_id"],
            1
        );
    }

    #[tokio::test(start_paused = true)]
    async fn waiting_for_names_follows_publication_and_renames_with_one_deadline() {
        let registry = Registry::default();
        let child = registry.register_window(2, None).unwrap();
        let wait = registry.find_window("Ops", Some(10));
        tokio::pin!(wait);
        tokio::select! {
            biased;
            result = &mut wait => panic!("unpublished window matched {result:?}"),
            _ = tokio::task::yield_now() => {}
        }
        child.set_window_details(Some("Ops"), None, 1, None, WindowMode::Normal);
        assert_eq!(wait.await.unwrap()["window_id"], 2);
        let start = tokio::time::Instant::now();
        let (result, found, ()) = tokio::join!(
            registry.find_window("Missing", Some(5)),
            registry.find_window("New", Some(5)),
            async {
                tokio::time::sleep(Duration::from_secs(3)).await;
                child.set_window_details(Some("New"), None, 1, None, WindowMode::Normal);
            }
        );
        assert!(result.unwrap_err().to_string().contains("timed out"));
        assert_eq!(found.unwrap()["window_id"], 2);
        assert_eq!(start.elapsed(), Duration::from_secs(5));
        for invalid in [0, 3601] {
            assert!(registry.find_window("New", Some(invalid)).await.is_err());
        }
    }

    #[tokio::test]
    async fn named_destinations_never_fall_back_or_redirect_pending_actions() {
        let first = Registry::default();
        let second = first.register_window(2, None).unwrap();
        first.set_ui(|_| panic!("request reached the foreground window"));
        window_control(&second);
        let open = || {
            serde_json::from_value::<Request>(json!({
                "verb": "open", "profile": "fixture", "window_id": {"name":"Ops"}
            }))
            .unwrap()
        };
        assert!(
            first
                .execute(open(), capture())
                .await
                .unwrap_err()
                .to_string()
                .contains("no window named")
        );
        second.set_window_details(Some("Ops"), None, 1, None, WindowMode::Normal);
        assert_eq!(first.execute(open(), capture()).await.unwrap(), 2);
        let queued = first.target_id("@Ops".parse().unwrap()).unwrap();
        first.set_window_details(Some("Ops"), None, 1, None, WindowMode::Normal);
        assert!(
            first
                .execute(open(), capture())
                .await
                .unwrap_err()
                .to_string()
                .contains("multiple windows")
        );
        second.unregister().unwrap();
        assert!(first.window_ui(queued).is_err());
        assert_eq!(first.target_id("@Ops".parse().unwrap()).unwrap(), 1);
    }

    #[tokio::test]
    async fn window_name_targets_an_inactive_window_and_never_falls_back_after_close() {
        let one = Registry::default();
        let two = one.register_window(2, None).unwrap();
        one.set_ui(|_| panic!("rename reached the active window"));
        two.set_ui(|request| {
            let UiRequest::RenameWindow { name, reply } = request else {
                panic!("unexpected window request");
            };
            let _ = reply.send(Ok(json!(name)));
        });
        one.activate();
        let request = || Request::RenameWindow {
            window_id: WindowTarget::Id(2),
            name: Some(TabTitle::try_from("Night shift".to_string()).unwrap()),
        };
        assert_eq!(
            one.execute(request(), capture()).await.unwrap(),
            "Night shift"
        );
        two.unregister().unwrap();
        let error = one.execute(request(), capture()).await.unwrap_err();
        assert!(error.to_string().contains("unknown window 2"));
    }

    #[tokio::test]
    async fn acknowledgements_cannot_follow_moved_alerts_into_another_window() {
        let one = Registry::default();
        let two = one.register_window(2, None).unwrap();
        let first = Inbox::new(|| {});
        let second = Inbox::new(|| {});
        one.set_inbox(first.clone());
        two.set_inbox(second.clone());
        one.set_window_details(Some("Ops"), Some("SSH"), 2, None, WindowMode::Normal);
        let events = crate::events::Events::default();
        events.connect_inbox(11, "SSH", &first);
        events.push("bell", Value::Null);
        first.group_health_watch_needs_attention(11, 7, "Fleet", "East");
        let group_id = first.rows()[0].arrival_id();
        let pane_id = first.rows()[1].arrival_id();
        events.connect_inbox(11, "SSH", &second);
        let request: Request = serde_json::from_value(json!({
            "verb":"mark-alerts-read","window_id":{"name":"Ops"},"arrival_ids":[group_id, pane_id]
        }))
        .unwrap();
        assert!(one.execute(request, capture()).await.is_err());
        assert_eq!(first.unread_count(), 1);
        assert_eq!(second.unread_count(), 1);
        let mark = || Request::MarkAlertsRead {
            window_id: WindowTarget::Id(2),
            arrival_ids: vec![pane_id],
        };
        assert_eq!(
            one.execute(mark(), capture()).await.unwrap(),
            json!({"window_id":2,"marked":1})
        );
        assert_eq!(one.execute(mark(), capture()).await.unwrap()["marked"], 0);
        assert_eq!(first.unread_count(), 1);
        assert_eq!(second.unread_count(), 0);
    }

    #[tokio::test]
    async fn listing_alerts_is_scoped_read_only_and_omits_text_by_default() {
        let registry = Registry::default();
        let inbox = Inbox::new(|| {});
        registry.set_inbox(inbox.clone());
        registry.set_window_details(Some("Ops"), Some("SSH"), 2, None, WindowMode::Normal);
        registry.replace([pane(1)]);
        let events = crate::events::Events::default();
        events.connect_inbox(1, "private source", &inbox);
        events.push("bell", Value::Null);
        inbox.mark_all_read();
        inbox.group_health_watch_needs_attention(1, 7, "Fleet", "private alert");
        events.push("notification", json!({"title":"Hello\nthere"}));
        let request: Request = serde_json::from_value(json!({
            "verb":"list-alerts","window_id":{"name":"Ops"}
        }))
        .unwrap();
        let listed = registry.execute(request, capture()).await.unwrap();
        assert_eq!(listed["window_id"], 1);
        let rows = listed["alerts"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        assert!(
            rows.iter()
                .all(|row| row.get("source").is_none() && row.get("message").is_none())
        );
        assert_eq!(rows[0]["arrival_id"], inbox.rows()[0].arrival_id());
        assert_eq!(rows[0]["category"], "notification");
        assert_eq!(rows[1]["category"], "group");
        assert_eq!(rows[2]["category"], "bell");
        for row in rows {
            let local =
                chrono::DateTime::parse_from_rfc3339(row["received_at"].as_str().unwrap()).unwrap();
            assert_eq!(row["timestamp_ms"], local.timestamp_millis());
            assert_eq!(local.offset(), local.with_timezone(&chrono::Local).offset());
        }
        assert_eq!(rows[0]["tab_id"], 11);
        assert_eq!(rows[1]["kind"], "group-health-watch");
        assert_eq!(rows[1]["watch_id"], 7);
        assert_eq!(rows[1]["pane"], Value::Null);
        assert_eq!(rows[2]["unread"], false);
        let list = |id, pane, tab_id, unread, include_text| {
            registry.list_alerts(AlertList {
                window_id: WindowTarget::Id(id),
                pane,
                tab_id,
                unread,
                include_text,
                filter: None,
                after_arrival: None,
                timeout_seconds: None,
            })
        };
        let pane = list(1, Some(1), None, true, true).await.unwrap();
        let pane = pane["alerts"].as_array().unwrap();
        assert_eq!(pane.len(), 1);
        assert_eq!(pane[0]["source"], "private source");
        assert_eq!(pane[0]["message"], "Hello there");
        let group = list(1, None, Some(1), true, false).await.unwrap();
        assert_eq!(group["alerts"], json!([rows[1]]));
        assert_eq!(inbox.unread_count(), 2);
        registry.replace([]);
        let closed = list(1, Some(1), None, false, false).await.unwrap();
        assert_eq!(closed["alerts"][0]["tab_id"], Value::Null);
        assert_eq!(closed["alerts"][1]["arrival_id"], rows[2]["arrival_id"]);
        assert!(list(1, Some(1), Some(11), true, false).await.is_err());
        assert!(list(1, None, Some(0), true, false).await.is_err());
        assert!(list(2, None, None, true, false).await.is_err());
    }

    #[tokio::test]
    async fn alert_wait_tracks_the_original_window_and_excludes_older_notices() {
        let one = Registry::default();
        let two = one.register_window(2, None).unwrap();
        one.set_window_details(Some("Ops"), None, 1, None, WindowMode::Normal);
        let first = Inbox::new(|| {});
        let second = Inbox::new(|| {});
        one.set_inbox(first.clone());
        two.set_inbox(second.clone());
        let events = crate::events::Events::default();
        events.connect_inbox(7, "SSH", &first);
        events.push("bell", Value::Null);
        let cursor = first.rows()[0].arrival_id();
        let request: Request = serde_json::from_value(json!({
            "verb":"list-alerts", "window_id":{"name":"Ops"}, "after_arrival":cursor,
            "timeout_seconds":5, "filter":"type:bell"
        }))
        .unwrap();
        let wait = one.execute(request, capture());
        tokio::pin!(wait);
        tokio::select! {
            biased;
            result = &mut wait => panic!("stale alert matched {result:?}"),
            _ = tokio::task::yield_now() => {}
        }
        one.set_window_details(Some("Renamed"), None, 1, None, WindowMode::Normal);
        two.set_window_details(Some("Ops"), None, 1, None, WindowMode::Normal);
        let other = crate::events::Events::default();
        other.connect_inbox(8, "SSH", &second);
        other.push("bell", Value::Null);
        events.push("notification", json!({"title":"Bell"}));
        tokio::select! {
            biased;
            result = &mut wait => panic!("unrelated alert matched {result:?}"),
            _ = tokio::task::yield_now() => {}
        }
        events.push("bell", Value::Null);
        let result = wait.await.unwrap();
        assert_eq!(result["window_id"], 1);
        assert_eq!(result["alerts"].as_array().unwrap().len(), 1);
        assert_eq!(
            result["alerts"][0]["arrival_id"],
            first.rows()[0].arrival_id()
        );
        assert_eq!(first.unread_count(), 3);
        assert_eq!(second.unread_count(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn waiting_for_alerts_observes_scope_and_read_changes_with_one_deadline() {
        let registry = Registry::default();
        let inbox = Inbox::new(|| {});
        registry.set_inbox(inbox.clone());
        registry.replace([pane(7)]);
        let events = crate::events::Events::default();
        events.connect_inbox(7, "SSH", &inbox);
        events.push("bell", Value::Null);
        let wait = |filter: &str| {
            registry.execute(
                serde_json::from_value(json!({
                    "verb":"list-alerts", "window_id":1, "tab_id":99,
                    "timeout_seconds":10, "filter":filter
                }))
                .unwrap(),
                capture(),
            )
        };
        let moved = wait("is:unread");
        tokio::pin!(moved);
        tokio::select! {
            biased;
            result = &mut moved => panic!("wrong tab matched {result:?}"),
            _ = tokio::task::yield_now() => {}
        }
        registry.replace([Pane {
            tab_id: 99,
            ..pane(7)
        }]);
        assert_eq!(moved.await.unwrap()["alerts"][0]["tab_id"], 99);
        let read = wait("is:read");
        tokio::pin!(read);
        tokio::select! {
            biased;
            result = &mut read => panic!("unread alert matched {result:?}"),
            _ = tokio::task::yield_now() => {}
        }
        inbox.mark_all_read();
        assert_eq!(read.await.unwrap()["alerts"][0]["unread"], false);
        let start = tokio::time::Instant::now();
        let unmatched = wait("type:group");
        tokio::pin!(unmatched);
        tokio::select! {
            biased;
            result = &mut unmatched => panic!("unrelated alert matched {result:?}"),
            _ = tokio::time::sleep(Duration::from_secs(6)) => {}
        }
        events.push("bell", Value::Null);
        assert!(
            unmatched
                .await
                .unwrap_err()
                .to_string()
                .contains("timed out")
        );
        assert_eq!(start.elapsed().as_secs(), 10);
        let closed = wait("type:group");
        tokio::pin!(closed);
        tokio::select! {
            biased;
            result = &mut closed => panic!("unrelated alert matched {result:?}"),
            _ = tokio::task::yield_now() => {}
        }
        registry.unregister().unwrap();
        assert!(
            closed
                .await
                .unwrap_err()
                .to_string()
                .contains("unknown window")
        );
    }

    #[tokio::test]
    async fn command_alerts_return_status_without_text_or_acknowledgement() {
        use wezterm_term::FinalTermSemanticPrompt::{
            CommandStatus, MarkEndOfInputAndStartOfOutput,
        };
        let registry = Registry::default();
        let inbox = Inbox::new(|| {});
        registry.set_inbox(inbox.clone());
        let events = crate::events::Events::default();
        events.connect_inbox(7, "Private server", &inbox);
        events.push(
            "notification",
            json!({"title":"exit:failed", "exit_code":2, "command_id":99, "connection_generation":8}),
        );
        events.push("command-finished", json!({"exit_code":null}));
        events.push("command-finished", json!({"exit_code":0, "command_id":99}));
        events.command_stream(Some(4));
        assert!(events.set_command_watch(true));
        let now = std::time::Instant::now();
        events.semantic_prompt_at(
            &MarkEndOfInputAndStartOfOutput {
                aid: None,
                command: None,
            },
            None,
            now,
        );
        events.semantic_prompt_at(
            &CommandStatus {
                aid: None,
                status: Some(17),
            },
            Some(31),
            now,
        );
        events.command_stream(Some(5));
        let request = |filter: &str| {
            serde_json::from_value::<Request>(json!({
                "verb":"list-alerts","window_id":1,"pane":7,"filter":filter
            }))
            .unwrap()
        };
        let result = registry
            .execute(request("exit:failed"), capture())
            .await
            .unwrap();
        let alerts = result["alerts"].as_array().unwrap();
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0]["exit_code"], 17);
        assert_eq!(alerts[0]["command_id"], 31);
        assert_eq!(alerts[0]["connection_generation"], 4);
        assert!(alerts[0].get("command").is_none());
        assert!(alerts[0].get("output").is_none());
        assert!(alerts[0].get("source").is_none());
        assert!(alerts[0].get("message").is_none());
        let result = registry
            .execute(request("is:unread"), capture())
            .await
            .unwrap();
        let alerts = result["alerts"].as_array().unwrap();
        assert_eq!(alerts.len(), 4);
        assert_eq!(alerts[1]["exit_code"], 0);
        assert_eq!(alerts[2].get("exit_code"), Some(&Value::Null));
        assert!(alerts[3].get("exit_code").is_none());
        for alert in &alerts[1..] {
            assert!(alert.get("command_id").is_none());
            assert!(alert.get("connection_generation").is_none());
        }
    }

    #[tokio::test]
    async fn filtered_snapshots_are_exclusive_of_the_cursor_and_keep_text_private() {
        let registry = Registry::default();
        let inbox = Inbox::new(|| {});
        registry.set_inbox(inbox.clone());
        let events = crate::events::Events::default();
        events.connect_inbox(7, "Private server", &inbox);
        events.push("notification", json!({"title":"Build finished"}));
        let cursor = inbox.rows()[0].arrival_id();
        events.push("bell", Value::Null);
        events.push("notification", json!({"title":"Build finished"}));
        events.push("notification", json!({"title":"Build failed"}));
        let request = |query: &str| {
            serde_json::from_value::<Request>(json!({
                "verb":"list-alerts","window_id":1,"pane":7,"after_arrival":cursor,"filter":query
            }))
            .unwrap()
        };
        let result = registry
            .execute(
                request("type:notification bldfn private !failed"),
                capture(),
            )
            .await
            .unwrap();
        assert_eq!(result["alerts"].as_array().unwrap().len(), 1);
        assert_eq!(
            result["alerts"][0]["arrival_id"],
            inbox.rows()[1].arrival_id()
        );
        assert!(!result.to_string().contains("Private"));
        assert!(!result.to_string().contains("Build"));
        assert_eq!(inbox.unread_count(), 4);
        for invalid in [
            "  ".to_owned(),
            "a".repeat(crate::search::MAX_QUERY_BYTES + 1),
        ] {
            assert!(
                registry
                    .execute(request(&invalid), capture())
                    .await
                    .is_err()
            );
        }
        assert!(
            serde_json::from_value::<Request>(
                json!({"verb":"list-alerts","window_id":1,"typo":true})
            )
            .is_err()
        );
    }

    #[tokio::test]
    async fn unread_counts_follow_live_panes_and_preserve_window_only_notices() {
        let one = Registry::default();
        let two = one.register_window(2, None).unwrap();
        let first = Inbox::new(|| {});
        let second = Inbox::new(|| {});
        one.set_inbox(first.clone());
        two.set_inbox(second.clone());
        one.set_window_details(Some("Ops"), Some("SSH"), 2, None, WindowMode::Normal);
        two.set_window_details(Some("Work"), Some("Shell"), 1, None, WindowMode::Normal);
        one.replace([pane(11)]);
        two.replace([pane(12)]);
        let events = crate::events::Events::default();
        events.connect_inbox(11, "private alert source", &first);
        events.push("bell", Value::Null);
        events.push("bell", Value::Null);
        first.group_health_watch_needs_attention(11, 7, "Fleet", "private group alert");
        let windows = one.list_windows();
        assert_eq!(windows["windows"][0]["unread_alerts"], 3);
        assert_eq!(windows["windows"][1]["unread_alerts"], 0);
        assert_eq!(
            one.find_window("Ops", None).await.unwrap()["unread_alerts"],
            3
        );
        let sessions = one.execute(Request::List, capture()).await.unwrap();
        assert_eq!(sessions["sessions"][0]["unread_alerts"], 2);
        assert_eq!(sessions["sessions"][1]["unread_alerts"], 0);
        assert!(!windows.to_string().contains("private"));
        assert!(!sessions.to_string().contains("private"));
        assert_eq!(first.unread_count(), 3);

        let transfer = one.begin_transfer(&[11]).unwrap();
        one.replace([]);
        events.connect_inbox(11, "Shell", &second);
        two.replace([pane(11), pane(12)]);
        drop(transfer);
        let windows = two.list_windows();
        assert_eq!(windows["windows"][0]["unread_alerts"], 1);
        assert_eq!(windows["windows"][1]["unread_alerts"], 2);
        let sessions = one.sessions_with_unread();
        assert_eq!((sessions[0].0, sessions[0].1.id, sessions[0].2), (2, 11, 2));
        second.mark_all_read();
        assert_eq!(one.sessions_with_unread()[0].2, 0);
        assert_eq!(first.unread_count(), 1);
    }

    #[tokio::test]
    async fn window_listing_keeps_utility_only_windows_and_removes_closed_windows() {
        let one = Registry::default();
        let two = one.register_window(2, None).unwrap();
        let starting = one.register_window(3, None).unwrap();
        window_control(&one);
        window_control(&two);
        one.set_window_details(
            Some("Operations"),
            Some("Terminal"),
            2,
            Some("Ctrl+Alt+F8".parse().unwrap()),
            WindowPresentation {
                mode: WindowMode::DropDown {
                    height_percent: 37,
                    auto_hide: true,
                },
                focus_mode: true,
                always_on_top: true,
            },
        );
        two.set_window_details(None, Some("Settings"), 1, None, WindowMode::Normal);
        one.replace([pane(11), pane(12)]);
        two.activate();

        let list = one.execute(Request::ListWindows, capture()).await.unwrap();
        assert_eq!(
            list,
            json!({"windows":[
                {"window_id":1,"name":"Operations","active_tab_title":"Terminal","summon_shortcut":"Ctrl+Alt+F8","tab_count":2,"pane_count":2,"active":false,"unread_alerts":0,
                 "mode":"drop_down","height_percent":37,"auto_hide":true,"minimized":false,"focus_mode":true,"always_on_top":true},
                {"window_id":2,"name":null,"active_tab_title":"Settings","tab_count":1,"pane_count":0,"active":true,"unread_alerts":0,
                 "mode":"normal","minimized":false,"focus_mode":false,"always_on_top":false},
            ]})
        );
        one.set_window_details(None, Some("Terminal"), 2, None, WindowMode::Fullscreen);
        let list = one.execute(Request::ListWindows, capture()).await.unwrap();
        let entry = &list["windows"][0];
        assert_eq!(entry["mode"], "fullscreen");
        assert_eq!(entry["always_on_top"], false);
        assert_eq!(entry["focus_mode"], false);
        assert!(entry.get("height_percent").is_none());
        assert!(entry.get("auto_hide").is_none());
        two.unregister().unwrap();
        let list = starting
            .execute(Request::ListWindows, capture())
            .await
            .unwrap();
        assert_eq!(list["windows"].as_array().unwrap().len(), 1);
        assert_eq!(list["windows"][0]["window_id"], 1);
        assert_eq!(list["windows"][0]["active"], true);
    }

    #[tokio::test]
    async fn moving_into_an_existing_window_cannot_rename_it() {
        let registry = Registry::default();
        registry.set_ui(|_| panic!("invalid move was dispatched"));
        let request = Request::MoveTab {
            pane: 1,
            window_id: Some(WindowTarget::Id(2)),
            window_name: Some(TabTitle::try_from("New".to_owned()).unwrap()),
            new_window: false,
            activate: false,
        };
        let error = registry.execute(request, capture()).await.unwrap_err();
        assert!(
            error
                .to_string()
                .contains("window_name requires a new window")
        );
    }

    #[tokio::test]
    async fn live_transfer_keeps_sender_and_waits_to_route_resize_even_if_source_closes() {
        let one = Registry::default();
        let two = one.register_window(2, None).unwrap();
        window_control(&two);
        let pane = pane(3);
        one.replace([pane.clone()]);
        let transfer = one.begin_transfer(&[3]).unwrap();
        one.replace([]);
        one.unregister().unwrap();
        assert!(two.pane(3).unwrap().input.same_channel(&pane.input));
        let (reply, mut rx) = oneshot::channel();
        two.post_pane_request(
            3,
            UiRequest::Resize {
                pane: 3,
                cols: 100,
                rows: 40,
                reply,
            },
        );
        assert!(matches!(
            rx.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ));
        two.replace([pane.clone()]);
        drop(transfer);
        assert_eq!(rx.await.unwrap().unwrap(), 2);
        assert!(two.pane(3).unwrap().input.same_channel(&pane.input));
        assert_eq!(two.listing()[0].0, 2);
    }

    #[test]
    fn source_rollback_and_abandoned_transfer_release_the_reservation() {
        let source = Registry::default();
        let pane = pane(13);
        source.replace([pane.clone()]);
        let first = source.begin_transfer(&[13]).unwrap();
        assert!(source.begin_transfer(&[13]).is_err());
        source.replace([]);
        source.replace([pane.clone()]);
        drop(first);
        assert!(source.pane(13).unwrap().input.same_channel(&pane.input));
        let abandoned = source.begin_transfer(&[13]).unwrap();
        source.unregister().unwrap();
        drop(abandoned);
        assert!(source.pane(13).is_err());
    }

    #[tokio::test]
    async fn already_queued_pane_requests_follow_a_completed_transfer() {
        let one = Registry::default();
        let two = one.register_window(2, None).unwrap();
        let (tx, mut source_ui) = mpsc::unbounded_channel();
        one.set_ui(move |request| tx.send(request).unwrap());
        window_control(&two);
        let pane = pane(5);
        one.replace([pane.clone()]);
        let (reply, received) = oneshot::channel();
        one.post_pane_request(
            5,
            UiRequest::Resize {
                pane: 5,
                cols: 90,
                rows: 31,
                reply,
            },
        );
        let queued_resize = source_ui.try_recv().unwrap();
        let (reply, closed) = oneshot::channel();
        one.post_pane_request(5, UiRequest::ClosePane { pane: 5, reply });
        let queued_close = source_ui.try_recv().unwrap();
        let (reply, split) = oneshot::channel();
        one.post_pane_request(
            5,
            UiRequest::SplitPane {
                pane: 5,
                profile: "desk".into(),
                directory: None,
                axis: crate::pane_layout::Axis::Columns,
                activate: false,
                reply,
            },
        );
        let queued_split = source_ui.try_recv().unwrap();
        let (reply, shell) = oneshot::channel();
        one.post_pane_request(
            5,
            UiRequest::OpenSshShell {
                pane: 5,
                connection_generation: 3,
                directory: Some(crate::control::SshShellDirectory::Current),
                axis: None,
                activate: false,
                reply,
            },
        );
        let queued_shell = source_ui.try_recv().unwrap();
        let (reply, selection) = oneshot::channel();
        one.post_pane_request(
            5,
            UiRequest::SelectPaneView {
                pane: 5,
                zoom: Some(true),
                reply,
            },
        );
        let queued_selection = source_ui.try_recv().unwrap();
        let (reply, layout) = oneshot::channel();
        one.post_pane_request(5, UiRequest::GetTabLayout { pane: 5, reply });
        let queued_layout = source_ui.try_recv().unwrap();
        let (reply, moved_tab) = oneshot::channel();
        one.post_pane_request(
            5,
            UiRequest::MoveTab {
                pane: 5,
                window_name: None,
                window_id: Some(3),
                activate: false,
                reply,
            },
        );
        let queued_move_tab = source_ui.try_recv().unwrap();
        let (reply, rename) = oneshot::channel();
        one.post_pane_request(
            5,
            UiRequest::RenamePane {
                pane: 5,
                name: None,
                reply,
            },
        );
        let queued_rename = source_ui.try_recv().unwrap();
        let transfer = one.begin_transfer(&[5]).unwrap();
        two.replace([pane]);
        one.replace([]);
        drop(transfer);
        assert!(one.for_this_window(queued_resize).is_none());
        assert!(one.for_this_window(queued_close).is_none());
        assert!(one.for_this_window(queued_split).is_none());
        assert!(one.for_this_window(queued_shell).is_none());
        assert!(one.for_this_window(queued_selection).is_none());
        assert!(one.for_this_window(queued_layout).is_none());
        assert!(one.for_this_window(queued_move_tab).is_none());
        assert!(one.for_this_window(queued_rename).is_none());
        assert_eq!(received.await.unwrap().unwrap(), 2);
        assert_eq!(closed.await.unwrap().unwrap(), 2);
        assert_eq!(split.await.unwrap().unwrap(), 2);
        assert_eq!(shell.await.unwrap().unwrap(), 2);
        assert_eq!(selection.await.unwrap().unwrap(), 2);
        assert_eq!(layout.await.unwrap().unwrap(), 2);
        assert_eq!(moved_tab.await.unwrap().unwrap(), 2);
        assert_eq!(rename.await.unwrap().unwrap(), 2);
    }

    #[test]
    fn arrange_panes_requires_a_known_layout_and_forbids_activation() {
        for layout in [
            "grid",
            "columns",
            "rows",
            "balance",
            "main-left",
            "main-top",
        ] {
            let value = json!({"verb":"arrange-panes","pane":5,"layout":layout});
            let request: Request = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(serde_json::to_value(request).unwrap(), value);
        }
        for bad in [
            json!({"verb":"arrange-panes","pane":5}),
            json!({"verb":"arrange-panes","layout":"grid"}),
            json!({"verb":"arrange-panes","pane":5,"layout":"diagonal"}),
            json!({"verb":"arrange-panes","pane":5,"layout":"main_left"}),
            json!({"verb":"arrange-panes","pane":5,"layout":"main-top","target_pane":42}),
            json!({"verb":"arrange-panes","pane":5,"layout":"grid","activate":true}),
        ] {
            assert!(serde_json::from_value::<Request>(bad).is_err());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn arrange_panes_follows_the_owner_and_drops_timed_out_edits() {
        let source = Registry::default();
        let target = source.register_window(2, None).unwrap();
        let (tx, mut source_ui) = mpsc::unbounded_channel();
        source.set_ui(move |request| tx.send(request).unwrap());
        let (tx, mut target_ui) = mpsc::unbounded_channel();
        target.set_ui(move |request| tx.send(request).unwrap());
        let arrange = |pane| Request::ArrangePanes {
            pane,
            layout: PaneArrangement::Balance,
        };
        for (id, message) in [(0, "pane ID must be positive"), (5, "unknown pane 5")] {
            let error = source.execute(arrange(id), capture()).await.unwrap_err();
            assert_eq!(error.to_string(), message);
        }

        let pane = pane(5);
        source.replace([pane.clone()]);
        let (reply, response) = oneshot::channel();
        source.post_pane_request(
            5,
            UiRequest::ArrangePanes {
                pane: 5,
                layout: PaneArrangement::Grid,
                reply,
            },
        );
        let queued = source_ui.try_recv().unwrap();
        let moving = source.begin_transfer(&[5]).unwrap();
        assert!(source.for_this_window(queued).is_none());
        let error = target.execute(arrange(5), capture()).await.unwrap_err();
        assert!(error.to_string().contains("arrange-panes timed out"));
        target.replace([pane]);
        source.replace([]);
        drop(moving);

        let request = target
            .for_this_window(target_ui.try_recv().unwrap())
            .unwrap();
        let UiRequest::ArrangePanes {
            pane: 5,
            layout: PaneArrangement::Grid,
            reply,
        } = request
        else {
            panic!("expected the original grid request");
        };
        reply.send(Ok(json!(2))).unwrap();
        assert_eq!(response.await.unwrap().unwrap(), 2);
        assert!(target_ui.try_recv().is_err());
        assert!(source_ui.try_recv().is_err());
    }

    #[test]
    fn applying_saved_dividers_requires_an_explicit_tab_and_never_launches_or_activates() {
        let wire = json!({"verb":"apply-workspace-layout","pane":5,"layout_revision":12,"name":"Desk","tab_index":0});
        let request: Request = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(request).unwrap(), wire);
        for field in ["pane", "layout_revision", "name", "tab_index"] {
            let mut missing = wire.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert!(
                serde_json::from_value::<Request>(missing).is_err(),
                "{field}"
            );
        }
        for field in ["activate", "skip_ssh_commands", "new_window"] {
            let mut extra = wire.clone();
            extra[field] = json!(true);
            assert!(serde_json::from_value::<Request>(extra).is_err(), "{field}");
        }
    }

    #[tokio::test]
    async fn invalid_workspace_layout_selectors_fail_before_loading_the_catalog() {
        let source = Registry::default();
        source.set_ui(|_| panic!("invalid edit reached the window"));
        for (pane, layout_revision, name, tab_index, message) in [
            (0, 9, "Desk", 0, "pane ID"),
            (2, 0, "Desk", 0, "revision"),
            (
                2,
                9,
                "Desk",
                crate::workspace::MAX_WORKSPACE_TABS,
                "tab index",
            ),
            (2, 9, " Desk", 0, "workspace name"),
        ] {
            let request = Request::ApplyWorkspaceLayout {
                pane,
                layout_revision,
                name: name.into(),
                tab_index,
            };
            let error = source.execute(request, capture()).await.unwrap_err();
            assert!(error.to_string().contains(message), "{error:#}");
        }
    }

    #[test]
    fn layout_history_requests_require_a_revision_and_cannot_activate() {
        for verb in ["undo-pane-layout", "redo-pane-layout"] {
            let value = json!({"verb":verb, "pane":5, "layout_revision":u64::MAX});
            let request: Request = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(serde_json::to_value(request).unwrap(), value);
            for bad in [
                json!({"verb":verb, "pane":5}),
                json!({"verb":verb, "layout_revision":12}),
                json!({"verb":verb, "pane":5, "layout_revision":-1}),
                json!({"verb":verb, "pane":5, "layout_revision":12, "activate":true}),
            ] {
                assert!(serde_json::from_value::<Request>(bad).is_err());
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn copy_tab_layout_requires_both_snapshots_and_expires_without_an_edit() {
        let source = Registry::default();
        let (tx, mut queue) = mpsc::unbounded_channel();
        source.set_ui(move |request| tx.send(request).unwrap());
        source.replace([pane(5), pane(9)]);
        let wire = json!({
            "verb":"copy-tab-layout", "pane":5, "layout_revision":12,
            "source_pane":9, "source_layout_revision":31
        });
        let parse = |value| serde_json::from_value::<Request>(value);
        let request = parse(wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(request).unwrap(), wire);
        for field in [
            "pane",
            "layout_revision",
            "source_pane",
            "source_layout_revision",
        ] {
            let mut invalid = wire.clone();
            invalid.as_object_mut().unwrap().remove(field);
            assert!(parse(invalid.clone()).is_err());
            invalid[field] = json!(0);
            let error = source
                .execute(parse(invalid).unwrap(), capture())
                .await
                .unwrap_err();
            assert!(error.to_string().contains("positive"), "{error:#}");
        }
        let mut invalid = wire.clone();
        invalid["activate"] = json!(true);
        assert!(parse(invalid).is_err());
        let mut same = wire.clone();
        same["source_pane"] = json!(5);
        let error = source
            .execute(parse(same).unwrap(), capture())
            .await
            .unwrap_err();
        assert!(error.to_string().contains("different tabs"));
        assert!(queue.try_recv().is_err());
        let error = source
            .execute(parse(wire).unwrap(), capture())
            .await
            .unwrap_err();
        assert!(error.to_string().contains("copy-tab-layout timed out"));
        let queued = queue.try_recv().unwrap();
        assert!(matches!(
            &queued,
            UiRequest::CopyTabLayout {
                pane: 5,
                layout_revision: 12,
                source_pane: 9,
                source_layout_revision: 31,
                ..
            }
        ));
        assert!(source.for_this_window(queued).is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn layout_history_validates_then_follows_the_pane_without_replaying_expired_edits() {
        for (verb, expected) in [
            ("undo-pane-layout", LayoutDirection::Undo),
            ("redo-pane-layout", LayoutDirection::Redo),
        ] {
            let request = |pane: u64, revision: u64| {
                serde_json::from_value::<Request>(
                    json!({"verb":verb, "pane":pane, "layout_revision":revision}),
                )
                .unwrap()
            };
            let source = Registry::default();
            let target = source.register_window(2, None).unwrap();
            let (tx, mut queue) = mpsc::unbounded_channel();
            source.set_ui(move |request| tx.send(request).unwrap());
            for (pane, revision, message) in [
                (0, 12, "pane ID must be positive"),
                (5, 0, "layout revision must be positive"),
                (5, 12, "unknown pane 5"),
            ] {
                let error = source
                    .execute(request(pane, revision), capture())
                    .await
                    .unwrap_err();
                assert_eq!(error.to_string(), message);
            }
            let pane = pane(5);
            source.replace([pane.clone()]);
            let error = source.execute(request(5, 11), capture()).await.unwrap_err();
            assert!(error.to_string().contains(&format!("{verb} timed out")));
            assert!(source.for_this_window(queue.try_recv().unwrap()).is_none());

            let moving = source.begin_transfer(&[5]).unwrap();
            let error = source.execute(request(5, 12), capture()).await.unwrap_err();
            assert!(error.to_string().contains("get-tab-layout"));
            target.set_ui(move |request| {
                let UiRequest::RestorePaneLayout {
                    pane: 5,
                    layout_revision: 13,
                    direction,
                    reply,
                } = request
                else {
                    panic!("expected only the current layout revision");
                };
                assert_eq!(direction, expected);
                reply.send(Ok(json!({"layout_revision":14}))).unwrap();
            });
            target.replace([pane]);
            source.replace([]);
            drop(moving);
            let result = source.execute(request(5, 13), capture()).await.unwrap();
            assert_eq!(result, json!({"layout_revision":14}));
            assert!(queue.try_recv().is_err());
        }
    }

    #[tokio::test]
    async fn sftp_cancellation_follows_the_pane_and_ignores_abandoned_replies() {
        let source = Registry::default();
        let target = source.register_window(2, None).unwrap();
        let (tx, mut source_ui) = mpsc::unbounded_channel();
        source.set_ui(move |request| tx.send(request).unwrap());
        let (tx, mut target_ui) = mpsc::unbounded_channel();
        target.set_ui(move |request| tx.send(request).unwrap());
        let pane = pane(5);
        source.replace([pane.clone()]);
        let id = crate::sftp::TransferId {
            pane: 5,
            generation: 2,
            serial: 7,
        };
        let cancel = |reply| UiRequest::CancelSftpTransfer {
            transfer_id: id,
            reply,
        };
        let (reply, response) = oneshot::channel();
        source.post_pane_request(5, cancel(reply));
        let queued = source_ui.try_recv().unwrap();
        let moving = source.begin_transfer(&[5]).unwrap();
        assert!(source.for_this_window(queued).is_none());
        let (reply, abandoned) = oneshot::channel();
        source.post_pane_request(5, cancel(reply));
        drop(abandoned);
        target.replace([pane]);
        source.replace([]);
        drop(moving);
        let request = target
            .for_this_window(target_ui.try_recv().unwrap())
            .unwrap();
        let UiRequest::CancelSftpTransfer { transfer_id, reply } = request else {
            panic!("expected cancellation");
        };
        assert_eq!(transfer_id, id);
        reply.send(Ok(json!("cancelling"))).unwrap();
        assert_eq!(response.await.unwrap().unwrap(), "cancelling");
        assert!(target_ui.try_recv().is_err());
    }

    #[tokio::test]
    async fn waiting_for_a_transfer_distinguishes_pane_closure_from_a_recorded_result() {
        use crate::events::Events;
        use crate::sftp::{TransferId, TransferOutcome};
        for finished in [false, true] {
            let registry = Registry::default();
            let (input, mut commands) = mpsc::unbounded_channel();
            registry.replace([Pane { input, ..pane(7) }]);
            let id = TransferId {
                pane: 7,
                generation: 1,
                serial: 1,
            };
            let journal = Events::default();
            journal.sftp_transfer_started(id);
            let waiting = tokio::spawn(async move {
                registry
                    .execute(
                        Request::WaitSftpTransfer {
                            transfer_id: id,
                            timeout_seconds: 10,
                        },
                        capture(),
                    )
                    .await
            });
            let Some(crate::session::Command::Events(reply)) = commands.recv().await else {
                panic!("expected the wait to obtain the pane journal");
            };
            if finished {
                journal.sftp_transfer_finished(
                    id,
                    TransferOutcome::Completed,
                    "done",
                    None,
                    None,
                    false,
                );
            }
            reply.send(journal).unwrap();
            drop(commands);
            let response = waiting.await.unwrap();
            if finished {
                assert_eq!(response.unwrap()["transfer"]["outcome"], "completed");
            } else {
                assert!(
                    response
                        .unwrap_err()
                        .to_string()
                        .contains("Pane closed before")
                );
            }
        }
    }

    #[tokio::test]
    async fn sftp_listing_uses_the_current_owners_across_windows() {
        use crate::control::SftpTransferStatus;
        use crate::sftp::{TransferId, TransferOperation, TransferPhase};
        let one = Registry::default();
        let two = one.register_window(2, None).unwrap();
        one.replace([pane(7)]);
        two.replace([pane(9)]);
        for window in [&one, &two] {
            let window_id = window.window_id();
            window.set_ui(move |request| {
                let UiRequest::ListSftpTransfers { pane, reply } = request else {
                    panic!("expected a transfer listing");
                };
                // Each sample can contain a duplicate when a pane moves.
                let rows = [7, 9]
                    .into_iter()
                    .filter(|id| pane.is_none_or(|pane| pane == *id))
                    .map(|id| SftpTransferStatus {
                        transfer_id: TransferId {
                            pane: id,
                            generation: 1,
                            serial: 2,
                        },
                        pane: id,
                        window_id,
                        tab_id: id + 10,
                        label: "fixture".into(),
                        operation: TransferOperation::DownloadFile,
                        state: TransferPhase::Running,
                        remote: None,
                        progress: None,
                        batch: None,
                    })
                    .collect();
                reply.send(Ok(rows)).unwrap();
            });
        }
        let all = one
            .execute(Request::ListSftpTransfers { pane: None }, capture())
            .await
            .unwrap();
        let rows = all["transfers"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["window_id"], one.window_id());
        assert_eq!(rows[1]["window_id"], two.window_id());
        let filtered = one
            .execute(Request::ListSftpTransfers { pane: Some(9) }, capture())
            .await
            .unwrap();
        assert_eq!(filtered["transfers"].as_array().unwrap().len(), 1);
        assert_eq!(filtered["transfers"][0]["transfer_id"], "9:1:2");
    }

    #[test]
    fn native_window_tags_bind_distinct_handles_and_clear_on_unregister() {
        struct Hidden(HWND);
        impl Hidden {
            fn new() -> Self {
                Self(unsafe {
                    CreateWindowExW(
                        WINDOW_EX_STYLE::default(),
                        w!("STATIC"),
                        w!("w11term registry test"),
                        WS_POPUP,
                        0,
                        0,
                        1,
                        1,
                        None,
                        None,
                        None,
                        None,
                    )
                    .unwrap()
                })
            }
        }
        impl Drop for Hidden {
            fn drop(&mut self) {
                unsafe {
                    let _ = DestroyWindow(self.0);
                }
            }
        }
        let (first, second) = (Hidden::new(), Hidden::new());
        let one = Registry::default();
        let two = one.register_window(2, None).unwrap();
        let a = first.0.0 as usize;
        let b = second.0.0 as usize;
        one.set_hwnd(a).unwrap();
        two.set_hwnd(b).unwrap();
        assert!(native_window_matches(a, 1) && native_window_matches(b, 2));
        assert!(!native_window_matches(a, 2) && !native_window_matches(b, 1));
        assert!(two.set_hwnd(a).is_err());
        one.unregister().unwrap();
        assert!(!native_window_matches(a, 1) && native_window_matches(b, 2));
        two.set_hwnd(0).unwrap();
        assert!(!native_window_matches(b, 2));
    }
}
