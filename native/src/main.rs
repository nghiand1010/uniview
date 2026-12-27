#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]
//! Uniview – free remote desktop control (Rust version).

mod auth;
#[cfg(test)]
mod bench;
mod browse;
mod chat;
mod clipboard;
mod codec;
#[cfg(windows)]
mod codec_win;
mod config;
mod convert;
mod core;
mod diag;
mod files;
mod i18n;
mod inject;
mod keys;
#[cfg(debug_assertions)]
mod netsim;
mod proto;
mod screen;
mod stream;
mod transport;
mod tunnel;
mod update;
mod video;

use crate::core::{CoreEvent, Shared, UiCmd};
use crate::i18n::{t, tf, Lang, K};
use egui::{Color32, Key, Modifiers, RichText, Vec2};
use proto::{Control, Input};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use tokio::sync::mpsc::UnboundedSender;

const BG: Color32 = Color32::from_rgb(15, 17, 21);
const CARD: Color32 = Color32::from_rgb(23, 26, 33);
const MUTED: Color32 = Color32::from_rgb(139, 147, 163);
const BLUE: Color32 = Color32::from_rgb(59, 130, 246);
const RED: Color32 = Color32::from_rgb(220, 38, 38);
const GREEN: Color32 = Color32::from_rgb(34, 197, 94);
const YELLOW: Color32 = Color32::from_rgb(251, 191, 36);

fn main() -> eframe::Result<()> {
    // Versions before 0.3 were Vietnamese-only: keep Vietnamese for people upgrading (they already have an ID)
    let saved = config::load_lang().or_else(|| config::load_id().map(|_| "vi".to_string()));
    i18n::set(i18n::detect(saved));
    diag::init();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Uniview")
            .with_inner_size([960.0, 600.0])
            .with_min_inner_size([720.0, 480.0]),
        ..Default::default()
    };
    let result = eframe::run_native("Uniview", options, Box::new(|cc| Ok(Box::new(App::new(cc)))));
    if let Err(e) = &result {
        // Usually no OpenGL 2: a missing or very old graphics driver, or some virtual machines
        diag::fail(&format!("{e}\n\n{}", t(K::NoGraphics)));
    }
    result
}

fn format_id(id: &str) -> String {
    id.chars()
        .collect::<Vec<_>>()
        .chunks(3)
        .map(|c| c.iter().collect::<String>())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Load system fonts: a Latin/Vietnamese/Cyrillic font first, then CJK fonts as fallbacks.
/// CJK fonts are large, so only the ones needed are loaded: the current language's,
/// or all of them once the language picker is opened (to show the language names).
fn setup_fonts(ctx: &egui::Context, lang: Lang, all_cjk: bool) {
    const MAIN: &[&str] = &[
        "C:\\Windows\\Fonts\\segoeui.ttf",
        "/System/Library/Fonts/Supplemental/Arial.ttf",
        "/Library/Fonts/Arial.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
    ];
    const NOTO_CJK: &[&str] = &[
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
        "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
    ];
    let cjk = |l: Lang| -> Vec<&'static str> {
        let own: &[&str] = match l {
            Lang::Zh => &["C:\\Windows\\Fonts\\msyh.ttc", "C:\\Windows\\Fonts\\simsun.ttc", "/System/Library/Fonts/Hiragino Sans GB.ttc"],
            Lang::Ja => &["C:\\Windows\\Fonts\\YuGothM.ttc", "C:\\Windows\\Fonts\\meiryo.ttc", "C:\\Windows\\Fonts\\msgothic.ttc", "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc"],
            Lang::Ko => &["C:\\Windows\\Fonts\\malgun.ttf", "C:\\Windows\\Fonts\\gulim.ttc", "/System/Library/Fonts/AppleSDGothicNeo.ttc"],
            _ => &[],
        };
        own.iter().chain(NOTO_CJK).copied().collect()
    };

    let mut fonts = egui::FontDefinitions::default();
    let mut add = |name: String, path: &str, first: bool| -> bool {
        let Ok(bytes) = std::fs::read(path) else { return false };
        fonts.font_data.insert(name.clone(), egui::FontData::from_owned(bytes).into());
        for fam in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            let list = fonts.families.entry(fam).or_default();
            if first {
                list.insert(0, name.clone());
            } else {
                list.push(name.clone());
            }
        }
        true
    };
    MAIN.iter().any(|p| add("system".into(), p, true));

    // The current language's CJK font goes first among the fallbacks (right glyph shapes for ja/zh/ko)
    let mut wanted: Vec<Lang> = Vec::new();
    if lang.is_cjk() {
        wanted.push(lang);
    }
    if all_cjk {
        wanted.extend([Lang::Zh, Lang::Ja, Lang::Ko].into_iter().filter(|l| *l != lang));
    }
    let mut loaded: Vec<&str> = Vec::new();
    for l in wanted {
        if let Some(path) = cjk(l).into_iter().find(|p| std::path::Path::new(p).exists()) {
            if !loaded.contains(&path) && add(format!("cjk-{}", l.code()), path, false) {
                loaded.push(path);
            }
        }
    }
    ctx.set_fonts(fonts);
}

/// Extract (ID, password) from an invite line such as "Uniview ID: 123 456 789  Password: abc123",
/// in any language: the ID is 9 digits (possibly in groups), the password is the last 6-character
/// token made of lowercase letters and digits. Returns None for plain IDs.
fn parse_invite(text: &str) -> Option<(String, String)> {
    let tokens: Vec<&str> = text.split(|c: char| !c.is_ascii_alphanumeric()).filter(|t| !t.is_empty()).collect();
    let mut id = String::new();
    let mut id_end = None;
    for (i, tok) in tokens.iter().enumerate() {
        if tok.chars().all(|c| c.is_ascii_digit()) && id.len() + tok.len() <= 9 {
            id.push_str(tok);
            if id.len() == 9 {
                id_end = Some(i);
                break;
            }
        } else {
            id.clear();
        }
    }
    let id_end = id_end?;
    let pw = tokens[id_end + 1..]
        .iter()
        .rev()
        .find(|t| t.len() == 6 && t.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()))?;
    Some((id, pw.to_string()))
}

enum Mode {
    Home,
    Viewer { peer: String, state: String },
}

/// Someone with the right password is waiting for permission to connect.
struct AskDialog {
    /// The password did not pass through the server
    secure: bool,
    files: bool,
    browse: bool,
    ask: u64,
    peer: String,
    since: std::time::Instant,
    timeout: std::time::Duration,
}

