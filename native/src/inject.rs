//! Mouse/keyboard emulation on the controlled machine (enigo).
//! Runs on its own thread; when the channel closes, releases all held keys/buttons.

use crate::proto::{Input, Screen};
use enigo::{Axis, Button, Direction, Enigo, Key, Keyboard, Mouse, Settings};
use std::collections::HashSet;
use std::sync::mpsc::{channel, Sender};

/// The monitor that positions refer to; None = the primary one
pub type Target = Box<dyn Fn() -> Option<Screen> + Send>;

pub fn spawn(target: Target) -> Sender<Input> {
    let (tx, rx) = channel::<Input>();
    std::thread::Builder::new()
        .name("inject".into())
        .spawn(move || {
            let mut enigo = match Enigo::new(&Settings::default()) {
                Ok(e) => e,
                Err(e) => {
                    log::error!("failed to initialize enigo: {e:?}");
                    return;
                }
            };
            let mut held_keys: HashSet<String> = HashSet::new();
            let mut held_buttons: HashSet<u8> = HashSet::new();
            while let Ok(ev) = rx.recv() {
                // Testing: show what would be pressed instead of doing it
                if cfg!(debug_assertions) && std::env::var_os("UNIVIEW_NO_INJECT").is_some() {
                    log::info!("input {ev:?} on {:?}", target().map(|s| s.id));
                    continue;
                }
                if let Err(e) = apply(&mut enigo, &ev, &target, &mut held_keys, &mut held_buttons) {
                    log::warn!("inject {ev:?}: {e:?}");
                }
            }
            // Disconnected: release everything to avoid "stuck keys"
            for k in held_keys.drain() {
                if let Some(key) = map_key(&k) {
                    let _ = enigo.key(key, Direction::Release);
                }
            }
            for b in held_buttons.drain() {
                let _ = enigo.button(map_button(b), Direction::Release);
            }
        })
        .expect("spawn inject thread");
    tx
}

fn to_screen(x: f32, y: f32, s: &Screen) -> (i32, i32) {
    let at = |v: f32, n: u32| (v.clamp(0.0, 1.0) * n.saturating_sub(1) as f32).round() as i32;
    (s.x + at(x, s.w), s.y + at(y, s.h))
}

fn move_to(enigo: &mut Enigo, x: f32, y: f32, target: &Target) -> Result<(), enigo::InputError> {
    let screen = target().unwrap_or_else(|| {
        let (w, h) = enigo.main_display().unwrap_or((1920, 1080));
        Screen { w: w as u32, h: h as u32, ..Default::default() }
    });
    let (px, py) = to_screen(x, y, &screen);
    #[cfg(windows)]
    {
        windows_move(px, py);
        Ok(())
    }
    #[cfg(not(windows))]
    enigo.move_mouse(px, py, enigo::Coordinate::Abs)
}

/// Windows wants 0..65536 across all monitors together. This value leads to exactly pixel `p`.
#[cfg_attr(not(windows), allow(dead_code))]
fn absolute(p: i32, first: i32, size: i32) -> i32 {
    let size = size.max(1) as i64;
    (((p - first) as i64 * 65536 + size - 1) / size) as i32
}

/// enigo only knows the primary monitor.
#[cfg(windows)]
fn windows_move(px: i32, py: i32) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    unsafe {
        let [x, y, w, h] = [SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN].map(|i| GetSystemMetrics(i));
        let mut input: INPUT = std::mem::zeroed();
        input.r#type = INPUT_MOUSE;
        input.Anonymous.mi.dx = absolute(px, x, w);
        input.Anonymous.mi.dy = absolute(py, y, h);
        input.Anonymous.mi.dwFlags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
        SendInput(1, &input, size_of::<INPUT>() as i32);
    }
}

fn map_button(b: u8) -> Button {
    match b {
        1 => Button::Right,
        2 => Button::Middle,
        _ => Button::Left,
    }
}

