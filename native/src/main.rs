#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]
//! Uniview – free remote desktop control (Rust version).

mod clipboard;
mod config;
mod core;
mod inject;
mod proto;
mod video;

use crate::core::{CoreEvent, Shared, UiCmd};
use egui::{Color32, Key, Modifiers, RichText, Vec2};
use proto::Input;
use rand::Rng;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use tokio::sync::mpsc::UnboundedSender;

const BG: Color32 = Color32::from_rgb(15, 17, 21);
const CARD: Color32 = Color32::from_rgb(23, 26, 33);
const MUTED: Color32 = Color32::from_rgb(139, 147, 163);
const BLUE: Color32 = Color32::from_rgb(59, 130, 246);
const RED: Color32 = Color32::from_rgb(220, 38, 38);
const GREEN: Color32 = Color32::from_rgb(34, 197, 94);

fn main() -> eframe::Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn,uniview=info")).init();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Uniview")
            .with_inner_size([960.0, 600.0])
            .with_min_inner_size([720.0, 480.0]),
        ..Default::default()
    };
    eframe::run_native("Uniview", options, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}

fn new_password() -> String {
    const CHARS: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let mut rng = rand::thread_rng();
    (0..6).map(|_| CHARS[rng.gen_range(0..CHARS.len())] as char).collect()
}

fn format_id(id: &str) -> String {
    id.chars()
        .collect::<Vec<_>>()
        .chunks(3)
        .map(|c| c.iter().collect::<String>())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Add system fonts as fallbacks to fully render Vietnamese text.
fn setup_fonts(ctx: &egui::Context) {
    let candidates = [
        "C:\\Windows\\Fonts\\segoeui.ttf",
        "/System/Library/Fonts/Supplemental/Arial.ttf",
        "/Library/Fonts/Arial.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
    ];
    let mut fonts = egui::FontDefinitions::default();
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert("system".into(), egui::FontData::from_owned(bytes).into());
            for fam in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                fonts.families.entry(fam).or_default().insert(0, "system".into());
            }
            break;
        }
    }
    ctx.set_fonts(fonts);
}

enum Mode {
    Home,
    Viewer { peer: String, state: String },
}

struct App {
    shared: Arc<Shared>,
    cmd: UnboundedSender<UiCmd>,
    events: mpsc::Receiver<CoreEvent>,
    my_id: Option<String>,
    server_text: String,
    server_ok: bool,
    partner_id: String,
    partner_pass: String,
    connecting: bool,
    error: String,
    mode: Mode,
    hosting: Option<String>,
    texture: Option<egui::TextureHandle>,
    video_size: Vec2,
    last_mods: Modifiers,
    last_pointer: Option<(f32, f32)>,
    show_settings: bool,
    /// Testing: UNIVIEW_CONNECT=ID:PASSWORD auto-connects once ready
    auto_connect: Option<(String, String)>,
    server_override: String,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        setup_fonts(&cc.egui_ctx);
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = BG;
        visuals.window_fill = CARD;
        // Always use the dark theme (ignore the OS light/dark mode)
        cc.egui_ctx.set_theme(egui::Theme::Dark);
        cc.egui_ctx.set_visuals_of(egui::Theme::Dark, visuals);
        cc.egui_ctx.all_styles_mut(|s| {
            s.spacing.item_spacing = egui::vec2(8.0, 8.0);
            s.spacing.button_padding = egui::vec2(12.0, 6.0);
        });

        let shared = Arc::new(Shared {
            password: Mutex::new(std::env::var("UNIVIEW_PASSWORD").unwrap_or_else(|_| new_password())),
            allow_control: AtomicBool::new(std::env::var_os("UNIVIEW_VIEW_ONLY").is_none()),
            frame: Mutex::new(None),
            ctx: cc.egui_ctx.clone(),
        });
        let (cmd_tx, cmd_rx) = tokio::sync::mpsc::unbounded_channel();
        let (ev_tx, ev_rx) = mpsc::channel();
        {
            let shared = shared.clone();
            let cmd_tx = cmd_tx.clone();
            std::thread::Builder::new()
                .name("core".into())
                .spawn(move || {
                    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("tokio");
                    rt.block_on(core::run(shared, cmd_tx, cmd_rx, ev_tx));
                })
                .expect("spawn core");
        }

