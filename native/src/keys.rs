//! Keys that the operating system or the window would otherwise keep for itself while controlling another computer:
//! the Windows key, Alt+Tab, Alt+F4, Ctrl+Esc, Print Screen and so on. Only on Windows; other keys come from egui.
//!
//! The keyboard hook exists only during a session, only acts while our window is in front, and passes everything else
//! on. Ctrl+Alt+Shift+X turns it off and on; Ctrl+Alt+Del always belongs to this computer.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// Whether to catch keys at the moment
pub static ACTIVE: AtomicBool = AtomicBool::new(false);
/// Ctrl+Alt+Shift+X was pressed
pub static TOGGLE: AtomicBool = AtomicBool::new(false);
/// Caught keys: name for `Input::Key`, pressed
static QUEUE: Mutex<Vec<(&'static str, bool)>> = Mutex::new(Vec::new());

pub fn take() -> Vec<(&'static str, bool)> {
    std::mem::take(&mut QUEUE.lock().unwrap())
}

/// Name of a key that we have to catch, by Windows key code. The others reach the window as usual.
#[cfg_attr(not(windows), allow(dead_code))]
fn special(vk: u32, ctrl: bool, alt: bool) -> Option<&'static str> {
    const F: [&str; 12] = ["F13", "F14", "F15", "F16", "F17", "F18", "F19", "F20", "F21", "F22", "F23", "F24"];
    Some(match vk {
        0x5B | 0x5C => "Meta",
        0x5D => "Menu",
        0x2C => "PrintScreen",
        0x13 | 0x03 => "Pause",
        0x91 => "ScrollLock",
        0x7C..=0x87 => F[vk as usize - 0x7C],
        0x09 if alt => "Tab",
        0x1B if alt || ctrl => "Escape",
        0x73 if alt => "F4",
        0x20 if alt => "Space",
        _ => return None,
    })
}

#[cfg(windows)]
pub use windows_hook::Hook;

#[cfg(windows)]
mod windows_hook {
    use super::*;
    use std::sync::OnceLock;
    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_MENU, VK_SHIFT};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    static CTX: OnceLock<egui::Context> = OnceLock::new();
    /// Caught keys that are still down: their release belongs to us as well
    static HELD: Mutex<Vec<(u32, &'static str)>> = Mutex::new(Vec::new());

    /// Catches keys for as long as it exists
    pub struct Hook {
        thread: u32,
    }

    impl Hook {
        pub fn new(ctx: &egui::Context) -> Option<Self> {
            let _ = CTX.set(ctx.clone());
            no_raw_input();
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::Builder::new()
                .name("keys".into())
                .spawn(move || unsafe {
                    let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), std::ptr::null_mut(), 0);
                    let mut msg: MSG = std::mem::zeroed();
                    // Creates the message queue, so that `drop` can reach this thread
                    PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
                    let _ = tx.send((!hook.is_null()).then(|| GetCurrentThreadId()));
                    if hook.is_null() {
                        return;
                    }
                    while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {}
                    UnhookWindowsHookEx(hook);
                })
                .ok()?;
            let thread = rx.recv().ok().flatten();
            if thread.is_none() {
                log::warn!("cannot catch system keys");
            }
            thread.map(|thread| Self { thread })
        }
    }

    /// winit asks Windows for raw keyboard input, which it does not need. While a program does that, Windows does not
    /// call the program's own keyboard hook.
    fn no_raw_input() {
        use windows_sys::Win32::UI::Input::{RegisterRawInputDevices, RAWINPUTDEVICE, RIDEV_REMOVE};
        let keyboard = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 6, dwFlags: RIDEV_REMOVE, hwndTarget: std::ptr::null_mut() };
        if unsafe { RegisterRawInputDevices(&keyboard, 1, size_of::<RAWINPUTDEVICE>() as u32) } == 0 {
            log::warn!("raw input: {}", std::io::Error::last_os_error());
        }
    }

    impl Drop for Hook {
        fn drop(&mut self) {
            ACTIVE.store(false, Ordering::Relaxed);
            unsafe { PostThreadMessageW(self.thread, WM_QUIT, 0, 0) };
            HELD.lock().unwrap().clear();
            QUEUE.lock().unwrap().clear();
        }
    }

    fn in_front() -> bool {
        unsafe {
            let mut process = 0;
            GetWindowThreadProcessId(GetForegroundWindow(), &mut process);
            process == GetCurrentProcessId()
        }
    }

    /// Keys sent by programs, such as input methods and our own emulation, are none of our business.
    fn from_program(flags: u32) -> bool {
        // For tests, which cannot press real keys
        if cfg!(debug_assertions) && std::env::var_os("UNIVIEW_CATCH_INJECTED").is_some() {
            return false;
        }
        flags & LLKHF_INJECTED != 0
    }

    unsafe extern "system" fn on_key(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
        if code == HC_ACTION as i32 {
            let key = unsafe { &*(data as *const KBDLLHOOKSTRUCT) };
            if !from_program(key.flags) && caught(key.vkCode, key.flags & LLKHF_UP == 0, key.flags & LLKHF_ALTDOWN != 0) {
                return 1;
            }
        }
        unsafe { CallNextHookEx(std::ptr::null_mut(), code, message, data) }
    }

    /// true = nobody else gets to see the key
    fn caught(vk: u32, down: bool, alt: bool) -> bool {
        let Ok(mut held) = HELD.lock() else { return false };
        let push = |name, down| {
            if let Ok(mut q) = QUEUE.lock() {
                q.push((name, down));
            }
            if let Some(ctx) = CTX.get() {
                ctx.request_repaint();
            }
        };
        if !down {
            let Some(i) = held.iter().position(|(k, _)| *k == vk) else { return false };
            push(held.remove(i).1, false);
            return true;
        }
        let pressed = |vk: u16| unsafe { GetAsyncKeyState(vk as i32) } < 0;
        let ctrl = pressed(VK_CONTROL);
        // Windows does not report Alt together with Ctrl
        let alt = alt || pressed(VK_MENU);
        if vk == b'X' as u32 && ctrl && alt && pressed(VK_SHIFT) && in_front() {
            TOGGLE.store(true, Ordering::Relaxed);
            push("", false);
            return true;
        }
        if !ACTIVE.load(Ordering::Relaxed) {
            return false;
        }
        let Some(name) = special(vk, ctrl, alt).filter(|_| in_front()) else { return false };
        // Holding a key down repeats it
        if !held.iter().any(|(k, _)| *k == vk) {
            held.push((vk, name));
        }
        push(name, true);
        true
    }
}

