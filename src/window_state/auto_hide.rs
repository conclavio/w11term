//! Deactivation arrives before the new foreground window is settled. Make
//! one decision on the next UI tick and never activate a window here.
use super::*;
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum AutoHide {
    #[default]
    Disabled,
    Enabled,
    Pending,
}

impl AutoHide {
    pub fn enabled(self) -> bool {
        self != Self::Disabled
    }

    pub fn toggle(&mut self) {
        *self = if self.enabled() {
            Self::Disabled
        } else {
            Self::Enabled
        };
    }

    fn activation(&mut self, active: bool, docked: bool) -> bool {
        if self.enabled() {
            *self = if active || !docked {
                Self::Enabled
            } else {
                Self::Pending
            };
        }
        *self == Self::Pending
    }

    fn take_pending(&mut self) -> bool {
        if *self != Self::Pending {
            return false;
        }
        *self = Self::Enabled;
        true
    }
}

fn external_foreground(hwnd: HWND) -> bool {
    if hwnd.is_invalid() {
        return false;
    }
    let owner = unsafe { GetAncestor(hwnd, GA_ROOTOWNER) };
    // A native picker may live in another process while belonging to this
    // window. An unknown owner or process is insufficient evidence to hide.
    [hwnd, owner].into_iter().all(|window| {
        let mut pid = 0;
        !window.is_invalid()
            && unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) } != 0
            && pid != 0
            && pid != std::process::id()
    })
}

impl Windows {
    pub fn app_activation(&mut self, active: bool) -> bool {
        self.auto_hide.activation(active, self.drop_down())
    }

    pub fn check_auto_hide(&mut self) {
        if !self.auto_hide.take_pending() || !self.drop_down() {
            return;
        }
        let Some(hwnd) = self.scope.hwnd() else {
            return;
        };
        unsafe {
            if IsWindowVisible(hwnd).as_bool()
                && IsWindowEnabled(hwnd).as_bool()
                && !IsIconic(hwnd).as_bool()
                && external_foreground(GetForegroundWindow())
            {
                let _ = ShowWindow(hwnd, SW_SHOWMINNOACTIVE);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_enabled_docked_windows_request_one_check_on_deactivation() {
        let mut state = AutoHide::default();
        assert!(!state.activation(false, true));
        state.toggle();
        assert!(!state.activation(false, false));
        assert!(state.activation(false, true));
        assert!(state.take_pending());
        assert!(!state.take_pending());
        assert!(state.enabled());
        assert!(!external_foreground(HWND::default()));
    }

    #[test]
    fn switching_back_or_disabling_auto_hide_cancels_a_pending_minimize() {
        let mut state = AutoHide::Enabled;
        assert!(state.activation(false, true));
        assert!(!state.activation(true, true));
        assert!(!state.take_pending());
        assert!(state.activation(false, true));
        state.toggle();
        assert!(!state.take_pending());
        assert!(!state.enabled());
    }
}
