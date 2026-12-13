//! Fullscreen and drop-down share one snapshot of the ordinary window.
//! WINDOWPLACEMENT uses workspace coordinates. Only the monitor rectangles
//! (in screen coordinates) go to SetWindowPos.
use super::*;
use w11term::options::DropDownHeight;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    DropDown,
    Fullscreen { return_to_drop_down: bool },
}

impl Mode {
    fn toggle_fullscreen(current: Option<Self>) -> Option<Self> {
        match current {
            Some(Self::Fullscreen {
                return_to_drop_down,
            }) => return_to_drop_down.then_some(Self::DropDown),
            _ => Some(Self::Fullscreen {
                return_to_drop_down: current.is_some(),
            }),
        }
    }

    fn bounds(self, monitor: &MONITORINFO, height: DropDownHeight) -> RECT {
        match self {
            Self::Fullscreen { .. } => monitor.rcMonitor,
            Self::DropDown => {
                let work = monitor.rcWork;
                let available = i64::from(work.bottom) - i64::from(work.top);
                let pixels = (available * i64::from(height.percent()) / 100).max(1);
                RECT {
                    bottom: (i64::from(work.top) + pixels) as i32,
                    ..work
                }
            }
        }
    }

    fn style(self, normal: isize) -> isize {
        let remove = match self {
            Self::Fullscreen { .. } => WS_OVERLAPPEDWINDOW,
            // Keep the custom caption and Minimize available without a hotkey.
            Self::DropDown => WS_THICKFRAME | WS_MAXIMIZEBOX,
        };
        normal & !((remove | WS_MAXIMIZE | WS_MINIMIZE).0 as isize)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Temporary {
    mode: Mode,
    pub(super) placement: WINDOWPLACEMENT,
    pub(super) grid: Option<(usize, usize)>,
    style: isize,
}

fn monitor_info(hwnd: HWND) -> Result<MONITORINFO> {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &mut info).ok()?;
    }
    Ok(info)
}

fn position(hwnd: HWND, bounds: RECT, flags: SET_WINDOW_POS_FLAGS) -> Result<()> {
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            bounds.left,
            bounds.top,
            bounds.right - bounds.left,
            bounds.bottom - bounds.top,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | flags,
        )?;
    }
    Ok(())
}

impl Temporary {
    fn capture(hwnd: HWND, mode: Mode, grid: Option<(usize, usize)>) -> Result<Self> {
        let mut placement = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        unsafe {
            GetWindowPlacement(hwnd, &mut placement)?;
            Ok(Self {
                mode,
                placement,
                grid,
                style: GetWindowLongPtrW(hwnd, GWL_STYLE),
            })
        }
    }

    fn restore(self, hwnd: HWND) -> Result<()> {
        unsafe {
            // Let SetWindowPlacement reapply maximization after restoring the frame.
            SetWindowLongPtrW(hwnd, GWL_STYLE, self.style & !(WS_MAXIMIZE.0 as isize));
            SetWindowPlacement(hwnd, &self.placement)?;
        }
        position(
            hwnd,
            RECT::default(),
            SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED,
        )
    }

    fn apply(self, hwnd: HWND, height: DropDownHeight) -> Result<()> {
        let bounds = self.mode.bounds(&monitor_info(hwnd)?, height);
        unsafe {
            if IsZoomed(hwnd).as_bool() {
                let mut normal = self.placement;
                normal.showCmd = SW_SHOWNOACTIVATE.0 as u32;
                SetWindowPlacement(hwnd, &normal)?;
            }
            SetWindowLongPtrW(hwnd, GWL_STYLE, self.mode.style(self.style));
        }
        position(hwnd, bounds, SWP_FRAMECHANGED)
    }
}

impl Windows {
    pub fn fixed_layout(&self) -> bool {
        self.temporary.is_some()
    }

    pub fn fullscreen(&self) -> bool {
        self.temporary
            .is_some_and(|saved| matches!(saved.mode, Mode::Fullscreen { .. }))
    }