struct App {
    shared: Arc<Shared>,
    cmd: UnboundedSender<UiCmd>,
    events: mpsc::Receiver<CoreEvent>,
    my_id: Option<String>,
    server_text: String,
    server_ok: bool,
    /// A newer version to download, once one is found
    update: Arc<Mutex<Option<String>>>,
    partner_id: String,
    partner_pass: String,
    connecting: bool,
    error: String,
    mode: Mode,
    hosting: Option<String>,
    ask: Option<AskDialog>,
    /// (ID, password): the other machine runs an old version, which would have to be sent the password itself
    old_host: Option<(String, String)>,
    /// What the user allowed in the dialog for the session about to start: control (or only viewing), files, all folders
    granted: Option<(bool, bool, bool)>,
    /// The same settings to go back to after a session with its own choice
    allowed_before: Option<(bool, bool, bool)>,
    connecting_since: std::time::Instant,
    pointer_moved: std::time::Instant,
    /// Prefer sharp over fluent video
    sharp: bool,
    show_stats: bool,
    /// Catches Alt+Tab, the Windows key and so on during a session
    #[cfg(windows)]
    hook: Option<keys::Hook>,
    system_keys: bool,
    /// Pressed keys that were caught by the hook
    held: std::collections::BTreeSet<&'static str>,
    /// Mouse buttons pressed on the other computer
    held_buttons: [bool; 3],
    show_files: bool,
    show_browser: bool,
    browser: Browser,
    show_chat: bool,
    /// Message being written
    chat_text: String,
    /// The keyboard was used for the chat in the last frame
    chatting: bool,
    /// Number of unread messages when last looked: more of them open the chat
    chat_unread: usize,
    /// Number of files known when the list was last shown: new ones open it
    files_seen: usize,
    texture: Option<egui::TextureHandle>,
    video_size: Vec2,
    last_mods: Modifiers,
    last_pointer: Option<(f32, f32)>,
    show_settings: bool,
    /// Testing: UNIVIEW_CONNECT=ID:PASSWORD auto-connects once ready
    auto_connect: Option<(String, String)>,
    server_override: String,
    /// All CJK fonts loaded (needed to show language names in the picker)
    all_cjk_fonts: bool,
    /// Which copy button was clicked last, and when
    copied: Option<(u8, std::time::Instant)>,
    /// Arrival times of recent video frames (for the fps counter)
    frame_times: std::collections::VecDeque<std::time::Instant>,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        // Testing: what people see when the program fails. Not in released builds.
        #[cfg(debug_assertions)]
        if std::env::var_os("UNIVIEW_TEST_PANIC").is_some() {
            panic!("test panic");
        }
        let lang = i18n::current();
        setup_fonts(&cc.egui_ctx, lang, false);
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
            password: Mutex::new(std::env::var("UNIVIEW_PASSWORD").unwrap_or_else(|_| config::new_password())),
            ask_first: AtomicBool::new(config::load_flag("ask_first", true)),
            // A password fixed through the environment stays fixed unless the user says otherwise
            rotate_password: AtomicBool::new(config::load_flag("rotate_password", std::env::var_os("UNIVIEW_PASSWORD").is_none())),
            allow_control: AtomicBool::new(std::env::var_os("UNIVIEW_VIEW_ONLY").is_none()),
            canvas: Arc::default(),
            stats: Arc::default(),
            cursor: Mutex::default(),
            encoder: Mutex::default(),
            access: Mutex::default(),
            screens: Mutex::default(),
            screen: AtomicU32::new(0),
            allow_files: AtomicBool::new(config::load_flag("allow_files", true)),
            allow_browse: AtomicBool::new(config::load_flag("allow_browse", false)),
            files: {
                let ctx = cc.egui_ctx.clone();
                files::Files::new(move || ctx.request_repaint())
            },
            chat: {
                let ctx = cc.egui_ctx.clone();
                chat::Chat::new(move || ctx.request_repaint())
            },
            relayed: Arc::default(),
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
            server_text: t(K::Starting).into(),
            server_ok: false,
            update: update::watch(cc.egui_ctx.clone()),
            partner_id: String::new(),
            partner_pass: String::new(),
            connecting: false,
            error: String::new(),
            mode: Mode::Home,
            hosting: None,
            ask: None,
            old_host: None,
            granted: None,
            allowed_before: None,
            connecting_since: std::time::Instant::now(),
            pointer_moved: std::time::Instant::now(),
            sharp: config::load_flag("sharp", false),
            show_stats: std::env::var_os("UNIVIEW_STATS").is_some(),
            #[cfg(windows)]
            hook: None,
            system_keys: config::load_flag("system_keys", true),
            held: Default::default(),
            held_buttons: [false; 3],
            show_files: false,
            show_browser: false,
            browser: Browser::default(),
            show_chat: false,
            chat_text: String::new(),
            chatting: false,
            chat_unread: 0,
            files_seen: 0,
            texture: None,
            video_size: Vec2::ZERO,
            last_mods: Modifiers::NONE,
            last_pointer: None,
            show_settings: false,
            auto_connect: std::env::var("UNIVIEW_CONNECT").ok().and_then(|v| v.split_once(':').map(|(a, b)| (a.to_string(), b.to_string()))),
            server_override: config::load_server_override(),
            all_cjk_fonts: false,
            copied: None,
            frame_times: std::collections::VecDeque::new(),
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
                CoreEvent::OldHost { id, password } => {
                    log::warn!("{id} runs an old version");
                    self.connecting = false;
                    self.old_host = Some((id, password));
                }
                CoreEvent::ViewerStarted(peer) => {
                    self.connecting = false;
                    self.error.clear();
                    self.texture = None;
                    #[cfg(windows)]
                    {
                        self.hook = keys::Hook::new(&self.shared.ctx);
                    }
                    self.mode = Mode::Viewer { peer, state: t(K::StConnecting).into() };
                }
                CoreEvent::ViewerState(s) => {
                    log::info!("viewer state: {s}");
                    if let Mode::Viewer { state, .. } = &mut self.mode {
                        *state = s;
                    }
                }
                CoreEvent::Ask { ask, peer, timeout, secure } => {
                    log::info!("{peer} asks to connect");
                    self.ask = Some(AskDialog { secure, files: self.shared.allow_files.load(Ordering::Relaxed), browse: self.shared.allow_browse.load(Ordering::Relaxed), ask, peer, since: std::time::Instant::now(), timeout });
                    let ctx = &self.shared.ctx;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Critical));
                }
                CoreEvent::AskGone => {
                    log::info!("question withdrawn");
                    self.ask = None;
                    self.granted = None; // answered too late
                }
                CoreEvent::HostStarted(peer) => {
                    log::info!("hosting for {peer}");
                    if let Some((control, files, browse)) = self.granted.take() {
                        let s = &self.shared;
                        let set = |flag: &AtomicBool, on| flag.swap(on, Ordering::Relaxed);
                        self.allowed_before = Some((set(&s.allow_control, control), set(&s.allow_files, files), set(&s.allow_browse, browse)));
                    }
                    self.error.clear();
                    self.hosting = Some(peer);
                }
                CoreEvent::SessionEnded(reason) => {
                    log::info!("session ended: {reason:?}");
                    self.release_viewer_keys();
                    #[cfg(windows)]
                    {
                        self.hook = None;
                    }
                    self.mode = Mode::Home;
                    self.hosting = None;
                    self.show_chat = false;
                    self.chat_text.clear();
                    self.show_browser = false;
                    if let Some((control, files, browse)) = self.allowed_before.take() {
                        self.shared.allow_browse.store(browse, Ordering::Relaxed);
                        self.shared.allow_control.store(control, Ordering::Relaxed);
                        self.shared.allow_files.store(files, Ordering::Relaxed);
                    }
                    self.connecting = false;
                    self.texture = None;
                    if let Some(r) = reason {
                        self.error = r;
                    }
                }
            }
        }
    }

    fn send_input(&self, mut ev: Input) {
        if let Input::Key { k, .. } = &mut ev {
            let there = self.shared.access.lock().unwrap().as_ref().map(|a| a.os == "macos");
            let here = cfg!(target_os = "macos");
            *k = keys::translate(k, here, there.unwrap_or(here)).into();
        }
        let _ = self.cmd.send(UiCmd::Input(ev));
    }

    /// Press several keys together on the other computer.
    fn chord(&self, names: &[&str]) {
        names.iter().for_each(|k| self.send_input(Input::Key { k: k.to_string(), down: true }));
        names.iter().rev().for_each(|k| self.send_input(Input::Key { k: k.to_string(), down: false }));
    }

    fn release_viewer_keys(&mut self) {
        let m = self.last_mods;
        for (on, name) in [(m.ctrl, "Ctrl"), (m.shift, "Shift"), (m.alt, "Alt"), (m.mac_cmd, "Meta")] {
            if on {
                self.send_input(Input::Key { k: name.into(), down: false });
            }
        }
        self.last_mods = Modifiers::NONE;
        for k in std::mem::take(&mut self.held) {
            self.send_input(Input::Key { k: k.into(), down: false });
        }
        let (x, y) = self.last_pointer.unwrap_or_default();
        for (b, held) in std::mem::take(&mut self.held_buttons).into_iter().enumerate() {
            if held {
                self.send_input(Input::Button { b: b as u8, down: false, x, y });
            }
        }
    }

    fn connect(&mut self) {
        let id: String = self.partner_id.chars().filter(|c| c.is_ascii_digit()).collect();
        self.error.clear();
        if id.len() != 9 {
            self.error = t(K::IdMust9).into();
            return;
        }
        if Some(&id) == self.my_id.as_ref() {
            self.error = t(K::NotSelf).into();
            return;
        }
        if !self.server_ok {
            self.error = t(K::NoServer).into();
            return;
        }
        self.connecting = true;
        self.connecting_since = std::time::Instant::now();
        let _ = self.cmd.send(UiCmd::Connect { id, password: self.partner_pass.trim().to_string(), plain: false });
    }

    // ---------------- Main screen ----------------
    fn ui_home(&mut self, root: &mut egui::Ui) {
        egui::Panel::bottom("status").frame(egui::Frame::new().fill(Color32::from_rgb(19, 22, 28)).inner_margin(8.0)).show(root, |ui| {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                ui.painter().circle_filled(rect.center(), 4.0, if self.server_ok { GREEN } else { Color32::from_rgb(245, 158, 11) });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(format!("v{}", update::current())).color(MUTED).size(12.0));
                    if let Some(version) = &*self.update.lock().unwrap() {
                        ui.hyperlink_to(RichText::new(tf(K::NewVersion, &[version])).color(YELLOW).size(13.0), update::DOWNLOAD_PAGE);
                    }
                    // Last, in the space that is left: messages about the server can be long
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let text = if self.server_ok { t(K::Ready) } else { self.server_text.as_str() };
                        ui.add(egui::Label::new(RichText::new(text).color(MUTED).size(12.0)).truncate());
                    });
                });
            });
        });

        egui::CentralPanel::default().show(root, |ui| {
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Uniview").size(24.0).strong());
                ui.label(RichText::new(t(K::Tagline)).color(MUTED));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| self.language_picker(ui));
            });
            ui.add_space(12.0);

            let w = (ui.available_width() - 16.0) / 2.0;
            ui.horizontal_top(|ui| {
                card(ui, w, |ui| {
                    ui.label(RichText::new(t(K::AllowTitle)).size(17.0).strong());
                    ui.label(RichText::new(t(K::AllowDesc)).color(MUTED));
                    ui.add_space(8.0);
                    ui.label(RichText::new(t(K::YourId)).color(MUTED).size(11.0));
                    let pass = self.shared.password.lock().unwrap().clone();
                    ui.horizontal(|ui| {
                        let id = self.my_id.as_deref().map(format_id).unwrap_or_else(|| "— — —".into());
                        ui.label(RichText::new(id).size(30.0).strong());
                        if let Some(id) = self.my_id.clone() {
                            self.copy_button(ui, 1, id);
                        }
                    });
                    ui.add_space(4.0);
                    ui.label(RichText::new(t(K::PasswordLabel)).color(MUTED).size(11.0));
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&pass).size(26.0).strong().monospace());
                        self.copy_button(ui, 2, pass.clone());
                        if ui.button(t(K::NewPw)).on_hover_text(t(K::NewPwHint)).clicked() {
                            *self.shared.password.lock().unwrap() = config::new_password();
                        }
                    });
                    if let Some(id) = self.my_id.clone() {
                        // One line to send by chat; pasting it into the partner ID field fills both fields
                        self.copy_button(ui, 3, tf(K::Invite, &[&format_id(&id), &pass]));
                    }
                    ui.add_space(8.0);
                    let mut allow = self.shared.allow_control.load(Ordering::Relaxed);
                    if ui.checkbox(&mut allow, t(K::AllowControl)).changed() {
                        self.shared.allow_control.store(allow, Ordering::Relaxed);
                    }
                    for (flag, name, text) in [
                        (&self.shared.allow_files, "allow_files", K::AllowFiles),
                        (&self.shared.allow_browse, "allow_browse", K::AllowBrowse),
                        (&self.shared.ask_first, "ask_first", K::AskSetting),
                        (&self.shared.rotate_password, "rotate_password", K::RotateSetting),
                    ] {
                        let mut on = flag.load(Ordering::Relaxed);
                        let possible = text != K::AllowBrowse || self.shared.allow_files.load(Ordering::Relaxed);
                        if ui.add_enabled(possible, egui::Checkbox::new(&mut on, t(text))).changed() {
                            flag.store(on, Ordering::Relaxed);
                            config::save_flag(name, on);
                        }
                    }
                    if cfg!(target_os = "macos") {
                        ui.label(RichText::new(t(K::MacPerm)).color(YELLOW).size(12.0));
                    }
                    if cfg!(target_os = "linux") && std::env::var("XDG_SESSION_TYPE").map(|s| s == "wayland").unwrap_or(false) {
                        ui.label(RichText::new(t(K::Wayland)).color(YELLOW).size(12.0));
                    }
                });
                card(ui, w, |ui| {
                    ui.label(RichText::new(t(K::ControlTitle)).size(17.0).strong());
                    ui.label(RichText::new(t(K::ControlDesc)).color(MUTED));
                    ui.add_space(8.0);
                    ui.label(RichText::new(t(K::PartnerId)).color(MUTED).size(11.0));
                    let r1 = ui.add(egui::TextEdit::singleline(&mut self.partner_id).hint_text("123 456 789").desired_width(f32::INFINITY).font(egui::TextStyle::Heading));
                    ui.label(RichText::new(t(K::PasswordLabel)).color(MUTED).size(11.0));
                    let r2 = ui.add(egui::TextEdit::singleline(&mut self.partner_pass).password(true).hint_text(t(K::PasswordHint)).desired_width(f32::INFINITY).font(egui::TextStyle::Heading));
                    ui.add_space(8.0);
                    // Pasted a whole invite ("Uniview ID: 123 456 789  Password: abc123") into either field
                    if r1.changed() || r2.changed() {
                        for text in [self.partner_id.clone(), self.partner_pass.clone()] {
                            if let Some((id, pw)) = parse_invite(&text) {
                                self.partner_id = format_id(&id);
                                self.partner_pass = pw;
                            }
                        }
                    }
                    let enter = (r1.lost_focus() || r2.lost_focus()) && ui.input(|i| i.key_pressed(Key::Enter));
                    let btn = egui::Button::new(RichText::new(if self.connecting { t(K::Connecting) } else { t(K::Connect) }).strong().size(15.0).color(Color32::WHITE))
                        .fill(BLUE)
                        .min_size(egui::vec2(ui.available_width(), 38.0));
                    if (ui.add_enabled(!self.connecting, btn).clicked() || enter) && !self.connecting {
                        self.connect();
                    }
                    // No quick answer: the other computer is probably asking its user
                    if self.connecting {
                        if self.connecting_since.elapsed().as_secs() >= 2 {
                            ui.label(RichText::new(t(K::WaitAccept)).color(MUTED));
                        } else {
                            ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
                        }
                    }
                    if !self.error.is_empty() {
                        ui.label(RichText::new(&self.error).color(Color32::from_rgb(248, 113, 113)));
                    }
                });
            });

            ui.add_space(12.0);
            ui.collapsing(RichText::new(t(K::ServerSettings)).color(MUTED), |ui| {
                ui.label(RichText::new(t(K::ServerHint)).color(MUTED).size(12.0));
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.server_override).hint_text(t(K::Optional)).desired_width(420.0));
                    if ui.button(t(K::SaveReconnect)).clicked() {
                        config::save_server_override(&self.server_override);
                        let _ = self.cmd.send(UiCmd::Reconnect);
                    }
                });
            });
            let _ = self.show_settings;
        });
    }

    // ---------------- View / control screen ----------------
    /// Upload the rows of the remote screen that changed.
    fn update_texture(&mut self, ctx: &egui::Context) {
        let mut c = self.shared.canvas.lock().unwrap();
        let (w, h) = (c.grid.w, c.grid.h);
        if w == 0 {
            return;
        }
        let fresh = self.texture.as_ref().is_none_or(|t| t.resolution() != [w, h]);
        let (from, to) = match c.dirty.take() {
            _ if fresh => (0, h),
            Some(d) => d,
            None => return,
        };
        // Opaque pixels: premultiplied == unmultiplied, so no per-pixel conversion needed
        let img = egui::ColorImage::from_rgba_premultiplied([w, to - from], &c.rgba[from * w * 4..to * w * 4]);
        drop(c);
        match &mut self.texture {
            Some(t) if !fresh => t.set_partial([0, from], img, egui::TextureOptions::LINEAR),
            _ => self.texture = Some(ctx.load_texture("remote", img, egui::TextureOptions::LINEAR)),
        }
        self.video_size = egui::vec2(w as f32, h as f32);
        self.frame_times.push_back(std::time::Instant::now());
    }

    fn ui_viewer(&mut self, root: &mut egui::Ui) {
        let ctx = &root.ctx().clone();
        let (peer, state) = match &self.mode {
            Mode::Viewer { peer, state } => (peer.clone(), state.clone()),
            _ => return,
        };
        self.update_texture(ctx);

        let mut disconnect = false;
        egui::Panel::top("toolbar").frame(egui::Frame::new().fill(CARD).inner_margin(6.0)).show(root, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(tf(K::Controlling, &[&format_id(&peer)])).strong());
                ui.label(RichText::new(&state).color(MUTED));
                while self.frame_times.front().is_some_and(|t| t.elapsed().as_secs_f32() > 1.0) {
                    self.frame_times.pop_front();
                }
                if ui.selectable_label(self.show_stats, RichText::new(format!("{} fps", self.frame_times.len())).monospace()).clicked() {
                    self.show_stats = !self.show_stats;
                }
                let before = self.sharp;
                ui.selectable_value(&mut self.sharp, false, t(K::Smooth));
                ui.selectable_value(&mut self.sharp, true, t(K::Sharp));
                if self.sharp != before {
                    config::save_flag("sharp", self.sharp);
                    let _ = self.cmd.send(UiCmd::Control(Control::Quality { sharp: self.sharp }));
                }
                self.screen_picker(ui);
                self.keys_menu(ui);
                self.files_button(ui);
                self.chat_button(ui);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(egui::Button::new(RichText::new(t(K::Disconnect)).color(Color32::WHITE)).fill(RED)).clicked() {
                        disconnect = true;
                    }
                    let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                    if ui.button(if full { t(K::ExitFullscreen) } else { t(K::Fullscreen) }).clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
                    }
                });
            });
        });

        // While a chat message is being written, the keyboard belongs to it. Also in the frame in which the text field
        // loses the focus: the Esc or Tab that did it (before we get here) is not meant for the other computer.
        self.ui_chat(root);
        let chatting = ctx.memory(|m| m.has_focus(chat_field()));
        let was_chatting = std::mem::replace(&mut self.chatting, chatting);

        egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::BLACK)).show(root, |ui| {
            let avail = ui.available_rect_before_wrap();
            let (resp_rect, resp) = {
                let r = ui.allocate_rect(avail, egui::Sense::click_and_drag());
                (avail, r)
            };
            // Keep keyboard focus in the video area (Tab, arrows, Esc are sent to the other machine)
            if !chatting {
                resp.request_focus();
                ui.memory_mut(|m| {
                    m.set_focus_lock_filter(resp.id, egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true });
                });
            }

            let Some(tex) = &self.texture else {
                ui.painter().text(resp_rect.center(), egui::Align2::CENTER_CENTER, &state, egui::FontId::proportional(18.0), MUTED);
                return;
            };
            let scale = (avail.width() / self.video_size.x).min(avail.height() / self.video_size.y);
            // Never between two pixels of our screen, and without scaling if that nearly fits: sharper text
            let ppp = ctx.pixels_per_point();
            let scale = if (1.0..1.02).contains(&(scale * ppp)) { 1.0 / ppp } else { scale };
            let size = self.video_size * scale;
            let corner = avail.center() - size / 2.0;
            let rect = egui::Rect::from_min_size(egui::pos2((corner.x * ppp).round() / ppp, (corner.y * ppp).round() / ppp), size);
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
            self.capture_input(ctx, rect, ui.layer_id(), !was_chatting && !chatting);
            self.remote_pointer(ctx, ui, rect);
            if self.show_stats {
                self.ui_stats(ui, rect);
            }
        });

        if disconnect {
            self.release_viewer_keys();
            let _ = self.cmd.send(UiCmd::Disconnect);
        }
    }

    /// Our own pointer takes the shape of the remote one. If the remote pointer is somewhere else (moved by the
    /// person there, or we may only watch), it is drawn as well.
    fn remote_pointer(&mut self, ctx: &egui::Context, ui: &egui::Ui, rect: egui::Rect) {
        let Some((x, y, icon)) = self.shared.cursor.lock().unwrap().clone() else { return };
        let here = ctx.input(|i| i.pointer.hover_pos()).filter(|p| rect.contains(*p));
        let there = rect.min + egui::vec2(x * rect.width(), y * rect.height());
        let ours = here.is_some_and(|p| p.distance(there) < 8.0) || self.pointer_moved.elapsed().as_millis() < 400;
        if ours {
            if here.is_some() {
                use egui::CursorIcon::*;
                ctx.set_cursor_icon(match icon.as_str() {
                    "text" => Text,
                    "hand" => PointingHand,
                    "wait" => Wait,
                    "progress" => Progress,
                    "cross" => Crosshair,
                    "ew" => ResizeHorizontal,
                    "ns" => ResizeVertical,
                    "nwse" => ResizeNwSe,
                    "nesw" => ResizeNeSw,
                    "move" => Move,
                    "no" => NotAllowed,
                    "none" => None,
                    _ => Default,
                });
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(400));
        } else if icon != "none" {
            let p = |x: f32, y: f32| there + egui::vec2(x, y);
            let shape = vec![p(0.0, 0.0), p(0.0, 16.0), p(4.5, 12.0), p(11.5, 11.5)];
            ui.painter().add(egui::Shape::convex_polygon(shape, Color32::WHITE, egui::Stroke::new(1.5, Color32::BLACK)));
        }
    }

    fn ui_stats(&self, ui: &egui::Ui, rect: egui::Rect) {
        let s = self.shared.stats.lock().unwrap().clone();
        let encoder = self.shared.encoder.lock().unwrap().clone();
        let text = format!(
            "{}x{}   {} fps\n{:.0} ms   (ping {} ms)\n{:.1} Mbps   lost {}\nvideo {:.0}%   {encoder}",
            self.video_size.x, self.video_size.y, s.fps, s.latency_ms, s.rtt_ms, s.mbps, s.lost, s.video * 100.0
        );
        let painter = ui.painter();
        let galley = painter.layout_no_wrap(text, egui::FontId::monospace(12.0), Color32::WHITE);
        let at = rect.min + egui::vec2(12.0, 12.0);
        painter.rect_filled(egui::Rect::from_min_size(at, galley.size()).expand(6.0), 4.0, Color32::from_black_alpha(180));
        painter.galley(at, galley, Color32::WHITE);
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
    }

    fn screen_picker(&mut self, ui: &mut egui::Ui) {
        let (list, current) = self.shared.screens.lock().unwrap().clone();
        if list.len() < 2 {
            return;
        }
        let label = |i: usize| tf(K::ScreenN, &[&(i + 1)]);
        let mut chosen = current;
        egui::ComboBox::from_id_salt("screen")
            .selected_text(list.iter().position(|s| s.id == current).map_or_else(String::new, label))
            .show_ui(ui, |ui| {
                for (i, s) in list.iter().enumerate() {
                    let text = format!("{}{}  {}×{}  {}", label(i), if s.primary { " ★" } else { "" }, s.w, s.h, s.name);
                    ui.selectable_value(&mut chosen, s.id, text);
                }
            });
        // Testing: switch to the other screen after a few seconds
        #[cfg(debug_assertions)]
        if std::env::var_os("UNIVIEW_SWITCH_SCREEN").is_some() && self.shared.screen.load(Ordering::Relaxed) == 0 && self.connecting_since.elapsed().as_secs() >= 5 {
            chosen = list.iter().find(|s| s.id != current).map_or(0, |s| s.id);
        }
        if chosen != current && self.shared.screen.swap(chosen, Ordering::Relaxed) != chosen {
            let _ = self.cmd.send(UiCmd::Control(Control::Show { id: chosen }));
        }
    }

    /// Key combinations that this computer may not let through
    fn keys_menu(&mut self, ui: &mut egui::Ui) {
        let access = self.shared.access.lock().unwrap().clone();
        if access.as_ref().is_some_and(|a| !a.control) {
            ui.label(RichText::new(t(K::ViewOnly)).color(MUTED));
            return;
        }
        ui.menu_button(t(K::Keys), |ui| {
            for (text, names) in [
                ("Windows", &["Meta"][..]),
                ("Alt + Tab", &["Alt", "Tab"]),
                ("Alt + F4", &["Alt", "F4"]),
                ("Ctrl + Shift + Esc", &["Ctrl", "Shift", "Escape"]),
                ("Print Screen", &["PrintScreen"]),
            ] {
                if ui.button(text).clicked() {
                    self.chord(names);
                    ui.close();
                }
            }
            let possible = access.is_some_and(|a| a.os != "windows");
            let cad = ui.add_enabled(possible, egui::Button::new("Ctrl + Alt + Del")).on_disabled_hover_text(t(K::CadHint));
            if cad.clicked() {
                self.chord(&["Ctrl", "Alt", "Delete"]);
                ui.close();
            }
            if cfg!(windows) {
                ui.separator();
                if ui.checkbox(&mut self.system_keys, t(K::SystemKeys)).changed() {
                    config::save_flag("system_keys", self.system_keys);
                }
                ui.label(RichText::new(t(K::SystemKeysHint)).color(MUTED).size(12.0));
            }
        });
    }

    fn files_button(&mut self, ui: &mut egui::Ui) {
        if !self.shared.files.connected() && self.shared.files.view().is_empty() {
            return; // the other side has no file transfer
        }
        if ui.selectable_label(self.show_files, t(K::Files)).clicked() {
            self.show_files = !self.show_files;
        }
    }

    fn chat_button(&mut self, ui: &mut egui::Ui) {
        if !self.shared.chat.supported() {
            return; // no session, or the other side has no chat
        }
        let unread = self.shared.chat.unread();
        let text = if unread > 0 { RichText::new(format!("{} ({unread})", t(K::Chat))).strong().color(YELLOW) } else { RichText::new(t(K::Chat)) };
        if ui.selectable_label(self.show_chat, text).on_hover_text("Ctrl+Alt+Shift+M").clicked() {
            self.toggle_chat(ui.ctx());
        }
    }

    fn toggle_chat(&mut self, ctx: &egui::Context) {
        self.show_chat = !self.show_chat;
        ctx.memory_mut(|m| if self.show_chat { m.request_focus(chat_field()) } else { m.surrender_focus(chat_field()) });
    }

    /// New messages open the chat, but never take the keyboard away from what the user is doing.
    fn watch_chat(&mut self, ctx: &egui::Context) {
        let unread = self.shared.chat.unread();
        if unread > self.chat_unread {
            self.show_chat = true;
            if !ctx.input(|i| i.focused) {
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
            }
        }
        self.chat_unread = unread;
        // Testing: UNIVIEW_CHAT=text says something as soon as possible
        #[cfg(debug_assertions)]
        if self.shared.chat.supported() {
            if let Ok(text) = std::env::var("UNIVIEW_CHAT") {
                std::env::remove_var("UNIVIEW_CHAT");
                self.shared.chat.say(&text);
                self.show_chat = true;
            }
        }
    }

    /// Panel beside the session. Call it before the central panel.
    fn ui_chat(&mut self, root: &mut egui::Ui) {
        if !self.shared.chat.supported() {
            return;
        }
        let ctx = &root.ctx().clone();
        let shortcut = Modifiers { alt: true, ctrl: true, shift: true, command: !cfg!(target_os = "macos"), mac_cmd: false };
        if ctx.input_mut(|i| i.consume_key(shortcut, Key::M)) {
            self.toggle_chat(ctx);
        }
        if !self.show_chat {
            return;
        }
        // Read only once the user can have seen it
        if ctx.input(|i| i.focused) {
            self.shared.chat.mark_read();
            self.chat_unread = 0;
        }
        let lines = self.shared.chat.lines();
        egui::Panel::right("chat").exact_size(280.0).resizable(false).frame(egui::Frame::new().fill(CARD).inner_margin(10.0)).show(root, |ui| {
            egui::Panel::bottom("chat_input").frame(egui::Frame::new()).show(ui, |ui| {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let send = ui.button(t(K::ChatSend)).clicked();
                        let field = egui::TextEdit::singleline(&mut self.chat_text).id(chat_field()).hint_text(t(K::ChatHint)).char_limit(chat::MAX_LEN);
                        let r = ui.add(field.desired_width(ui.available_width()));
                        if send || (r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))) {
                            self.shared.chat.say(&std::mem::take(&mut self.chat_text));
                            r.request_focus();
                        }
                    });
                });
            });
            egui::CentralPanel::default().frame(egui::Frame::new()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(t(K::Chat)).size(16.0).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("×").clicked() {
                            self.toggle_chat(ctx);
                        }
                    });
                });
                if lines.is_empty() {
                    ui.label(RichText::new(t(K::ChatEmpty)).color(MUTED).size(12.0));
                }
                egui::ScrollArea::vertical().auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
                    lines.iter().for_each(|l| chat_line(ui, l));
                });
            });
        });
    }

    fn send_files(&mut self, paths: impl IntoIterator<Item = std::path::PathBuf>) {
        for p in paths {
            match self.shared.files.send(&p) {
                Ok(()) => self.error.clear(),
                Err(e) if e.kind() == std::io::ErrorKind::IsADirectory || p.is_dir() => self.error = t(K::NoFolders).into(),
                Err(e) => self.error = tf(K::FsFailed, &[&e]),
            }
            self.show_files = true;
        }
    }

    /// List of transfers, and files dropped onto the window
    fn ui_files(&mut self, ctx: &egui::Context) {
        let session = self.hosting.is_some() || matches!(self.mode, Mode::Viewer { .. });
        let connected = session && self.shared.files.connected();
        // The remote computer may not want any files
        let may_send = connected && (self.hosting.is_some() || self.shared.access.lock().unwrap().as_ref().is_none_or(|a| a.files));
        let (dropped, hovering) = ctx.input(|i| (i.raw.dropped_files.clone(), !i.raw.hovered_files.is_empty()));
        if may_send {
            self.send_files(dropped.into_iter().map(|f| f.path().to_path_buf()));
            if hovering {
                let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("drop")));
                let all = ctx.content_rect();
                p.rect_filled(all, 0.0, Color32::from_black_alpha(170));
                p.text(all.center(), egui::Align2::CENTER_CENTER, t(K::DropHere), egui::FontId::proportional(24.0), Color32::WHITE);
            }
            // Testing: send a file as soon as possible
            #[cfg(debug_assertions)]
            if let Some(p) = std::env::var_os("UNIVIEW_SEND") {
                std::env::remove_var("UNIVIEW_SEND");
                self.send_files([p.into()]);
            }
        }
        let list = self.shared.files.view();
        #[cfg(debug_assertions)]
        if std::env::var_os("UNIVIEW_TAKE_FILES").is_some() {
            list.iter().filter(|f| f.state == files::State::Asking).for_each(|f| self.shared.files.answer(f.id, true));
        }
        if list.len() > self.files_seen {
            self.show_files = true;
        }
        self.files_seen = list.len();
        self.ui_browser(ctx, &list, may_send);
        if self.show_browser {
            return; // it has the list of transfers, too
        }
        if !self.show_files || (list.is_empty() && !connected) {
            return;
        }
        let mut open = true;
        egui::Window::new(t(K::Files))
            .id(egui::Id::unique("files"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::RIGHT_BOTTOM, [-12.0, -12.0])
            .show(ctx, |ui| {
                ui.set_width(380.0);
                self.ui_transfers(ui, &list, connected, 260.0);
                if !self.error.is_empty() && session {
                    ui.label(RichText::new(&self.error).color(Color32::from_rgb(248, 113, 113)));
                }
                ui.horizontal(|ui| {
                    if ui.add_enabled(may_send, egui::Button::new(t(K::SendFile))).clicked() {
                        self.pick_files();
                    }
                    self.browse_button(ui);
                    if list.iter().any(|f| f.state.is_final()) && ui.button(t(K::ClearList)).clicked() {
                        self.shared.files.clear();
                    }
                });
            });
        self.show_files = open;
    }

    fn ui_transfers(&self, ui: &mut egui::Ui, list: &[files::View], connected: bool, height: f32) {
        let width = ui.available_width();
        egui::ScrollArea::vertical().id_salt("transfers").max_height(height).show(ui, |ui| {
            ui.set_width(width);
            for f in list {
                self.ui_file(ui, f, connected);
                ui.separator();
            }
        });
    }

    /// Opens the two-pane browser. Not there if the other computer cannot do that, or controls this one.
    fn browse_button(&mut self, ui: &mut egui::Ui) {
        let Some(allowed) = self.shared.access.lock().unwrap().as_ref().and_then(|a| a.browse) else { return };
        let b = ui.add_enabled(allowed, egui::Button::new(t(K::Browse))).on_disabled_hover_text(t(K::BrowseDenied));
        if b.clicked() {
            self.open_browser(None);
        }
    }

    fn open_browser(&mut self, at: Option<(&str, &str)>) {
        self.show_browser = true;
        let downloads = files::downloads().and_then(|d| d.to_str().map(String::from)).unwrap_or_default();
        let (here, there) = at.unwrap_or((&downloads, ""));
        self.browser.go(here, &self.shared.ctx);
        self.browser.there.clear();
        self.shared.files.browse(there);
    }

    /// Folders of this computer on the left, of the other one on the right
    fn ui_browser(&mut self, ctx: &egui::Context, list: &[files::View], may_send: bool) {
        let allowed = matches!(self.mode, Mode::Viewer { .. }) && self.shared.access.lock().unwrap().as_ref().is_some_and(|a| a.browse == Some(true));
        // Testing: UNIVIEW_BROWSE=here|there shows these folders, UNIVIEW_BROWSE_ALL also transfers all files in them
        #[cfg(debug_assertions)]
        if let Some(at) = std::env::var("UNIVIEW_BROWSE").ok().filter(|_| allowed) {
            std::env::remove_var("UNIVIEW_BROWSE");
            self.open_browser(at.split_once('|'));
        }
        if !self.show_browser || !allowed {
            self.show_browser = false;
            return;
        }
        let here = self.browser.folder.lock().unwrap().clone();
        let there = self.shared.files.folder();
        // Show what has arrived
        let done = list.iter().filter(|f| f.state == files::State::Done).count();
        if done != self.browser.done && !here.loading && !there.loading {
            if done > self.browser.done {
                self.browser.go(&here.path, ctx);
                self.shared.files.browse(&there.path);
            }
            self.browser.done = done;
        }
        let (mut get, mut send) = (false, false);
        #[cfg(debug_assertions)]
        if std::env::var_os("UNIVIEW_BROWSE_ALL").is_some() && !here.loading && !there.loading {
            std::env::remove_var("UNIVIEW_BROWSE_ALL");
            let all = |f: &browse::Folder| f.entries.iter().filter(|e| !e.dir).map(|e| e.name.clone()).collect();
            (self.browser.here, self.browser.there) = (all(&here), all(&there));
            (get, send) = (true, true);
        }
        let mut open = true;
        egui::Window::new(t(K::Browse))
            .id(egui::Id::unique("browser"))
            .open(&mut open)
            .collapsible(false)
            .default_size([760.0, 440.0])
            .default_pos(ctx.content_rect().center() - egui::vec2(390.0, 220.0))
            .show(ctx, |ui| {
                let transfers = if list.is_empty() { 0.0 } else { 110.0 };
                let height = (ui.available_height() - transfers - 12.0).max(200.0);
                let (go_here, go_there) = ui
                    .columns(2, |c| {
                        let r = (pane(&mut c[0], "here", t(K::ThisComputer), &here, &mut self.browser.here, height), pane(&mut c[1], "there", t(K::OtherComputer), &there, &mut self.browser.there, height));
                        let n = |s: &std::collections::BTreeSet<String>| if s.is_empty() { String::new() } else { format!(" ({})", s.len()) };
                        let button = |on, text: String| egui::Button::new(RichText::new(text).color(Color32::WHITE)).fill(if on { BLUE } else { CARD });
                        // Not into the list of drives
                        let on = may_send && !self.browser.here.is_empty() && !there.path.is_empty() && !there.loading && there.error.is_none();
                        send |= c[0].add_enabled(on, button(on, format!("{}{} →", t(K::BrowseSend), n(&self.browser.here)))).clicked();
                        let on = !self.browser.there.is_empty() && !here.path.is_empty() && !here.loading && here.error.is_none();
                        get |= c[1].add_enabled(on, button(on, format!("← {}{}", t(K::BrowseGet), n(&self.browser.there)))).clicked();
                        r
                    });
                if let Some(p) = go_here {
                    self.browser.here.clear();
                    self.browser.go(&p, ctx);
                }
                if let Some(p) = go_there {
                    self.browser.there.clear();
                    self.shared.files.browse(&p);
                }
                if !list.is_empty() {
                    ui.separator();
                    self.ui_transfers(ui, list, self.shared.files.connected(), transfers - 20.0);
                }
                if !self.error.is_empty() {
                    ui.label(RichText::new(&self.error).color(Color32::from_rgb(248, 113, 113)));
                }
            });
        self.show_browser = open;
        if send {
            self.error.clear();
            let chosen = std::mem::take(&mut self.browser.here);
            for e in here.entries.iter().filter(|e| !e.dir && chosen.contains(&e.name)) {
                if let Err(e) = self.shared.files.send_to(std::path::Path::new(&here.path_of(e)), Some(there.path.clone())) {
                    self.error = tf(K::FsFailed, &[&e]);
                }
            }
        }
        if get {
            let chosen = std::mem::take(&mut self.browser.there);
            for e in there.entries.iter().filter(|e| !e.dir && chosen.contains(&e.name)) {
                self.shared.files.fetch(&e.name, e.size, there.path_of(e), here.path.clone().into());
            }
        }
    }

    fn ui_file(&self, ui: &mut egui::Ui, f: &files::View, connected: bool) {
        use files::State::*;
        ui.horizontal(|ui| {
            ui.label(RichText::new(if f.incoming { "↓" } else { "↑" }).color(MUTED));
            ui.add(egui::Label::new(RichText::new(&f.name).strong()).truncate());
        });
        let status = match &f.state {
            Asking => t(K::FsAsking).to_string(),
            Done => t(K::FsDone).to_string(),
            Refused => t(K::FsRefused).to_string(),
            Cancelled => t(K::FsCancelled).to_string(),
            Failed(e) => tf(K::FsFailed, &[e]),
            _ if !connected => t(K::FsPaused).to_string(),
            Waiting => t(K::FsWaiting).to_string(),
            Active | Checking => String::new(),
        };
        if matches!(f.state, Active | Checking) && f.size > 0 {
            let part = f.done as f32 / f.size as f32;
            ui.add(egui::ProgressBar::new(part).text(format!("{} / {}", size_text(f.done), size_text(f.size))));
        }
        ui.horizontal(|ui| {
            if !status.is_empty() {
                let color = match f.state {
                    Done => GREEN,
                    Failed(_) | Refused => Color32::from_rgb(248, 113, 113),
                    _ => MUTED,
                };
                ui.label(RichText::new(format!("{status}  ({})", size_text(f.size))).color(color).size(12.0));
            }
            if f.state == Asking {
                if ui.button(t(K::FileAccept)).clicked() {
                    self.shared.files.answer(f.id, true);
                }
                if ui.button(t(K::AskDeny)).clicked() {
                    self.shared.files.answer(f.id, false);
                }
            } else if !f.state.is_final() {
                if ui.button(t(K::Cancel)).clicked() {
                    self.shared.files.cancel(f.id);
                }
            } else if f.state == Done && f.incoming && ui.button(t(K::OpenFolder)).clicked() {
                open_folder(&f.path);
            }
        });
    }

    fn pick_files(&mut self) {
        // On macOS, dialogs only work on the main thread
        if cfg!(target_os = "macos") {
            let paths = rfd::FileDialog::new().pick_files().unwrap_or_default();
            return self.send_files(paths);
        }
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            for p in rfd::FileDialog::new().pick_files().unwrap_or_default() {
                if let Err(e) = shared.files.send(&p) {
                    log::warn!("send file: {e}");
                }
            }
            shared.ctx.request_repaint();
        });
    }

    /// Send what the user does to the other computer; without `keyboard` only the mouse.
    fn capture_input(&mut self, ctx: &egui::Context, rect: egui::Rect, layer: egui::LayerId, keyboard: bool) {
        let norm = |p: egui::Pos2| -> Option<(f32, f32)> {
            let x = (p.x - rect.left()) / rect.width();
            let y = (p.y - rect.top()) / rect.height();
            (0.0..=1.0).contains(&x).then_some(())?;
            (0.0..=1.0).contains(&y).then_some((x, y))
        };
        let (events, mods, hover, focused) = ctx.input(|i| (i.events.clone(), i.modifiers, i.pointer.hover_pos(), i.focused));
        // Menus and windows of our own lie above the picture
        let on_picture = |p: egui::Pos2| ctx.layer_id_at(p).is_none_or(|l| l == layer);
        let hover = hover.filter(|p| on_picture(*p));

        let mods = if keyboard { mods } else { Modifiers::NONE };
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
        self.system_keys(focused && keyboard);
        let combo = mods.ctrl || mods.alt || mods.mac_cmd || self.held.contains("Meta");

        if let Some((x, y)) = hover.and_then(norm) {
            if self.last_pointer != Some((x, y)) {
                self.last_pointer = Some((x, y));
                self.pointer_moved = std::time::Instant::now();
                self.send_input(Input::Move { x, y });
            }
        }

        for ev in events {
            if !keyboard && !matches!(ev, egui::Event::PointerButton { .. } | egui::Event::MouseWheel { .. }) {
                continue;
            }
            match ev {
                egui::Event::PointerButton { pos, button, pressed, .. } => {
                    let b = match button {
                        egui::PointerButton::Primary => 0,
                        egui::PointerButton::Secondary => 1,
                        egui::PointerButton::Middle => 2,
                        _ => continue,
                    };
                    // Releasing counts everywhere, so that no button stays pressed, but only after pressing on the picture
                    let at = if pressed {
                        norm(pos).filter(|_| on_picture(pos))
                    } else {
                        self.held_buttons[b as usize].then(|| norm(rect.clamp(pos))).flatten()
                    };
                    let Some((x, y)) = at else { continue };
                    self.held_buttons[b as usize] = pressed;
                    self.send_input(Input::Button { b, down: pressed, x, y });
                }
                egui::Event::MouseWheel { delta, unit, .. } if hover.is_some() => {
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
                    let Some(k) = keys::name(key) else { continue };
                    let printable = k.len() == 1 || key == Key::Space;
                    // Regular characters were already sent via Event::Text; only send keys with Ctrl/Alt/Cmd
                    if printable && !combo {
                        continue;
                    }
                    self.send_input(Input::Key { k, down: pressed });
                }
                _ => {}
            }
        }
    }

    /// Keys caught by the hook (see keys.rs)
    fn system_keys(&mut self, focused: bool) {
        let control = self.shared.access.lock().unwrap().as_ref().is_none_or(|a| a.control);
        if keys::TOGGLE.swap(false, Ordering::Relaxed) {
            self.system_keys = !self.system_keys;
            config::save_flag("system_keys", self.system_keys);
        }
        keys::ACTIVE.store(self.system_keys && control && focused, Ordering::Relaxed);
        for (k, down) in keys::take().into_iter().filter(|(k, _)| !k.is_empty()) {
            let known = if down { !self.held.insert(k) } else { !self.held.remove(k) };
            if down || !known {
                self.send_input(Input::Key { k: k.into(), down });
            }
        }
        if !focused {
            for k in std::mem::take(&mut self.held) {
                self.send_input(Input::Key { k: k.into(), down: false });
            }
        }
    }

    /// "Copy" button that shows "Copied" for a moment after being clicked. `which` tells buttons apart.
    fn copy_button(&mut self, ui: &mut egui::Ui, which: u8, text: String) {
        let recent = matches!(self.copied, Some((w, at)) if w == which && at.elapsed().as_secs_f32() < 1.5);
        let label = match (which, recent) {
            (_, true) => t(K::Copied),
            (3, false) => t(K::CopyInvite),
            _ => t(K::Copy),
        };
        if ui.button(label).clicked() {
            ui.ctx().copy_text(text);
            self.copied = Some((which, std::time::Instant::now()));
        }
        if recent {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
        }
    }

    fn language_picker(&mut self, ui: &mut egui::Ui) {
        let cur = i18n::current();
        let mut chosen = None;
        let combo = egui::ComboBox::from_id_salt("language")
            .selected_text(cur.native_name())
            .show_ui(ui, |ui| {
                for l in i18n::ALL {
                    if ui.selectable_label(l == cur, l.native_name()).clicked() {
                        chosen = Some(l);
                    }
                }
            });
        if combo.response.clicked() && !self.all_cjk_fonts {
            self.all_cjk_fonts = true;
            setup_fonts(ui.ctx(), cur, true);
        }
        ui.label(RichText::new(t(K::Language)).color(MUTED));
        if let Some(l) = chosen.filter(|l| *l != cur) {
            i18n::set(l);
            config::save_lang(l.code());
            setup_fonts(ui.ctx(), l, self.all_cjk_fonts);
        }
    }

    fn tap(&self, k: &str) {
        self.send_input(Input::Key { k: k.into(), down: true });
        self.send_input(Input::Key { k: k.into(), down: false });
    }

    /// Ask before sending the password in a way that the server can read.
    fn ui_old_host(&mut self, ctx: &egui::Context) {
        let Some((id, password)) = &self.old_host else { return };
        let mut answer = None;
        egui::Modal::new(egui::Id::unique("old_host")).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.label(RichText::new(t(K::OldHostTitle)).size(19.0).strong());
            ui.add_space(4.0);
            ui.label(RichText::new(t(K::OldHostWarning)).color(YELLOW));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.add(egui::Button::new(RichText::new(t(K::Cancel)).color(Color32::WHITE).strong()).fill(BLUE)).clicked() {
                    answer = Some(false);
                }
                if ui.button(t(K::OldHostGo)).clicked() {
                    answer = Some(true);
                }
            });
        });
        // Testing: UNIVIEW_OLD=1 agrees by itself. Not in released builds.
        #[cfg(debug_assertions)]
        if std::env::var_os("UNIVIEW_OLD").is_some() {
            answer = Some(true);
        }
        match answer {
            Some(true) => {
                self.connecting = true;
                self.connecting_since = std::time::Instant::now();
                let _ = self.cmd.send(UiCmd::Connect { id: id.clone(), password: password.clone(), plain: true });
            }
            Some(false) => {}
            None => return,
        }
        self.old_host = None;
    }

    /// "Someone wants to connect": allow control, only viewing, or nothing.
    fn ui_ask(&mut self, ctx: &egui::Context) {
        let Some(a) = &mut self.ask else { return };
        let mut answer = None;
        egui::Modal::new(egui::Id::unique("ask")).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.add_space(4.0);
            ui.label(RichText::new(tf(K::AskTitle, &[&format_id(&a.peer)])).size(19.0).strong());
            ui.add_space(4.0);
            ui.label(RichText::new(t(K::AskWarning)).color(YELLOW));
            ui.add_space(10.0);
            if !a.secure {
                ui.label(RichText::new(t(K::OldViewer)).color(MUTED));
                ui.add_space(6.0);
            }
            ui.checkbox(&mut a.files, t(K::AllowFiles));
            ui.add_enabled(a.files, egui::Checkbox::new(&mut a.browse, t(K::AllowBrowse)));
            ui.add_space(6.0);
            // Not clickable at first, so that a click meant for something else cannot let anyone in
            let ready = a.since.elapsed().as_millis() > 700;
            ui.horizontal(|ui| {
                let white = |k| RichText::new(t(k)).color(Color32::WHITE).strong();
                if ui.add_enabled(ready, egui::Button::new(white(K::AskControl)).fill(BLUE)).clicked() {
                    answer = Some((true, true));
                }
                if ui.add_enabled(ready, egui::Button::new(t(K::AskView))).clicked() {
                    answer = Some((true, false));
                }
                if ui.add_enabled(ready, egui::Button::new(white(K::AskDeny)).fill(RED)).clicked() {
                    answer = Some((false, false));
                }
                let left = a.timeout.saturating_sub(a.since.elapsed()).as_secs();
                ui.label(RichText::new(format!("{left}s")).color(MUTED));
            });
        });
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
        // Testing: UNIVIEW_ANSWER=control|view|deny answers by itself. Not in released builds.
        #[cfg(debug_assertions)]
        if let Ok(v) = std::env::var("UNIVIEW_ANSWER") {
            answer = Some((v != "deny", v == "control"));
        }
        if let Some((allow, control)) = answer {
            self.granted = allow.then_some((control, a.files, a.browse));
            let _ = self.cmd.send(UiCmd::Answer { ask: a.ask, allow });
            self.ask = None;
        }
    }

    fn ui_host_banner(&mut self, root: &mut egui::Ui) {
        let Some(peer) = self.hosting.clone() else { return };
        egui::Panel::top("host").frame(egui::Frame::new().fill(Color32::from_rgb(127, 29, 29)).inner_margin(6.0)).show(root, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(tf(K::BeingControlled, &[&format_id(&peer)])).color(Color32::WHITE).strong());
                if ui.add(egui::Button::new(RichText::new(t(K::Disconnect)).color(Color32::WHITE)).fill(RED)).clicked() {
                    let _ = self.cmd.send(UiCmd::Disconnect);
                }
                self.files_button(ui);
                self.chat_button(ui);
            });
        });
    }
}

