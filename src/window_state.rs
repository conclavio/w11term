//! Native window placement, temporary layouts and topmost state.
mod auto_hide;
mod presentation;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io::Write};
use windows::Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*};
/// A requested cell box is best-effort: displays can clamp native geometry.
#[derive(Default)]
pub struct RequestedGrid {
    target: std::cell::Cell<Option<(usize, usize)>>,
    pane: std::cell::Cell<Option<w11term::tabs::TabId>>,
    attempts: std::cell::Cell<u8>,
    last_measurement: std::cell::Cell<Option<GridMeasurement>>,
    epoch: std::cell::Cell<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct GridMeasurement {
    cells: (usize, usize),
    pixels: (u32, u32, u32),
}

#[derive(Debug, PartialEq, Eq)]
pub enum GridCorrection {
    Publish,
    Wait,
    Resize {
        cols: usize,
        rows: usize,
        first: bool,
    },
}

pub fn client_extent(hwnd: HWND, scale: f32) -> Option<(f64, f64)> {
    let mut rect = RECT::default();
    unsafe { GetClientRect(hwnd, &mut rect) }.ok()?;
    let scale = f64::from(scale);
    Some((
        f64::from(rect.right - rect.left) / scale,
        f64::from(rect.bottom - rect.top) / scale,
    ))
}

pub fn valid_client_extent((width, height): (f64, f64)) -> bool {
    width.is_finite() && width > 0.0 && height.is_finite() && height > 0.0
}

pub fn corrected_client_extent(
    current: (f64, f64),
    client: (f64, f64),
    scale: f32,
    delta: (f64, f64),
    first: bool,
) -> Option<(f64, f64)> {
    if !valid_client_extent(client) {
        return None;
    }
    let estimate = (client.0 + delta.0, client.1 + delta.1);
    // WinUI rounds each ResizeClient dimension to a device pixel. Fractional
    // DPI can produce a different DIP estimate that repeats the last native
    // request. In that case no new viewport measurement would arrive.
    let pixels = |v: f64| (v * f64::from(scale)).round();
    let same_request =
        pixels(estimate.0) == pixels(current.0) && pixels(estimate.1) == pixels(current.1);
    let corrected = if first && !same_request {
        estimate
    } else {
        (current.0 + delta.0, current.1 + delta.1)
    };
    valid_client_extent(corrected).then_some(corrected)
}

impl RequestedGrid {
    pub fn new(target: Option<(usize, usize)>) -> Self {
        let value = Self::default();
        value.set(target);
        value
    }
    pub fn get(&self) -> Option<(usize, usize)> {
        self.target.get()
    }
    pub fn set(&self, target: Option<(usize, usize)>) {
        self.target.set(target);
        self.pane.set(None);
        self.attempts.set(0);
        self.last_measurement.set(None);
        self.epoch.set(self.epoch.get().wrapping_add(1));
    }
    pub fn epoch(&self) -> u64 {
        self.epoch.get()
    }
    pub fn set_for_pane(&self, pane: w11term::tabs::TabId, target: (usize, usize)) -> u64 {
        self.set(Some(target));
        self.pane.set(Some(pane));
        self.epoch()
    }
    pub fn pane(&self) -> Option<w11term::tabs::TabId> {
        self.pane.get()
    }
    // Only an explicit control request targets the current, partially
    // covered viewport. Launch and profile dimensions are for a full pane.
    pub fn can_correct(&self, with_drawer: bool) -> bool {
        self.get().is_some() && (!with_drawer || self.pane().is_some())
    }
    pub fn prepare_activation(&self, active: Option<w11term::tabs::TabId>, switched_tabs: bool) {
        // A completed control resize keeps its owner to guard against a late
        // startup restore. Drop that guard when leaving the pane. An unowned
        // launch or profile correction belongs to the previous tab as well.
        let stale = match self.pane() {
            Some(owner) => Some(owner) != active,
            None => switched_tabs && self.get().is_some(),
        };
        if stale {
            self.set(None);
        }
    }
    pub fn expire(&self, epoch: u64) -> bool {
        self.epoch() == epoch && self.target.take().is_some()
    }
    /// A saved placement can already match the first ResizeClient request
    /// (including custom title bar padding). With no size change WinUI need
    /// not measure again. Allow one fresh paint to use the second correction.
    pub fn retry_unchanged_viewport(&self, epoch: u64) -> bool {
        self.epoch() == epoch
            && self.get().is_some()
            && self.attempts.get() == 1
            && self.last_measurement.take().is_some()
    }
    pub fn correction(&self, measured: (usize, usize), pixels: (u32, u32, u32)) -> GridCorrection {
        let Some((cols, rows)) = self.get() else {
            return GridCorrection::Publish;
        };
        if (cols, rows) == measured {
            self.target.set(None);
            return GridCorrection::Publish;
        }
        // A caret blink or an SSH frame can redraw the same surface before WinUI
        // has applied the queued window size. Wait for a different measurement.
        let measurement = GridMeasurement {
            cells: measured,
            pixels,
        };
        if self.last_measurement.get() == Some(measurement) {
            return GridCorrection::Wait;
        }
        let attempts = self.attempts.get();
        if attempts >= 2 {
            self.target.set(None);
            return GridCorrection::Publish;
        }
        self.last_measurement.set(Some(measurement));
        self.attempts.set(attempts + 1);
        GridCorrection::Resize {
            cols,
            rows,
            first: attempts == 0,
        }
    }
}
fn fit_axis(position: i32, size: i32, start: i32, end: i32, minimum: i32) -> (i32, i32) {
    let available = end.saturating_sub(start).max(1);
    let size = size.clamp(minimum.min(available), available);
    (
        position.clamp(start, end.saturating_sub(size).max(start)),
        size,
    )
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Placement {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub maximized: bool,
    #[serde(default)]
    pub cols: Option<usize>,
    #[serde(default)]
    pub rows: Option<usize>,
}
#[derive(Default)]
pub struct Windows {
    scope: crate::input::WindowScope,
    pub profiles: BTreeMap<String, Placement>,
    saved_profiles: BTreeMap<String, Placement>,
    pub grid: Option<(usize, usize)>,
    temporary: Option<presentation::Temporary>,
    drop_down_height: w11term::options::DropDownHeight,
    pub auto_hide: auto_hide::AutoHide,
    focus_mode: bool,
    drawer_visible: bool,
}

fn is_topmost(hwnd: HWND) -> bool {
    (unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } & WS_EX_TOPMOST.0 as isize) != 0
}

impl Windows {
    pub fn load() -> Self {
        let profiles: BTreeMap<String, Placement> = crate::w11term_data_path()
            .and_then(|p| std::fs::read(p.join("windows.json")).map_err(Into::into))
            .and_then(|b| serde_json::from_slice(&b).map_err(Into::into))
            .unwrap_or_default();
        Self {
            scope: crate::input::WindowScope::current(),
            saved_profiles: profiles.clone(),
            profiles,
            temporary: None,
            drop_down_height: Default::default(),
            auto_hide: Default::default(),
            focus_mode: false,
            drawer_visible: false,
            grid: None,
        }
    }
    pub fn focus_mode(&self) -> bool {
        self.focus_mode
    }
    pub fn toggle_focus_mode(&mut self) {
        self.focus_mode = !self.focus_mode;
        self.grid = None;
    }
    pub fn set_drawer_visible(&mut self, visible: bool, request: &RequestedGrid) {
        self.drawer_visible = visible;
        // A resized window with a drawer has neither the previous full
        // grid nor the narrow grid for its next launch. Keep native bounds.
        if visible {
            self.grid = None;
            if request.get().is_some() && request.pane().is_none() {
                // Invalidate any Geometry message already queued by the full pane.
                request.set(None);
            }
        }
    }
    pub fn observe_grid(&mut self, grid: Option<(usize, usize)>) {
        if !self.focus_mode && !self.drawer_visible && !self.fixed_layout() {
            self.grid = grid;
        }
    }
    pub fn restore_grid(&mut self, name: &str) -> Option<(usize, usize)> {
        let placement = self.profiles.get(name)?;
        let (cols, rows) = placement.cols.zip(placement.rows)?;
        if self.focus_mode
            || self.drawer_visible
            || !(1..=1000).contains(&cols)
            || !(1..=500).contains(&rows)
        {
            return None;
        }
        // Switching again before the first paint must save this profile's
        // requested cells, not the grid of the previously visible pane.
        self.grid = Some((cols, rows));
        self.grid
    }
    pub fn always_on_top(&self) -> Option<bool> {
        self.scope.hwnd().map(is_topmost)
    }
    pub fn toggle_always_on_top(&self) -> Result<()> {
        self.set_always_on_top(!self.always_on_top().context("Window is not ready")?)
    }
    pub fn set_always_on_top(&self, enabled: bool) -> Result<()> {
        let hwnd = self.scope.hwnd().context("Window is not ready")?;
        let order = if enabled {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        unsafe {
            SetWindowPos(
                hwnd,
                Some(order),
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER,
            )?;
        }
        Ok(())
    }
    pub fn remember(&mut self, name: &str) -> Result<()> {
        // Entering drop-down mode saves the outgoing profile. Tabs visited
        // while docked must retain their own normal placement and grid.
        if self.using_drop_down() {
            return Ok(());
        }
        let hwnd = self.scope.hwnd().context("window is not ready")?;
        let grid = self
            .temporary
            .as_ref()
            .map_or(self.grid, |saved| saved.grid);
        let placement = if let Some(saved) = &self.temporary {
            saved.placement
        } else {
            let mut placement = WINDOWPLACEMENT {
                length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            unsafe {
                GetWindowPlacement(hwnd, &mut placement)?;
            }
            placement
        };
        let r = placement.rcNormalPosition;
        self.profiles.insert(
            name.into(),
            Placement {
                x: r.left,
                y: r.top,
                width: r.right - r.left,
                height: r.bottom - r.top,
                maximized: placement.showCmd == SW_SHOWMAXIMIZED.0 as u32,
                cols: grid.map(|g| g.0),
                rows: grid.map(|g| g.1),
            },
        );
        let dir = crate::w11term_data_path()?;
        std::fs::create_dir_all(&dir)?;
        self.save_placements(&dir, name)
    }
    fn save_placements(&mut self, dir: &std::path::Path, current: &str) -> Result<()> {
        // Tab switches run on the UI thread. Only wait on transient sharing
        // conflicts and keep each of the three retries short.
        self.save_placements_waiting(dir, current, |delay| {
            std::thread::sleep(delay.min(std::time::Duration::from_millis(2)))
        })
    }
    fn save_placements_waiting(
        &mut self,
        dir: &std::path::Path,
        current: &str,
        wait: impl FnMut(std::time::Duration),
    ) -> Result<()> {
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("windows.lock"))?;
        lock.try_lock()
            .context("Another window is saving its placement")?;
        let path = dir.join("windows.json");
        let mut latest: BTreeMap<String, Placement> = match std::fs::read(&path) {
            Ok(bytes) => {
                serde_json::from_slice(&bytes).unwrap_or_else(|_| self.saved_profiles.clone())
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(error) => return Err(error.into()),
        };
        // Apply this window's profile renames and newly measured placement to
        // the latest map. A sibling window may have saved other profiles.
        for removed in self
            .saved_profiles
            .keys()
            .filter(|key| !self.profiles.contains_key(*key))
        {
            latest.remove(removed);
        }
        for (name, placement) in &self.profiles {
            if name == current || self.saved_profiles.get(name) != Some(placement) {
                latest.insert(name.clone(), placement.clone());
            }
        }
        let mut f = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer_pretty(&mut f, &latest)?;
        f.write_all(b"\n")?;
        f.as_file().sync_all()?;
        w11term::persist_stored_json(f, &path, "window placement", || Ok(()), wait)?;
        self.saved_profiles = latest.clone();
        self.profiles = latest;
        Ok(())
    }
    /// Apply the profile's saved placement; `false` means the window was left alone.
    pub fn restore(&self, name: &str) -> Result<bool> {
        if self.fixed_layout() {
            return Ok(false);
        }
        let Some(p) = self.profiles.get(name) else {
            return Ok(false);
        };
        let hwnd = self.scope.hwnd().context("window is not ready")?;
        unsafe {
            // A delayed startup restore can arrive after the user minimizes the
            // window. SW_SHOWNOACTIVATE would bring it back onto the desktop.
            if IsIconic(hwnd).as_bool() || IsZoomed(hwnd).as_bool() {
                return Ok(false);
            }
            let desired = RECT {
                left: p.x,
                top: p.y,
                right: p.x.saturating_add(p.width),
                bottom: p.y.saturating_add(p.height),
            };
            let monitor = MonitorFromRect(&desired, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            GetMonitorInfoW(monitor, &mut info).ok()?;
            let work = info.rcWork;
            let (x, width) = fit_axis(p.x, p.width, work.left, work.right, 320);
            let (y, height) = fit_axis(p.y, p.height, work.top, work.bottom, 240);
            let placement = WINDOWPLACEMENT {
                length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                showCmd: SW_SHOWNOACTIVATE.0 as u32,
                rcNormalPosition: RECT {
                    left: x,
                    top: y,
                    right: x + width,
                    bottom: y + height,
                },
                ..Default::default()
            };
            // Restore size/position without activating the application.
            SetWindowPlacement(hwnd, &placement)?;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_mode_waits_for_a_normal_viewport_before_saving_grid_cells() {
        let mut window = Windows::default();
        window.observe_grid(Some((124, 32)));
        window.toggle_focus_mode();
        assert!(window.focus_mode());
        window.observe_grid(Some((124, 33)));
        assert_eq!(window.grid, None);

        window.toggle_focus_mode();
        assert!(!window.focus_mode());
        assert_eq!(window.grid, None);
        window.observe_grid(Some((124, 32)));
        assert_eq!(window.grid, Some((124, 32)));
    }

    #[test]
    fn temporary_drawers_discard_stale_grids_until_the_full_terminal_is_measured() {
        let mut window = Windows::default();
        let request = RequestedGrid::new(Some((140, 40)));
        let epoch = request.epoch();
        assert!(request.can_correct(false));
        assert!(!request.can_correct(true));
        window.observe_grid(Some((140, 40)));
        window.set_drawer_visible(true, &request);
        assert_ne!(request.epoch(), epoch);
        assert_eq!(request.get(), None);
        assert_eq!(
            request.correction((88, 44), (880, 880, 96)),
            GridCorrection::Publish
        );
        assert_eq!(window.grid, None);
        window.observe_grid(Some((88, 44)));
        assert_eq!(window.grid, None);
        window.set_drawer_visible(false, &request);
        assert!(!request.can_correct(false));
        assert_eq!(window.grid, None);
        window.observe_grid(Some((160, 44)));
        assert_eq!(window.grid, Some((160, 44)));
    }

    #[test]
    fn explicit_control_resize_still_targets_the_drawer_viewport() {
        let mut window = Windows::default();
        let request = RequestedGrid::default();
        let epoch = request.set_for_pane(5, (90, 30));
        window.set_drawer_visible(true, &request);
        assert_eq!(request.epoch(), epoch);
        assert!(request.can_correct(true));
        assert_eq!(
            request.correction((82, 30), (820, 600, 96)),
            GridCorrection::Resize {
                cols: 90,
                rows: 30,
                first: true
            }
        );
        assert_eq!(
            request.correction((90, 30), (900, 600, 96)),
            GridCorrection::Publish
        );
        assert!(!request.can_correct(true));
        assert_eq!(request.pane(), Some(5));
        assert_eq!(window.grid, None);
    }

    #[test]
    fn grid_correction_rejects_minimized_and_invalid_extents() {
        let current = (1100.0, 780.0);
        let delta = (20.0, -30.0);
        assert_eq!(
            corrected_client_extent(current, (0.0, 0.0), 1.0, delta, true),
            None
        );
        assert_eq!(
            corrected_client_extent(current, (1090.0, 29.0), 1.0, delta, true),
            None
        );
        assert_eq!(
            corrected_client_extent(current, (f64::NAN, 700.0), 1.0, delta, false),
            None
        );
        assert_eq!(
            corrected_client_extent(current, (1090.0, 800.0), 1.0, delta, true),
            Some((1110.0, 770.0))
        );
        assert_eq!(
            corrected_client_extent(current, (1090.0, 800.0), 1.0, delta, false),
            Some((1120.0, 750.0))
        );
    }
    #[test]
    fn repeated_native_size_corrects_the_caption_offset_at_fractional_dpi() {
        let current = (918.75, 537.25);
        let client = (918.8, 567.33);
        let delta = (0.0, -30.0);
        assert_eq!(
            corrected_client_extent(current, client, 1.5, delta, true),
            Some((918.75, 507.25))
        );
        assert_eq!(
            corrected_client_extent(current, (919.6, 567.25), 1.5, delta, true),
            Some((919.6, 537.25))
        );
    }

    #[test]
    fn temporary_reader_does_not_lose_the_full_window_when_leaving_health() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("windows.json");
        let mut windows = Windows::default();
        windows.profiles.insert(
            "ssh".into(),
            Placement {
                x: 32,
                y: 40,
                width: 880,
                height: 560,
                maximized: false,
                cols: Some(86),
                rows: Some(22),
            },
        );
        windows.save_placements(dir.path(), "ssh").unwrap();
        let mut reader = Some(
            std::fs::OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ.0)
                .open(&path)
                .unwrap(),
        );
        let current = windows.profiles.get_mut("ssh").unwrap();
        current.width = 920;
        current.cols = None;
        current.rows = None;
        let mut waits = 0;
        windows
            .save_placements_waiting(dir.path(), "ssh", |_| {
                waits += 1;
                let old: BTreeMap<String, Placement> =
                    serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
                assert_eq!(old["ssh"].cols, Some(86));
                drop(reader.take());
            })
            .unwrap();
        assert_eq!(waits, 1);
        let saved: BTreeMap<String, Placement> =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(saved["ssh"].width, 920);
        assert_eq!((saved["ssh"].cols, saved["ssh"].rows), (None, None));
        assert_eq!(windows.saved_profiles["ssh"].width, 920);
    }

    #[test]
    fn saving_after_a_sibling_preserves_its_placements_and_profile_renames() {
        let dir = tempfile::tempdir().unwrap();
        let initial = Placement {
            x: 0,
            y: 0,
            width: 600,
            height: 400,
            maximized: false,
            cols: None,
            rows: None,
        };
        let mut first = Windows::default();
        first.profiles.insert("old".into(), initial.clone());
        first.save_placements(dir.path(), "old").unwrap();
        let mut second = Windows {
            profiles: first.profiles.clone(),
            saved_profiles: first.saved_profiles.clone(),
            ..Default::default()
        };
        first.profiles.remove("old");
        first.profiles.insert("renamed".into(), initial.clone());
        first.save_placements(dir.path(), "renamed").unwrap();
        second.profiles.insert("other".into(), initial);
        second.save_placements(dir.path(), "other").unwrap();
        assert_eq!(
            second
                .profiles
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["other", "renamed"]
        );
    }
    #[test]
    fn geometry_converges_or_falls_back_and_new_requests_reset_budget() {
        let request = RequestedGrid::new(Some((170, 48)));
        let first_viewport = (800, 480, 96);
        let next_viewport = (1000, 600, 96);
        let initial_epoch = request.epoch();
        assert_eq!(
            request.correction((80, 24), first_viewport),
            GridCorrection::Resize {
                cols: 170,
                rows: 48,
                first: true
            }
        );
        assert_eq!(
            request.correction((100, 30), next_viewport),
            GridCorrection::Resize {
                cols: 170,
                rows: 48,
                first: false
            }
        );
        assert_eq!(
            request.correction((100, 30), next_viewport),
            GridCorrection::Wait
        );
        assert_eq!(
            request.correction((105, 30), (1050, 600, 96)),
            GridCorrection::Publish
        );
        assert_eq!(request.get(), None);
        assert_eq!(request.epoch(), initial_epoch);
        let epoch = request.set_for_pane(8, (80, 24));
        assert_eq!(request.pane(), Some(8));
        assert!(!request.expire(initial_epoch));
        assert_eq!(
            request.correction((80, 24), first_viewport),
            GridCorrection::Publish
        );
        assert_eq!(request.get(), None);
        assert_eq!(request.epoch(), epoch);
        request.set(Some((170, 48)));
        assert_eq!(request.pane(), None);
        assert!(matches!(
            request.correction((80, 24), first_viewport),
            GridCorrection::Resize { first: true, .. }
        ));
        request.set(None); // user resizing cancels the pending request
        assert_eq!(
            request.correction((90, 25), (900, 500, 96)),
            GridCorrection::Publish
        );
    }

    #[test]
    fn tab_switch_retires_old_grid_work_but_preserves_an_explicit_open() {
        let grid = RequestedGrid::new(Some((79, 21)));
        grid.prepare_activation(Some(1), false);
        assert_eq!(grid.get(), Some((79, 21)));
        let launch = grid.epoch();
        grid.prepare_activation(Some(2), true);
        assert_eq!(grid.get(), None);
        assert_ne!(grid.epoch(), launch);

        let resize = grid.set_for_pane(2, (86, 22));
        assert_eq!(
            grid.correction((86, 22), (860, 440, 96)),
            GridCorrection::Publish
        );
        grid.prepare_activation(Some(2), false);
        assert_eq!(grid.pane(), Some(2));
        grid.prepare_activation(Some(1), true);
        assert_eq!(grid.pane(), None);
        assert_ne!(grid.epoch(), resize);

        let explicit = grid.set_for_pane(3, (92, 24));
        grid.prepare_activation(Some(3), true);
        assert_eq!(grid.get(), Some((92, 24)));
        assert_eq!(grid.epoch(), explicit);
        assert!(!grid.expire(resize));
        grid.prepare_activation(Some(4), false);
        assert_eq!(grid.get(), None);
        assert_eq!(grid.pane(), None);
    }

    #[test]
    fn a_rapid_switch_before_first_paint_never_borrows_the_previous_profile_grid() {
        let mut windows = Windows::default();
        windows.profiles.insert(
            "ssh".into(),
            Placement {
                x: 30,
                y: 40,
                width: 905,
                height: 534,
                maximized: false,
                cols: Some(86),
                rows: Some(22),
            },
        );
        windows.observe_grid(Some((92, 24)));
        assert_eq!(windows.restore_grid("ssh"), Some((86, 22)));
        assert_eq!(windows.grid, Some((86, 22)));
        let request = RequestedGrid::new(windows.grid);
        windows.set_drawer_visible(true, &request);
        assert_eq!(windows.restore_grid("ssh"), None);
        assert_eq!(windows.grid, None);
        windows.set_drawer_visible(false, &request);
        assert_eq!(windows.restore_grid("ssh"), Some((86, 22)));
        windows.toggle_focus_mode();
        assert_eq!(windows.restore_grid("ssh"), None);
        assert_eq!(windows.grid, None);
        windows.toggle_focus_mode();
        windows.profiles.get_mut("ssh").unwrap().rows = Some(0);
        assert_eq!(windows.restore_grid("ssh"), None);
        assert_eq!(windows.grid, None);
    }

    #[test]
    fn a_restored_window_stuck_at_the_caption_offset_gets_one_bounded_remeasurement() {
        let request = RequestedGrid::new(Some((89, 23)));
        let epoch = request.epoch();
        let measured = (89, 25);
        let viewport = (919, 519, 96);
        assert!(matches!(
            request.correction(measured, viewport),
            GridCorrection::Resize { first: true, .. }
        ));
        assert_eq!(request.correction(measured, viewport), GridCorrection::Wait);
        assert!(request.retry_unchanged_viewport(epoch));
        assert!(!request.retry_unchanged_viewport(epoch));
        assert_eq!(
            request.correction(measured, viewport),
            GridCorrection::Resize {
                cols: 89,
                rows: 23,
                first: false
            }
        );
        assert!(!request.retry_unchanged_viewport(epoch));
        assert_eq!(
            request.correction((89, 23), (919, 489, 96)),
            GridCorrection::Publish
        );
        assert!(!request.retry_unchanged_viewport(epoch));

        let replacement = request.set_for_pane(5, (86, 22));
        assert!(matches!(
            request.correction(measured, viewport),
            GridCorrection::Resize { first: true, .. }
        ));
        assert!(!request.retry_unchanged_viewport(epoch));
        assert_eq!(request.correction(measured, viewport), GridCorrection::Wait);
        assert!(request.retry_unchanged_viewport(replacement));
        assert!(request.expire(replacement));
        assert!(!request.retry_unchanged_viewport(replacement));
    }

    #[test]
    fn repeating_a_paint_before_the_window_resizes_keeps_the_target_pending() {
        let request = RequestedGrid::default();
        let epoch = request.set_for_pane(7, (64, 18));
        let old_viewport = (656, 395, 96);
        assert_eq!(
            request.correction((64, 19), old_viewport),
            GridCorrection::Resize {
                cols: 64,
                rows: 18,
                first: true
            }
        );
        for _ in 0..4 {
            assert_eq!(
                request.correction((64, 19), old_viewport),
                GridCorrection::Wait
            );
            assert_eq!(request.get(), Some((64, 18)));
            assert_eq!(request.epoch(), epoch);
        }
        assert_eq!(
            request.correction((64, 18), (660, 380, 96)),
            GridCorrection::Publish
        );
        assert_eq!(request.get(), None);
    }
    #[test]
    fn placement_fits_tiny_negative_and_normal_work_areas() {
        assert_eq!(fit_axis(999, 640, 0, 200, 320), (0, 200));
        assert_eq!(fit_axis(-9999, 400, -1920, -640, 320), (-1920, 400));
        assert_eq!(fit_axis(800, 400, 0, 1000, 320), (600, 400));
    }
}
