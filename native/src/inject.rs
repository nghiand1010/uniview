//! Mouse/keyboard emulation on the controlled machine (enigo).
//! Runs on its own thread; when the channel closes, releases all held keys/buttons.

use crate::proto::Input;
use enigo::{Axis, Button, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings};
use std::collections::HashSet;
use std::sync::mpsc::{channel, Sender};

pub fn spawn() -> Sender<Input> {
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
                if let Err(e) = apply(&mut enigo, &ev, &mut held_keys, &mut held_buttons) {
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

fn to_screen(enigo: &Enigo, x: f32, y: f32) -> (i32, i32) {
    let (w, h) = enigo.main_display().unwrap_or((1920, 1080));
    let px = (x.clamp(0.0, 1.0) * (w - 1) as f32).round() as i32;
    let py = (y.clamp(0.0, 1.0) * (h - 1) as f32).round() as i32;
    (px, py)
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
    held_keys: &mut HashSet<String>,
    held_buttons: &mut HashSet<u8>,
) -> Result<(), enigo::InputError> {
    match ev {
        Input::Move { x, y } => {
            let (px, py) = to_screen(enigo, *x, *y);
            enigo.move_mouse(px, py, Coordinate::Abs)?;
        }
        Input::Button { b, down, x, y } => {
            let (px, py) = to_screen(enigo, *x, *y);
            enigo.move_mouse(px, py, Coordinate::Abs)?;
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