/// Name to send for a key event of the window; None = not for the other computer. Modifiers are followed separately,
/// Caps Lock and Num Lock have already had their effect on the text, and volume and media keys stay here.
pub fn name(key: egui::Key) -> Option<String> {
    use egui::Key::*;
    Some(match key {
        // The hook decides about this one on Windows
        SuperLeft | SuperRight if cfg!(all(unix, not(target_os = "macos"))) => "Meta".into(),
        Menu | PrintScreen | Pause | ScrollLock | Space => key.name().into(),
        Minus => "-".into(),
        Quote => "'".into(),
        Colon | Comma | Period | Plus | Equals | Semicolon | Backslash | Slash | Pipe | Questionmark | Exclamationmark | OpenBracket
        | CloseBracket | OpenCurlyBracket | CloseCurlyBracket | Backtick => key.symbol_or_name().into(),
        ArrowDown | ArrowLeft | ArrowRight | ArrowUp | Escape | Tab | Backspace | Enter | Insert | Delete | Home | End | PageUp | PageDown => {
            key.name().into()
        }
        _ => {
            let name = key.name();
            let function = name.strip_prefix('F').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| n <= 24);
            (name.len() == 1 || function).then(|| if function { name.into() } else { name.to_lowercase() })?
        }
    })
}

/// Between Macs and other computers, Ctrl and Cmd change places, so that for example copying works as usual.
pub fn translate(name: &str, mac_here: bool, mac_there: bool) -> &str {
    match name {
        "Ctrl" if mac_here != mac_there => "Meta",
        "Meta" if mac_here != mac_there => "Ctrl",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_system_keys_are_caught() {
        assert_eq!(special(0x5B, false, false), Some("Meta"));
        assert_eq!(special(0x09, false, true), Some("Tab"));
        assert_eq!(special(0x1B, true, false), Some("Escape"));
        assert_eq!(special(0x73, false, true), Some("F4"));
        assert_eq!(special(0x87, false, false), Some("F24"));
        // Normal typing, Tab, Esc, F4, space: not ours
        for vk in [0x09, 0x1B, 0x73, 0x20, b'A' as u32, 0x14, 0x90, 0x60] {
            assert_eq!(special(vk, false, false), None, "{vk:x}");
        }
    }

    #[test]
    fn names_for_the_other_computer() {
        use egui::Key;
        for (key, want) in [
            (Key::A, Some("a")),
            (Key::F, Some("f")),
            (Key::F5, Some("F5")),
            (Key::Num1, Some("1")),
            (Key::Minus, Some("-")),
            (Key::Equals, Some("=")),
            (Key::Slash, Some("/")),
            (Key::ArrowUp, Some("Up")),
            (Key::Space, Some("Space")),
            (Key::ShiftLeft, None),
            (Key::CapsLock, None),
            (Key::AudioVolumeUp, None),
            (Key::F30, None),
        ] {
            assert_eq!(name(key).as_deref(), want, "{key:?}");
        }
    }

    #[test]
    fn ctrl_and_cmd_change_places() {
        assert_eq!(translate("Ctrl", false, true), "Meta");
        assert_eq!(translate("Meta", true, false), "Ctrl");
        assert_eq!(translate("Ctrl", false, false), "Ctrl");
        assert_eq!(translate("Alt", true, false), "Alt");
    }
}
