//! Platform integration: capturing OS-reserved key combinations while the
//! target has keyboard focus.
//!
//! * Windows: a low-level keyboard hook (`WH_KEYBOARD_LL`) receives every
//!   key before the shell, so the Windows key, Alt+Tab, Alt+Esc, Ctrl+Esc
//!   and friends reach the target. Ctrl+Alt+Delete is handled by the OS
//!   secure attention sequence and can never be intercepted (use the
//!   toolbar's Ctrl+Alt+Del action).
//! * Linux/X11: `XGrabKeyboard` redirects window-manager shortcuts to us.
//! * Linux/Wayland: compositors only allow this through the
//!   keyboard-shortcuts-inhibit protocol, which winit does not expose; OS
//!   shortcuts stay with the compositor.
//! * macOS: system shortcuts (⌘Tab, ⌘Space, Mission Control) require an
//!   event tap with Accessibility permission; not implemented, use the
//!   toolbar's quick actions for them. All other ⌘ combinations reach the
//!   target because the app installs no menu shortcuts.

use winit::window::Window;

/// Key events captured by a platform hook, delivered to the event loop.
#[derive(Debug, Clone, Copy)]
pub struct HookKey {
    pub code: winit::keyboard::KeyCode,
    pub down: bool,
}

#[derive(Default)]
pub struct KeyboardGrab {
    active: bool,
}

impl KeyboardGrab {
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Returns a description of what was grabbed, or `None` if unsupported.
    pub fn grab(&mut self, window: &Window) -> Option<&'static str> {
        if self.active {
            return Some("already");
        }
        let r = imp::grab(window);
        self.active = r.is_some();
        r
    }

    pub fn release(&mut self, window: &Window) {
        if self.active {
            imp::release(window);
            self.active = false;
        }
    }
}

/// Install the sink that receives hook keys (Windows) and wakes the loop.
pub fn set_hook_sink(f: Box<dyn Fn(HookKey) + Send + Sync>) {
    imp::set_sink(f);
}

#[cfg(target_os = "windows")]
mod imp {
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
    use std::sync::OnceLock;

    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, GetForegroundWindow, SetWindowsHookExW, UnhookWindowsHookEx,
        KBDLLHOOKSTRUCT, LLKHF_EXTENDED, LLKHF_INJECTED, LLKHF_UP, WH_KEYBOARD_LL,
    };
    use winit::keyboard::{KeyCode, PhysicalKey};
    use winit::platform::scancode::PhysicalKeyExtScancode;
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use winit::window::Window;

    use super::HookKey;

    static SINK: OnceLock<Box<dyn Fn(HookKey) + Send + Sync>> = OnceLock::new();
    static HOOK: AtomicIsize = AtomicIsize::new(0);
    static HWND: AtomicIsize = AtomicIsize::new(0);
    static ACTIVE: AtomicBool = AtomicBool::new(false);

    pub fn set_sink(f: Box<dyn Fn(HookKey) + Send + Sync>) {
        let _ = SINK.set(f);
    }

    const VK_PAUSE: u32 = 0x13;
    const VK_NUMLOCK: u32 = 0x90;
    const VK_SNAPSHOT: u32 = 0x2C;

    unsafe extern "system" fn proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code >= 0 && ACTIVE.load(Ordering::Relaxed) {
            let kb = &*(lparam as *const KBDLLHOOKSTRUCT);
            let ours = GetForegroundWindow() as isize == HWND.load(Ordering::Relaxed);
            if ours && kb.flags & LLKHF_INJECTED == 0 {
                let down = kb.flags & LLKHF_UP == 0;
                let key = match kb.vkCode {
                    VK_PAUSE => Some(KeyCode::Pause),
                    VK_NUMLOCK => Some(KeyCode::NumLock),
                    VK_SNAPSHOT => Some(KeyCode::PrintScreen),
                    _ => {
                        let mut sc = kb.scanCode;
                        if kb.flags & LLKHF_EXTENDED != 0 {
                            sc |= 0xE000;
                        }
                        match PhysicalKey::from_scancode(sc) {
                            PhysicalKey::Code(c) => Some(c),
                            _ => None,
                        }
                    }
                };
                if let (Some(code), Some(sink)) = (key, SINK.get()) {
                    sink(HookKey { code, down });
                    return 1; // swallow: the target gets it instead
                }
            }
        }
        CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
    }

    pub fn grab(window: &Window) -> Option<&'static str> {
        let hwnd = match window.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(h) => h.hwnd.get(),
            _ => return None,
        };
        HWND.store(hwnd, Ordering::Relaxed);
        if HOOK.load(Ordering::Relaxed) == 0 {
            let h = unsafe {
                SetWindowsHookExW(
                    WH_KEYBOARD_LL,
                    Some(proc),
                    GetModuleHandleW(std::ptr::null()),
                    0,
                )
            };
            if h.is_null() {
                log::warn!("SetWindowsHookExW failed");
                return None;
            }
            HOOK.store(h as isize, Ordering::Relaxed);
        }
        ACTIVE.store(true, Ordering::Relaxed);
        Some("Windows keyboard hook")
    }

    pub fn release(_window: &Window) {
        ACTIVE.store(false, Ordering::Relaxed);
        let h = HOOK.swap(0, Ordering::Relaxed);
        if h != 0 {
            unsafe { UnhookWindowsHookEx(h as _) };
        }
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::sync::OnceLock;

    use winit::raw_window_handle::{
        HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle,
    };
    use winit::window::Window;

    use super::HookKey;

    fn xlib() -> Option<&'static x11_dl::xlib::Xlib> {
        static X: OnceLock<Option<x11_dl::xlib::Xlib>> = OnceLock::new();
        X.get_or_init(|| x11_dl::xlib::Xlib::open().ok()).as_ref()
    }

    fn handles(window: &Window) -> Option<(*mut x11_dl::xlib::Display, u64)> {
        let display = match window.display_handle().ok()?.as_raw() {
            RawDisplayHandle::Xlib(d) => d.display?.as_ptr() as *mut x11_dl::xlib::Display,
            _ => return None,
        };
        let win = match window.window_handle().ok()?.as_raw() {
            RawWindowHandle::Xlib(w) => w.window,
            _ => return None,
        };
        Some((display, win))
    }

    pub fn set_sink(_f: Box<dyn Fn(HookKey) + Send + Sync>) {}

    pub fn grab(window: &Window) -> Option<&'static str> {
        let (dpy, win) = handles(window)?;
        let x = xlib()?;
        // owner_events = True: events still arrive through winit.
        let r = unsafe {
            (x.XGrabKeyboard)(
                dpy,
                win,
                1,
                x11_dl::xlib::GrabModeAsync,
                x11_dl::xlib::GrabModeAsync,
                0,
            )
        };
        unsafe { (x.XFlush)(dpy) };
        if r == x11_dl::xlib::GrabSuccess {
            Some("X11 keyboard grab")
        } else {
            log::info!("XGrabKeyboard failed: {r}");
            None
        }
    }

    pub fn release(window: &Window) {
        if let (Some((dpy, _)), Some(x)) = (handles(window), xlib()) {
            unsafe {
                (x.XUngrabKeyboard)(dpy, 0);
                (x.XFlush)(dpy);
            }
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
mod imp {
    use super::HookKey;
    use winit::window::Window;
    pub fn set_sink(_f: Box<dyn Fn(HookKey) + Send + Sync>) {}
    pub fn grab(_window: &Window) -> Option<&'static str> {
        None
    }
    pub fn release(_window: &Window) {}
}
