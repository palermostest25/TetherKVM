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

/// XInput2 raw pointer motion read on a private X connection (Linux/X11).
///
/// While the pointer is grabbed, X delivers raw events both to the root
/// window selection and to the grabbing client, so winit reports every
/// motion twice. A separate connection holds no grab and receives exactly one
/// raw (unaccelerated) event per device motion.
#[cfg(target_os = "linux")]
pub mod x11_raw {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::thread::JoinHandle;

    use x11_dl::xinput2::{self, XInput2};
    use x11_dl::xlib::{self, Xlib};

    pub struct RawMotion {
        stop: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    impl Drop for RawMotion {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }

    /// Start delivering raw motion deltas to `sink`. Returns `None` when
    /// XInput2 is unavailable (the caller falls back to winit's events).
    pub fn start(sink: Box<dyn Fn(f64, f64) + Send>) -> Option<RawMotion> {
        let stop = Arc::new(AtomicBool::new(false));
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<bool>();
        let stop2 = stop.clone();
        let thread = std::thread::Builder::new()
            .name("x11-raw-motion".into())
            .spawn(move || unsafe {
                let (Ok(x), Ok(xi)) = (Xlib::open(), XInput2::open()) else {
                    let _ = ready_tx.send(false);
                    return;
                };
                let dpy = (x.XOpenDisplay)(std::ptr::null());
                if dpy.is_null() {
                    let _ = ready_tx.send(false);
                    return;
                }
                let name = c"XInputExtension";
                let (mut opcode, mut ev, mut err) = (0, 0, 0);
                // XI 2.1+ semantics deliver raw events to root-window
                // selections even while another client holds a grab.
                let (mut major, mut minor) = (2, 2);
                if (x.XQueryExtension)(dpy, name.as_ptr(), &mut opcode, &mut ev, &mut err) == 0
                    || (xi.XIQueryVersion)(dpy, &mut major, &mut minor) != 0
                    || (major, minor) < (2, 1)
                {
                    (x.XCloseDisplay)(dpy);
                    let _ = ready_tx.send(false);
                    return;
                }
                let mut mask = [0u8; 4];
                xinput2::XISetMask(&mut mask, xinput2::XI_RawMotion);
                let mut em = xinput2::XIEventMask {
                    deviceid: xinput2::XIAllMasterDevices,
                    mask_len: mask.len() as i32,
                    mask: mask.as_mut_ptr(),
                };
                (xi.XISelectEvents)(dpy, (x.XDefaultRootWindow)(dpy), &mut em, 1);
                (x.XFlush)(dpy);
                let _ = ready_tx.send(true);
                let fd = (x.XConnectionNumber)(dpy);
                while !stop2.load(Ordering::SeqCst) {
                    if (x.XPending)(dpy) == 0 {
                        let mut pfd = libc_pollfd {
                            fd,
                            events: 1,
                            revents: 0,
                        };
                        poll(&mut pfd, 1, 50);
                        continue;
                    }
                    let mut event: xlib::XEvent = std::mem::zeroed();
                    (x.XNextEvent)(dpy, &mut event);
                    if event.get_type() != xlib::GenericEvent {
                        continue;
                    }
                    let cookie = &mut event.generic_event_cookie;
                    if cookie.extension != opcode || (x.XGetEventData)(dpy, cookie) == 0 {
                        continue;
                    }
                    if cookie.evtype == xinput2::XI_RawMotion {
                        let raw = &*(cookie.data as *const xinput2::XIRawEvent);
                        let mask = std::slice::from_raw_parts(
                            raw.valuators.mask,
                            raw.valuators.mask_len as usize,
                        );
                        let mut value = raw.raw_values;
                        let (mut dx, mut dy) = (0.0, 0.0);
                        for i in 0..(raw.valuators.mask_len * 8) {
                            if xinput2::XIMaskIsSet(mask, i) {
                                match i {
                                    0 => dx = value.read_unaligned(),
                                    1 => dy = value.read_unaligned(),
                                    _ => {}
                                }
                                value = value.add(1);
                            }
                        }
                        if dx != 0.0 || dy != 0.0 {
                            sink(dx, dy);
                        }
                    }
                    (x.XFreeEventData)(dpy, cookie);
                }
                (x.XCloseDisplay)(dpy);
            })
            .ok()?;
        match ready_rx.recv() {
            Ok(true) => Some(RawMotion {
                stop,
                thread: Some(thread),
            }),
            _ => {
                let _ = thread.join();
                None
            }
        }
    }

    #[repr(C)]
    struct libc_pollfd {
        fd: i32,
        events: i16,
        revents: i16,
    }

    extern "C" {
        fn poll(fds: *mut libc_pollfd, nfds: u64, timeout: i32) -> i32;
    }
}