/// The two-pane file browser
#[derive(Default)]
struct Browser {
    /// Shown folder of this computer; the other one is in `Files`
    folder: Arc<Mutex<browse::Folder>>,
    /// Names of the chosen files on both sides
    here: std::collections::BTreeSet<String>,
    there: std::collections::BTreeSet<String>,
    /// Finished transfers when last looked
    done: usize,
}

impl Browser {
    /// Show this folder of this computer. Reading it may take a while.
    fn go(&self, path: &str, ctx: &egui::Context) {
        let mut f = self.folder.lock().unwrap();
        if f.path != path {
            *f = browse::Folder { path: path.into(), ..Default::default() };
        }
        f.loading = true;
        drop(f);
        let (folder, path, ctx) = (self.folder.clone(), path.to_string(), ctx.clone());
        std::thread::spawn(move || {
            let new = browse::read(&path);
            let mut f = folder.lock().unwrap();
            if f.path == path {
                *f = new;
            }
            ctx.request_repaint();
        });
    }
}

/// One side of the browser. Returns the folder to go to.
fn pane(ui: &mut egui::Ui, id: &str, title: &str, f: &browse::Folder, chosen: &mut std::collections::BTreeSet<String>, height: f32) -> Option<String> {
    let mut go = None;
    ui.push_id(id, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).strong());
            if f.loading {
                ui.spinner();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(t(K::Refresh)).clicked() {
                    go = Some(f.path.clone());
                }
            });
        });
        ui.horizontal(|ui| {
            if ui.add_enabled(f.parent.is_some(), egui::Button::new("↑")).clicked() {
                go = f.parent.clone();
            }
            let path = if f.path.is_empty() { t(K::Places).to_string() } else { browse::visible(&f.path) };
            ui.add(egui::Label::new(RichText::new(path).color(MUTED)).truncate());
        });
        if let Some(e) = &f.error {
            ui.label(RichText::new(browse::visible(e)).color(Color32::from_rgb(248, 113, 113)));
        }
        if f.more {
            ui.label(RichText::new(tf(K::BrowseMore, &[&browse::MAX_ENTRIES])).color(YELLOW).size(12.0));
        }
        let row = 24.0;
        egui::Frame::new().fill(BG).inner_margin(4.0).show(ui, |ui| {
            let list = egui::ScrollArea::vertical().id_salt(&f.path).auto_shrink(false).max_height(height - 110.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            list.show_rows(ui, row, f.entries.len(), |ui, rows| {
                for e in &f.entries[rows] {
                    let on = chosen.contains(&e.name);
                    let (rect, r) = ui.allocate_exact_size(egui::vec2(ui.available_width(), row), egui::Sense::click());
                    if on || r.hovered() {
                        ui.painter().rect_filled(rect, 4.0, if on { Color32::from_rgb(30, 64, 130) } else { CARD });
                    }
                    let size = if e.dir { String::new() } else { size_text(e.size) };
                    let right = ui.painter().text(rect.right_center() - egui::vec2(6.0, 0.0), egui::Align2::RIGHT_CENTER, size, egui::FontId::proportional(12.0), MUTED);
                    let left = rect.left_center() + egui::vec2(8.0, 0.0);
                    if e.dir {
                        // A small folder, drawn because not every font has one
                        let at = |x, y, w, h| egui::Rect::from_min_size(left + egui::vec2(x, y), egui::vec2(w, h));
                        ui.painter().rect_filled(at(0.0, -6.0, 6.0, 4.0), 1.0, YELLOW);
                        ui.painter().rect_filled(at(0.0, -4.0, 14.0, 10.0), 1.5, YELLOW);
                    }
                    let text = egui::Rect::from_min_max(egui::pos2(left.x + 20.0, rect.top()), egui::pos2(right.left() - 8.0, rect.bottom()));
                    ui.painter().with_clip_rect(text.intersect(ui.clip_rect())).text(text.left_center(), egui::Align2::LEFT_CENTER, browse::visible(&e.name), egui::FontId::proportional(14.0), Color32::WHITE);
                    if r.clicked() && !f.loading {
                        if e.dir {
                            go = Some(f.path_of(e));
                        } else if !chosen.remove(&e.name) {
                            chosen.insert(e.name.clone());
                        }
                    }
                }
            });
        });
    });
    go
}