fn apply(
    enigo: &mut Enigo,
    ev: &Input,
    target: &Target,
    held_keys: &mut HashSet<String>,
    held_buttons: &mut HashSet<u8>,
) -> Result<(), enigo::InputError> {
    match ev {
        Input::Move { x, y } => {
            move_to(enigo, *x, *y, target)?;
        }
        Input::Button { b, down, x, y } => {
            move_to(enigo, *x, *y, target)?;
            let dir = if *down { Direction::Press } else { Direction::Release };
            if *down {
                held_buttons.insert(*b);
            } else {
                held_buttons.remove(b);
            }
            enigo.button(map_button(*b), dir)?;
        }
        Input::Wheel { dx, dy } => {
            // egui: dy > 0 scrolls up; enigo: positive scrolls down
            let sy = (dy / 50.0).round() as i32;
            let sx = (dx / 50.0).round() as i32;
            if sy != 0 {
                enigo.scroll(-sy, Axis::Vertical)?;
            }
            if sx != 0 {
                enigo.scroll(-sx, Axis::Horizontal)?;
            }
        }
        Input::Key { k, down } => {
            if let Some(key) = map_key(k) {
                if *down {
                    held_keys.insert(k.clone());
                    enigo.key(key, Direction::Press)?;
                } else {
                    held_keys.remove(k);
                    enigo.key(key, Direction::Release)?;
                }
            }
        }
        Input::Text { s } => {
            if !s.is_empty() {
                enigo.text(s)?;
            }
        }
        Input::Keyframe => {}
    }
    Ok(())
}

/// Key name (per egui::Key::name / modifier) -> enigo::Key
fn map_key(name: &str) -> Option<Key> {
    let k = match name {
        "Ctrl" => Key::Control,
        "Shift" => Key::Shift,
        "Alt" => Key::Alt,
        "Meta" => Key::Meta,
        "Enter" => Key::Return,
        "Tab" => Key::Tab,
        "Backspace" => Key::Backspace,
        "Escape" => Key::Escape,
        "Space" => Key::Space,
        "Delete" => Key::Delete,
        "Home" => Key::Home,
        "End" => Key::End,
        "PageUp" => Key::PageUp,
        "PageDown" => Key::PageDown,
        "ArrowUp" | "Up" => Key::UpArrow,
        "ArrowDown" | "Down" => Key::DownArrow,
        "ArrowLeft" | "Left" => Key::LeftArrow,
        "ArrowRight" | "Right" => Key::RightArrow,
        "F1" => Key::F1,
        "F2" => Key::F2,
        "F3" => Key::F3,
        "F4" => Key::F4,
        "F5" => Key::F5,
        "F6" => Key::F6,
        "F7" => Key::F7,
        "F8" => Key::F8,
        "F9" => Key::F9,
        "F10" => Key::F10,
        "F11" => Key::F11,
        "F12" => Key::F12,
        "F13" => Key::F13,
        "F14" => Key::F14,
        "F15" => Key::F15,
        "F16" => Key::F16,
        "F17" => Key::F17,
        "F18" => Key::F18,
        "F19" => Key::F19,
        "F20" => Key::F20,
        #[cfg(not(target_os = "macos"))]
        "F21" => Key::F21,
        #[cfg(not(target_os = "macos"))]
        "F22" => Key::F22,
        #[cfg(not(target_os = "macos"))]
        "F23" => Key::F23,
        #[cfg(not(target_os = "macos"))]
        "F24" => Key::F24,
        #[cfg(windows)]
        "Menu" => Key::Apps,
        #[cfg(not(target_os = "macos"))]
        "PrintScreen" => Key::PrintScr,
        #[cfg(not(target_os = "macos"))]
        "Pause" => Key::Pause,
        #[cfg(windows)]
        "ScrollLock" => Key::Scroll,
        #[cfg(all(unix, not(target_os = "macos")))]
        "ScrollLock" => Key::ScrollLock,
        #[cfg(not(target_os = "macos"))]
        "Insert" => Key::Insert,
        other => {
            let mut chars = other.chars();
            let c = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            Key::Unicode(c.to_ascii_lowercase())
        }
    };
    Some(k)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_on_all_monitors() {
        // Left of the primary monitor and higher up
        let s = Screen { x: -2560, y: -200, w: 2560, h: 1440, ..Default::default() };
        assert_eq!(to_screen(0.0, 0.0, &s), (-2560, -200));
        assert_eq!(to_screen(1.0, 1.0, &s), (-1, 1239));
        // Windows turns the value back into exactly this pixel, for every pixel
        for (first, size) in [(0, 1920), (-2560, 4480), (-1080, 7000), (0, 1200)] {
            for p in first..first + size {
                assert_eq!(first + (absolute(p, first, size) as i64 * size as i64 / 65536) as i32, p);
            }
        }
    }

    /// Moves the real mouse pointer for a moment
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn real_pointer() {
        use windows_sys::Win32::Foundation::POINT;
        use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
        let now = || unsafe {
            let mut p = POINT { x: 0, y: 0 };
            GetCursorPos(&mut p);
            (p.x, p.y)
        };
        let before = now();
        let mut got = Vec::new();
        let want = [(0, 0), (1, 1), (333, 777), (1919, 1199)];
        for (x, y) in want {
            windows_move(x, y);
            got.push(now());
        }
        windows_move(before.0, before.1);
        assert_eq!(got, want);
    }
}
