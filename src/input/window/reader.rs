//! Handle browser commands on a detached log reader without registering it
//! as a terminal window or hooking its keyboard, IME or mouse wheel.
use super::*;

thread_local! {
    static READERS: RefCell<HashMap<usize, Weak<ReaderBinding>>> = RefCell::default();
}

pub(crate) struct ReaderBinding {
    hwnd: Cell<Option<HWND>>,
    enabled: Cell<(bool, bool)>,
    send: Box<dyn Fn(BrowserButton)>,
}

impl ReaderBinding {
    pub(crate) fn bind(title: &str, send: impl Fn(BrowserButton) + 'static) -> Option<Rc<Self>> {
        let hwnd = KeyboardBridge::unbound_root(title)?;
        let key = hwnd.0 as usize;
        if READERS.with_borrow(|readers| readers.contains_key(&key)) {
            return None;
        }
        // unbound_root checks the process and UI thread. Pass no Rust pointer
        // to Windows. The callback upgrades a weak reference for this HWND.
        if !unsafe { SetWindowSubclass(hwnd, Some(reader_proc), 1, 0) }.as_bool() {
            return None;
        }
        let binding = Rc::new(Self {
            hwnd: Cell::new(Some(hwnd)),
            enabled: Cell::default(),
            send: Box::new(send),
        });
        READERS.with_borrow_mut(|readers| readers.insert(key, Rc::downgrade(&binding)));
        Some(binding)
    }

    pub(crate) fn enable(&self, back: bool, forward: bool) {
        self.enabled.set((back, forward));
    }

    pub(crate) fn is_foreground(&self) -> bool {
        self.hwnd.get().is_some_and(|hwnd| {
            hwnd == unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() }
        })
    }

    pub(crate) fn hwnd(&self) -> Option<HWND> {
        self.hwnd.get()
    }

    fn detach(&self) {
        if let Some(hwnd) = self.hwnd.take() {
            READERS.with_borrow_mut(|readers| readers.remove(&(hwnd.0 as usize)));
            unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(reader_proc), 1);
            }
        }
    }
}

impl Drop for ReaderBinding {
    fn drop(&mut self) {
        self.detach();
    }
}

unsafe extern "system" fn reader_proc(
    hwnd: HWND,
    message: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    if matches!(message, WM_APPCOMMAND | WM_NCDESTROY) {
        let handled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let binding =
                READERS.with_borrow(|readers| readers.get(&(hwnd.0 as usize))?.upgrade())?;
            if message == WM_NCDESTROY {
                binding.detach();
                return None;
            }
            let button = browser_button(lp)?;
            let (back, forward) = binding.enabled.get();
            match button {
                BrowserButton::Back if back => (binding.send)(button),
                BrowserButton::Forward if forward => (binding.send)(button),
                _ => return None,
            }
            Some(())
        }));
        if matches!(handled, Ok(Some(()))) {
            return LRESULT(1);
        }
    }
    unsafe { DefSubclassProc(hwnd, message, wp, lp) }
}