/// Text field for chat messages
fn chat_field() -> egui::Id {
    egui::Id::unique("chat_text")
}

/// Mine on the right, theirs on the left
fn chat_line(ui: &mut egui::Ui, line: &chat::Line) {
    let side = if line.mine { egui::Align::Max } else { egui::Align::Min };
    ui.with_layout(egui::Layout::top_down(side), |ui| {
        let fill = if line.mine { Color32::from_rgb(30, 64, 130) } else { Color32::from_rgb(42, 48, 60) };
        egui::Frame::new().fill(fill).corner_radius(8.0).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
            ui.set_max_width(210.0);
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                for (text, link) in chat::parts(&line.text) {
                    if link {
                        ui.add(egui::Hyperlink::from_label_and_url(RichText::new(text), text));
                    } else if !text.trim().is_empty() {
                        ui.add(egui::Label::new(RichText::new(text.trim()).color(Color32::WHITE)).wrap());
                    }
                }
            });
        });
        if !line.delivered {
            ui.label(RichText::new(t(K::ChatWaiting)).color(MUTED).size(11.0));
        }
    });
}

fn size_text(bytes: u64) -> String {
    let mut v = bytes as f64;
    let mut units = ["B", "KB", "MB", "GB", "TB"].into_iter();
    let mut unit = units.next().unwrap();
    while v >= 1000.0 {
        let Some(u) = units.next() else { break };
        (v, unit) = (v / 1024.0, u);
    }
    if unit == "B" || v >= 100.0 { format!("{v:.0} {unit}") } else { format!("{v:.1} {unit}") }
}