    pub fn drop_down(&self) -> bool {
        self.temporary
            .is_some_and(|saved| saved.mode == Mode::DropDown)
    }

    pub fn drop_down_height(&self) -> DropDownHeight {
        self.drop_down_height
    }

    pub fn using_drop_down(&self) -> bool {
        self.temporary.is_some_and(|saved| {
            !matches!(
                saved.mode,
                Mode::Fullscreen {
                    return_to_drop_down: false
                }
            )
        })
    }

    pub fn toggle_fullscreen(&mut self) -> Result<()> {
        self.set_mode(
            Mode::toggle_fullscreen(self.temporary.map(|saved| saved.mode)),
            self.drop_down_height,
        )
    }

    pub fn toggle_drop_down(&mut self) -> Result<()> {
        self.set_mode(
            (!self.drop_down()).then_some(Mode::DropDown),
            self.drop_down_height,
        )
    }

    pub fn enter_drop_down(&mut self, height: DropDownHeight) -> Result<()> {
        self.set_mode(Some(Mode::DropDown), height)
    }

    fn set_mode(&mut self, mode: Option<Mode>, height: DropDownHeight) -> Result<()> {
        let hwnd = self.scope.hwnd().context("Window is not ready")?;
        if let Some(mode) = mode {
            let next = match self.temporary {
                Some(saved) => Temporary { mode, ..saved },
                None => Temporary::capture(hwnd, mode, self.grid)?,
            };
            if let Err(error) = next.apply(hwnd, height) {
                // A later native call can fail after changing the style.
                if let Some(previous) = self.temporary {
                    let _ = previous.apply(hwnd, self.drop_down_height);
                } else {
                    let _ = next.restore(hwnd);
                }
                return Err(error);
            }
            self.temporary = Some(next);
            self.drop_down_height = height;
        } else if let Some(saved) = self.temporary {
            saved.restore(hwnd)?;
            self.grid = saved.grid;
            self.temporary = None;
        }
        Ok(())
    }

    /// Recompute after a taskbar change, a drag to another monitor or restore.
    pub fn refresh_drop_down(&self) -> Result<()> {
        if !self.drop_down() {
            return Ok(());
        }
        let hwnd = self.scope.hwnd().context("Window is not ready")?;
        let mut current = RECT::default();
        unsafe {
            if IsIconic(hwnd).as_bool() {
                return Ok(());
            }
            GetWindowRect(hwnd, &mut current)?;
        }
        let bounds = Mode::DropDown.bounds(&monitor_info(hwnd)?, self.drop_down_height);
        if current != bounds {
            position(hwnd, bounds, SET_WINDOW_POS_FLAGS::default())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_down_uses_the_work_area_including_negative_origins_and_taskbar_offsets() {
        let monitor = MONITORINFO {
            rcMonitor: RECT {
                left: -2560,
                top: -720,
                right: 0,
                bottom: 720,
            },
            rcWork: RECT {
                left: -2500,
                top: -675,
                right: 0,
                bottom: 720,
            },
            ..Default::default()
        };
        assert_eq!(
            Mode::DropDown.bounds(&monitor, DropDownHeight::default()),
            RECT {
                bottom: 22,
                ..monitor.rcWork
            }
        );
        let full = Mode::toggle_fullscreen(Some(Mode::DropDown)).unwrap();
        let custom = "60".parse().unwrap();
        assert_eq!(Mode::DropDown.bounds(&monitor, custom).bottom, 162);
        assert_eq!(full.bounds(&monitor, custom), monitor.rcMonitor);
        assert_eq!(Mode::toggle_fullscreen(Some(full)), Some(Mode::DropDown));
        assert_eq!(Mode::toggle_fullscreen(Mode::toggle_fullscreen(None)), None);
    }

    #[test]
    fn drop_down_keeps_caption_and_minimize_and_clears_maximized_state() {
        let style =
            Mode::DropDown.style((WS_OVERLAPPEDWINDOW | WS_MAXIMIZE | WS_VISIBLE).0 as isize);
        assert_eq!(
            style as u32,
            (WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_VISIBLE).0
        );
    }
}