        Self {
            shared,
            cmd: cmd_tx,
            events: ev_rx,
            my_id: config::load_id(),
            server_text: "Đang khởi động…".into(),
            server_ok: false,
            partner_id: String::new(),
            partner_pass: String::new(),
            connecting: false,
            error: String::new(),
            mode: Mode::Home,
            hosting: None,
            texture: None,
            video_size: Vec2::ZERO,
            last_mods: Modifiers::NONE,
            last_pointer: None,
            show_settings: false,
            auto_connect: std::env::var("UNIVIEW_CONNECT").ok().and_then(|v| v.split_once(':').map(|(a, b)| (a.to_string(), b.to_string()))),
            server_override: config::load_server_override(),
        }
    }

    fn handle_events(&mut self) {
        while let Ok(ev) = self.events.try_recv() {
            match ev {
                CoreEvent::Server { text, ok } => {
                    log::info!("server: {text}");
                    self.server_text = text;
                    self.server_ok = ok;
                    if ok {
                        if let Some((id, pass)) = self.auto_connect.take() {
                            self.partner_id = id;
                            self.partner_pass = pass;
                            self.connect();
                        }
                    }
                }
                CoreEvent::Registered(id) => {
                    log::info!("registered id={id}");
                    self.my_id = Some(id)
                }
                CoreEvent::ConnectError(e) => {
                    log::warn!("connect error: {e}");
                    self.connecting = false;
                    self.error = e;
                }
                CoreEvent::ViewerStarted(peer) => {
                    self.connecting = false;
                    self.error.clear();
                    self.texture = None;
                    self.mode = Mode::Viewer { peer, state: "Đang thiết lập kết nối…".into() };
                }
                CoreEvent::ViewerState(s) => {
                    log::info!("viewer state: {s}");
                    if let Mode::Viewer { state, .. } = &mut self.mode {
                        *state = s;
                    }
                }
                CoreEvent::HostStarted(peer) => {
                    log::info!("hosting for {peer}");
                    self.error.clear();
                    self.hosting = Some(peer);
                }
                CoreEvent::SessionEnded(reason) => {
                    log::info!("session ended: {reason:?}");
                    self.release_viewer_keys();
                    self.mode = Mode::Home;
                    self.hosting = None;
                    self.connecting = false;
                    self.texture = None;
                    if let Some(r) = reason {
                        self.error = r;
                    }
                }
            }
        }
    }

    fn send_input(&self, ev: Input) {
        let _ = self.cmd.send(UiCmd::Input(ev));
    }

    fn release_viewer_keys(&mut self) {
        let m = self.last_mods;
        for (on, name) in [(m.ctrl, "Ctrl"), (m.shift, "Shift"), (m.alt, "Alt"), (m.mac_cmd, "Meta")] {
            if on {
                self.send_input(Input::Key { k: name.into(), down: false });
            }
        }
        self.last_mods = Modifiers::NONE;
    }

    fn connect(&mut self) {
        let id: String = self.partner_id.chars().filter(|c| c.is_ascii_digit()).collect();
        self.error.clear();
        if id.len() != 9 {
            self.error = "ID phải gồm 9 chữ số".into();
            return;
        }
        if Some(&id) == self.my_id.as_ref() {
            self.error = "Không thể tự kết nối vào chính mình".into();
            return;
        }
        if !self.server_ok {
            self.error = "Chưa kết nối được máy chủ".into();
            return;
        }
        self.connecting = true;
        let _ = self.cmd.send(UiCmd::Connect { id, password: self.partner_pass.trim().to_string() });
    }

    // ---------------- Main screen ----------------
    fn ui_home(&mut self, root: &mut egui::Ui) {
        egui::Panel::bottom("status").frame(egui::Frame::new().fill(Color32::from_rgb(19, 22, 28)).inner_margin(8.0)).show(root, |ui| {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                ui.painter().circle_filled(rect.center(), 4.0, if self.server_ok { GREEN } else { Color32::from_rgb(245, 158, 11) });
                ui.label(RichText::new(&self.server_text).color(MUTED).size(12.0));
            });
        });

        egui::CentralPanel::default().show(root, |ui| {
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Uniview").size(24.0).strong());
                ui.label(RichText::new("Điều khiển máy tính từ xa · miễn phí · mã nguồn mở").color(MUTED));
            });
            ui.add_space(12.0);

            let w = (ui.available_width() - 16.0) / 2.0;
            ui.horizontal_top(|ui| {
                card(ui, w, |ui| {
                    ui.label(RichText::new("Cho phép điều khiển").size(17.0).strong());
                    ui.label(RichText::new("Gửi ID và mật khẩu này cho người hỗ trợ bạn.").color(MUTED));
                    ui.add_space(8.0);
                    ui.label(RichText::new("ID CỦA BẠN").color(MUTED).size(11.0));
                    let id = self.my_id.as_deref().map(format_id).unwrap_or_else(|| "— — —".into());
                    ui.label(RichText::new(id).size(30.0).strong());
                    ui.add_space(4.0);
                    ui.label(RichText::new("MẬT KHẨU").color(MUTED).size(11.0));
                    ui.horizontal(|ui| {
                        let pass = self.shared.password.lock().unwrap().clone();
                        ui.label(RichText::new(pass).size(26.0).strong().monospace());
                        if ui.button("Đổi").on_hover_text("Tạo mật khẩu mới").clicked() {
                            *self.shared.password.lock().unwrap() = new_password();
                        }
                    });
                    ui.add_space(8.0);
                    let mut allow = self.shared.allow_control.load(Ordering::Relaxed);
                    if ui.checkbox(&mut allow, "Cho phép điều khiển chuột và bàn phím (bỏ chọn = chỉ xem)").changed() {
                        self.shared.allow_control.store(allow, Ordering::Relaxed);
                    }
                    if cfg!(target_os = "macos") {
                        ui.label(RichText::new("macOS: cần cấp quyền Screen Recording và Accessibility cho Uniview.").color(Color32::from_rgb(251, 191, 36)).size(12.0));
                    }
                    if cfg!(target_os = "linux") && std::env::var("XDG_SESSION_TYPE").map(|s| s == "wayland").unwrap_or(false) {
                        ui.label(RichText::new("Đang dùng Wayland: hãy đăng nhập bằng \"Ubuntu on Xorg\" để được điều khiển.").color(Color32::from_rgb(251, 191, 36)).size(12.0));
                    }
                });
                card(ui, w, |ui| {
                    ui.label(RichText::new("Điều khiển máy khác").size(17.0).strong());
                    ui.label(RichText::new("Nhập ID và mật khẩu của máy đối tác.").color(MUTED));
                    ui.add_space(8.0);
                    ui.label(RichText::new("ID ĐỐI TÁC").color(MUTED).size(11.0));
                    let r1 = ui.add(egui::TextEdit::singleline(&mut self.partner_id).hint_text("123 456 789").desired_width(f32::INFINITY).font(egui::TextStyle::Heading));
                    ui.label(RichText::new("MẬT KHẨU").color(MUTED).size(11.0));
                    let r2 = ui.add(egui::TextEdit::singleline(&mut self.partner_pass).password(true).hint_text("Mật khẩu").desired_width(f32::INFINITY).font(egui::TextStyle::Heading));
                    ui.add_space(8.0);
                    let enter = (r1.lost_focus() || r2.lost_focus()) && ui.input(|i| i.key_pressed(Key::Enter));
                    let btn = egui::Button::new(RichText::new(if self.connecting { "Đang kết nối…" } else { "Kết nối" }).strong().size(15.0).color(Color32::WHITE))
                        .fill(BLUE)
                        .min_size(egui::vec2(ui.available_width(), 38.0));
                    if (ui.add_enabled(!self.connecting, btn).clicked() || enter) && !self.connecting {
                        self.connect();
                    }
                    if !self.error.is_empty() {
                        ui.label(RichText::new(&self.error).color(Color32::from_rgb(248, 113, 113)));
                    }
                });
            });

            ui.add_space(12.0);
            ui.collapsing(RichText::new("Cài đặt máy chủ").color(MUTED), |ui| {
                ui.label(RichText::new("Để trống = tự động lấy địa chỉ máy chủ mới nhất từ GitHub.").color(MUTED).size(12.0));
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.server_override).hint_text("wss://… (tuỳ chọn)").desired_width(420.0));
                    if ui.button("Lưu và kết nối lại").clicked() {
                        config::save_server_override(&self.server_override);
                        let _ = self.cmd.send(UiCmd::Reconnect);
                    }
                });
            });
            let _ = self.show_settings;
        });
    }

    // ---------------- View / control screen ----------------
    fn ui_viewer(&mut self, root: &mut egui::Ui) {
        let ctx = &root.ctx().clone();
        let (peer, state) = match &self.mode {
            Mode::Viewer { peer, state } => (peer.clone(), state.clone()),
            _ => return,
        };
        if let Some(frame) = self.shared.frame.lock().unwrap().take() {
            let img = egui::ColorImage::from_rgba_unmultiplied([frame.width, frame.height], &frame.rgba);
            self.video_size = egui::vec2(frame.width as f32, frame.height as f32);
            match &mut self.texture {
                Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                None => self.texture = Some(ctx.load_texture("remote", img, egui::TextureOptions::LINEAR)),
            }
        }

        let mut disconnect = false;
        egui::Panel::top("toolbar").frame(egui::Frame::new().fill(CARD).inner_margin(6.0)).show(root, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("Đang điều khiển {}", format_id(&peer))).strong());
                ui.label(RichText::new(&state).color(MUTED));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(egui::Button::new(RichText::new("Ngắt kết nối").color(Color32::WHITE)).fill(RED)).clicked() {
                        disconnect = true;
                    }
                    let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                    if ui.button(if full { "Thoát toàn màn hình" } else { "Toàn màn hình" }).clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
                    }
                });
            });
        });

        egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::BLACK)).show(root, |ui| {
            let avail = ui.available_rect_before_wrap();
            let (resp_rect, resp) = {
                let r = ui.allocate_rect(avail, egui::Sense::click_and_drag());
                (avail, r)
            };
            // Keep keyboard focus in the video area (Tab, arrows, Esc are sent to the other machine)
            resp.request_focus();
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(resp.id, egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true });
            });

            let Some(tex) = &self.texture else {
                ui.painter().text(resp_rect.center(), egui::Align2::CENTER_CENTER, &state, egui::FontId::proportional(18.0), MUTED);
                return;
            };
            let scale = (avail.width() / self.video_size.x).min(avail.height() / self.video_size.y);
            let size = self.video_size * scale;
            let rect = egui::Rect::from_center_size(avail.center(), size);
            ui.painter().image(tex.id(), rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
            // Enable the OS input method (Vietnamese typing via Unikey/ibus/fcitx) while controlling
            if resp.has_focus() {
                let cursor = ctx.input(|i| i.pointer.hover_pos()).filter(|p| rect.contains(*p)).unwrap_or(rect.center());
                ctx.output_mut(|o| {
                    o.ime = Some(egui::output::IMEOutput {
                        purpose: egui::IMEPurpose::Normal,
                        rect,
                        cursor_rect: egui::Rect::from_min_size(cursor, egui::vec2(1.0, 16.0)),
                        should_interrupt_composition: false,
                    });
                });
            }
            self.capture_input(ctx, rect);
        });

        if disconnect {
            self.release_viewer_keys();
            let _ = self.cmd.send(UiCmd::Disconnect);
        }
    }

    fn capture_input(&mut self, ctx: &egui::Context, rect: egui::Rect) {
        let norm = |p: egui::Pos2| -> Option<(f32, f32)> {
            let x = (p.x - rect.left()) / rect.width();
            let y = (p.y - rect.top()) / rect.height();
            (0.0..=1.0).contains(&x).then_some(())?;
            (0.0..=1.0).contains(&y).then_some((x, y))
        };
        let (events, mods, hover) = ctx.input(|i| (i.events.clone(), i.modifiers, i.pointer.hover_pos()));

        // Modifier keys: send press/release when their state changes
        let prev = self.last_mods;
        for (now, before, name) in [
            (mods.ctrl, prev.ctrl, "Ctrl"),
            (mods.shift, prev.shift, "Shift"),
            (mods.alt, prev.alt, "Alt"),
            (mods.mac_cmd, prev.mac_cmd, "Meta"),
        ] {
            if now != before {
                self.send_input(Input::Key { k: name.into(), down: now });
            }
        }
        self.last_mods = mods;
        let combo = mods.ctrl || mods.alt || mods.mac_cmd;

        if let Some((x, y)) = hover.and_then(norm) {
            if self.last_pointer != Some((x, y)) {
                self.last_pointer = Some((x, y));
                self.send_input(Input::Move { x, y });
            }
        }

        for ev in events {
            match ev {
                egui::Event::PointerButton { pos, button, pressed, .. } => {
                    let Some((x, y)) = norm(pos) else { continue };
                    let b = match button {
                        egui::PointerButton::Primary => 0,
                        egui::PointerButton::Secondary => 1,
                        egui::PointerButton::Middle => 2,
                        _ => continue,
                    };
                    self.send_input(Input::Button { b, down: pressed, x, y });
                }
                egui::Event::MouseWheel { delta, unit, .. } => {
                    let k = match unit {
                        egui::MouseWheelUnit::Point => 1.0,
                        egui::MouseWheelUnit::Line => 50.0,
                        egui::MouseWheelUnit::Page => 400.0,
                    };
                    self.send_input(Input::Wheel { dx: delta.x * k, dy: delta.y * k });
                }
                egui::Event::Text(s) => {
                    if !combo {
                        self.send_input(Input::Text { s });
                    }
                }
                // Input method (IME): committed text, e.g. "việt" from ibus-unikey
                egui::Event::Ime(egui::ImeEvent::Commit(s)) => {
                    if !s.is_empty() {
                        self.send_input(Input::Text { s });
                    }
                }
                egui::Event::Ime(egui::ImeEvent::DeleteSurrounding { before_chars, .. }) => {
                    for _ in 0..before_chars.min(64) {
                        self.tap("Backspace");
                    }
                }
                egui::Event::Copy => self.tap("c"),
                egui::Event::Cut => self.tap("x"),
                // Paste: send the clipboard (text or image) to the other machine, then press Ctrl+V there
                egui::Event::Paste(_) | egui::Event::PasteImage(_) => {
                    let _ = self.cmd.send(UiCmd::Paste);
                }
                egui::Event::Key { key, pressed, .. } => {
                    let name = key.name();
                    let printable = name.chars().count() == 1 || key == Key::Space;
                    // Regular characters were already sent via Event::Text; only send keys with Ctrl/Alt/Cmd
                    if printable && !combo {
                        continue;
                    }
                    let k = if name.chars().count() == 1 { name.to_lowercase() } else { name.to_string() };
                    self.send_input(Input::Key { k, down: pressed });
                }
                _ => {}
            }
        }
    }

    fn tap(&self, k: &str) {
        self.send_input(Input::Key { k: k.into(), down: true });
        self.send_input(Input::Key { k: k.into(), down: false });
    }

    fn ui_host_banner(&mut self, root: &mut egui::Ui) {
        let Some(peer) = self.hosting.clone() else { return };
        egui::Panel::top("host").frame(egui::Frame::new().fill(Color32::from_rgb(127, 29, 29)).inner_margin(6.0)).show(root, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("● Máy của bạn đang được điều khiển bởi {}", format_id(&peer))).color(Color32::WHITE).strong());
                if ui.add(egui::Button::new(RichText::new("Ngắt kết nối").color(Color32::WHITE)).fill(RED)).clicked() {
                    let _ = self.cmd.send(UiCmd::Disconnect);
                }
            });
        });
    }
}

fn card(ui: &mut egui::Ui, width: f32, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(CARD)
        .stroke(egui::Stroke::new(1.0, Color32::from_rgb(37, 42, 53)))
        .corner_radius(12.0)
        .inner_margin(18.0)
        .show(ui, |ui| {
            ui.set_width(width - 36.0);
            ui.set_min_height(300.0);
            ui.vertical(add);
        });
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.handle_events();
        self.ui_host_banner(ui);
        match self.mode {
            Mode::Home => self.ui_home(ui),
            Mode::Viewer { .. } => self.ui_viewer(ui),
        }
    }
}