/// Show a received file in the file manager (never opens the file itself).
fn open_folder(file: &std::path::Path) {
    let Some(dir) = file.parent() else { return };
    let program = if cfg!(windows) { "explorer" } else if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    if let Err(e) = std::process::Command::new(program).arg(dir).spawn() {
        log::warn!("{program}: {e}");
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
    /// Unlike `ui`, this also runs while the window is minimized or hidden. Someone asking to connect must
    /// be able to bring the window back.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_events();
        self.watch_chat(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // Windows draws the title bar before it gets the dark theme, light with white text and buttons. Once the
        // window is shown, the theme is set again, which also redraws the title bar.
        #[cfg(windows)]
        if ui.ctx().cumulative_frame_nr() == 2 {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::SetTheme(egui::SystemTheme::Dark));
        }
        self.ui_ask(&ui.ctx().clone());
        self.ui_old_host(&ui.ctx().clone());
        self.ui_host_banner(ui);
        match self.mode {
            Mode::Home => {
                self.ui_chat(ui);
                self.ui_home(ui)
            }
            Mode::Viewer { .. } => self.ui_viewer(ui),
        }
        self.ui_files(&ui.ctx().clone());
    }

    /// Hang up properly; otherwise the other computer would wait for us to come back.
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if self.hosting.is_some() || matches!(self.mode, Mode::Viewer { .. }) {
            let _ = self.cmd.send(UiCmd::Disconnect);
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invite_parsing() {
        let ok = |s: &str| parse_invite(s).map(|(a, b)| format!("{a}/{b}"));
        assert_eq!(ok("Uniview ID: 713 448 023  Password: bfx3n8").as_deref(), Some("713448023/bfx3n8"));
        assert_eq!(ok("Uniview ID：713 448 023  密码：bfx3n8").as_deref(), Some("713448023/bfx3n8"));
        assert_eq!(ok("Uniview ID: 713 448 023  Mật khẩu: 234567").as_deref(), Some("713448023/234567"));
        assert_eq!(ok("Uniview ID: 713 448 023  Пароль: ab12cd").as_deref(), Some("713448023/ab12cd"));
        assert_eq!(ok("713 448 023"), None);
        assert_eq!(ok("713448023"), None);
        assert_eq!(ok("bfx3n8"), None);
    }
}
