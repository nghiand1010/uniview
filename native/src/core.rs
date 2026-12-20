//! Network core: signaling server connection, connect-request handling, WebRTC session setup.

use crate::proto::{Input, Reassembler};
use crate::i18n::{t, tf, K};
use crate::{clipboard, config, i18n, inject, video};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio_tungstenite::tungstenite::Message;
use webrtc::api::interceptor_registry::register_default_interceptors;
use webrtc::api::media_engine::MediaEngine;
use webrtc::api::APIBuilder;
use webrtc::data_channel::data_channel_init::RTCDataChannelInit;
use webrtc::data_channel::data_channel_message::DataChannelMessage;
use webrtc::data_channel::RTCDataChannel;
use webrtc::ice_transport::ice_server::RTCIceServer;
use webrtc::interceptor::registry::Registry;
use webrtc::peer_connection::configuration::RTCConfiguration;
use webrtc::peer_connection::peer_connection_state::RTCPeerConnectionState;
use webrtc::peer_connection::sdp::session_description::RTCSessionDescription;
use webrtc::peer_connection::RTCPeerConnection;

/// Commands from the UI to the core
pub enum UiCmd {
    Connect { id: String, password: String },
    Disconnect,
    Input(Input),
    /// Ctrl+V on the controlling machine: send the latest clipboard, then paste on the other machine
    Paste,
    Reconnect,
}

/// Events from the core to the UI
pub enum CoreEvent {
    Server { text: String, ok: bool },
    Registered(String),
    ConnectError(String),
    ViewerStarted(String),
    ViewerState(String),
    HostStarted(String),
    SessionEnded(Option<String>),
}

/// State shared between the UI and the core
pub struct Shared {
    pub password: Mutex<String>,
    pub allow_control: AtomicBool,
    pub frame: Mutex<Option<video::Frame>>,
    pub ctx: egui::Context,
}

#[derive(Clone, Copy, PartialEq)]
enum Role {
    Host,
    Viewer,
}

struct Session {
    role: Role,
    peer: String,
    pc: Arc<RTCPeerConnection>,
    stop: Arc<AtomicBool>,
    input_dc: Arc<Mutex<Option<Arc<RTCDataChannel>>>>,
    clip: Arc<Mutex<Option<clipboard::Clip>>>,
}

#[derive(Clone, Copy, PartialEq)]
enum ServerError {
    /// Another instance registered with the same ID and key
    Replaced,
    RateLimited,
}

enum Internal {
    PeerGone(String, String),
}

/// Wrong passwords, counted separately for each connecting ID so that one person
/// cannot lock everybody else out.
#[derive(Default)]
struct Attempts(HashMap<String, (u32, Instant)>);

impl Attempts {
    const MAX: u32 = 5;
    /// Both the lockout time and how long a wrong password is remembered.
    const LOCK: Duration = Duration::from_secs(60);

    fn locked(&self, id: &str, now: Instant) -> bool {
        self.0.get(id).is_some_and(|(n, last)| *n >= Self::MAX && now.duration_since(*last) < Self::LOCK)
    }

    fn failed(&mut self, id: &str, now: Instant) {
        self.0.retain(|_, (_, last)| now.duration_since(*last) < Self::LOCK);
        let e = self.0.entry(id.to_string()).or_insert((0, now));
        *e = (e.0 + 1, now);
    }

    fn succeeded(&mut self, id: &str) {
        self.0.remove(id);
    }
}

struct Core {
    shared: Arc<Shared>,
    ui: std::sync::mpsc::Sender<CoreEvent>,
    cmd_tx: UnboundedSender<UiCmd>,
    out: UnboundedSender<Value>,
    internal: UnboundedSender<Internal>,
    my_id: Option<String>,
    session: Option<Session>,
    pending_connect: Option<String>,
    attempts: Attempts,
    /// The server told us why it is about to close the connection
    server_error: Option<ServerError>,
}

impl Core {
    fn emit(&self, ev: CoreEvent) {
        let _ = self.ui.send(ev);
        self.shared.ctx.request_repaint();
    }

    fn send(&self, v: Value) {
        let _ = self.out.send(v);
    }

    async fn end_session(&mut self, reason: Option<String>, notify: bool) {
        if let Some(s) = self.session.take() {
            s.stop.store(true, Ordering::Relaxed);
            if notify {
                self.send(json!({"type": "bye", "to": s.peer}));
            }
            let pc = s.pc.clone();
            tokio::spawn(async move {
                let _ = pc.close().await;
            });
            *self.shared.frame.lock().unwrap() = None;
            self.emit(CoreEvent::SessionEnded(reason));
        }
        self.pending_connect = None;
    }

    async fn on_server_message(&mut self, msg: Value) {
        let kind = msg["type"].as_str().unwrap_or("");
        let from = msg["from"].as_str().unwrap_or("").to_string();
        match kind {
            "registered" => {
                if let Some(id) = msg["id"].as_str() {
                    config::save_id(id);
                    self.my_id = Some(id.to_string());
                    self.emit(CoreEvent::Registered(id.to_string()));
                    self.emit(CoreEvent::Server { text: t(K::Ready).into(), ok: true });
                }
            }
            "error" => {
                self.server_error = match msg["code"].as_str() {
                    Some("replaced") => Some(ServerError::Replaced),
                    Some("rate_limited") => Some(ServerError::RateLimited),
                    _ => None,
                };
            }
            "connect-request" => self.on_connect_request(from, msg["password"].as_str().unwrap_or("")).await,
            "connect-response" => {
                if self.pending_connect.as_deref() != Some(&from) || self.session.is_some() {
                    return;
                }
                self.pending_connect = None;
                if msg["ok"].as_bool() != Some(true) {
                    // Prefer the reason code (translated here); fall back to the sender's text
                    let r = msg["code"]
                        .as_str()
                        .and_then(i18n::reason_for_code)
                        .map(str::to_string)
                        .or_else(|| msg["reason"].as_str().map(str::to_string))
                        .unwrap_or_else(|| t(K::Rejected).into());
                    self.emit(CoreEvent::ConnectError(r));
                    return;
                }
                match self.start_viewer(from.clone()).await {
                    Ok(s) => {
                        self.session = Some(s);
                        self.emit(CoreEvent::ViewerStarted(from));
                    }
                    Err(e) => self.emit(CoreEvent::ConnectError(tf(K::WebrtcError, &[&e]))),
                }
            }
            "signal" => {
                let Some(s) = &self.session else { return };
                if s.peer != from {
                    return;
                }
                let Some(sdp) = msg["data"].get("sdp") else { return };
                let Ok(desc) = serde_json::from_value::<RTCSessionDescription>(sdp.clone()) else { return };
                let pc = s.pc.clone();
                let role = s.role;
                let peer = s.peer.clone();
                let res: anyhow::Result<()> = async {
                    pc.set_remote_description(desc).await?;
                    if role == Role::Viewer {
                        let answer = pc.create_answer(None).await?;
                        let local = gather(&pc, answer).await?;
                        self.send(json!({"type": "signal", "to": peer, "data": {"sdp": local}}));
                    }
                    Ok(())
                }
                .await;
                if let Err(e) = res {
                    self.end_session(Some(tf(K::SetupError, &[&e])), true).await;
                }
            }
            "bye" => {
                if self.session.as_ref().map(|s| s.peer == from).unwrap_or(false) {
                    self.end_session(Some(t(K::PeerLeft).into()), false).await;
                }
            }
            _ => {}
        }
    }

    async fn on_connect_request(&mut self, from: String, password: &str) {
        // "code" lets the other side show the reason in its own language; "reason" is for older versions
        let reject = |me: &Self, code: &str, key: K| {
            me.send(json!({"type": "connect-response", "to": from, "ok": false, "code": code, "reason": t(key)}));
        };
        if self.session.is_some() {
            return reject(self, "busy", K::PeerBusy);
        }
        let now = Instant::now();
        if self.attempts.locked(&from, now) {
            return reject(self, "locked", K::Locked);
        }
        let ok = *self.shared.password.lock().unwrap() == password;
        if !ok {
            self.attempts.failed(&from, now);
            return reject(self, "bad_password", K::BadPassword);
        }
        self.attempts.succeeded(&from);
        self.send(json!({"type": "connect-response", "to": from, "ok": true}));
        match self.start_host(from.clone()).await {
            Ok(s) => {
                self.session = Some(s);
                self.emit(CoreEvent::HostStarted(from));
            }
            Err(e) => {
                log::error!("start_host: {e}");
                self.send(json!({"type": "bye", "to": from}));
            }
        }
    }

    fn watch_state(&self, pc: &Arc<RTCPeerConnection>, peer: String, role: Role) {
        let internal = self.internal.clone();
        let ui = self.ui.clone();
        let ctx = self.shared.ctx.clone();
        pc.on_peer_connection_state_change(Box::new(move |st: RTCPeerConnectionState| {
            let internal = internal.clone();
            let peer = peer.clone();
            if role == Role::Viewer {
                let text = match st {
                    RTCPeerConnectionState::Connecting => t(K::StConnecting),
                    RTCPeerConnectionState::Connected => t(K::StConnected),
                    RTCPeerConnectionState::Disconnected => t(K::StUnstable),
                    RTCPeerConnectionState::Failed => t(K::StFailed),
                    _ => "",
                };
                if !text.is_empty() {
                    let _ = ui.send(CoreEvent::ViewerState(text.into()));
                    ctx.request_repaint();
                }
            }
            if st == RTCPeerConnectionState::Failed {
                let _ = internal.send(Internal::PeerGone(
                    peer,
                    t(K::NoDirect).into(),
                ));
            }
            Box::pin(async {})
        }));
    }

    async fn start_host(&mut self, peer: String) -> anyhow::Result<Session> {
        let pc = new_peer().await?;
        let stop = Arc::new(AtomicBool::new(false));
        let keyframe = Arc::new(AtomicBool::new(true));
        self.watch_state(&pc, peer.clone(), Role::Host);

        // Channel receiving input events from the viewer
        let input_dc = pc.create_data_channel("input", Some(ordered())).await?;
        let injector = Arc::new(Mutex::new(inject::spawn()));
        {
            let shared = self.shared.clone();
            let keyframe = keyframe.clone();
            let injector = injector.clone();
            input_dc.on_message(Box::new(move |m: DataChannelMessage| {
                if let Ok(ev) = serde_json::from_slice::<Input>(&m.data) {
                    match ev {
                        Input::Keyframe => keyframe.store(true, Ordering::Relaxed),
                        ev if shared.allow_control.load(Ordering::Relaxed) => {
                            let _ = injector.lock().unwrap().send(ev);
                        }
                        _ => {}
                    }
                }
                Box::pin(async {})
            }));
        }

        // Clipboard sync channel (only when control is allowed)
        let clip_dc = pc.create_data_channel("clip", Some(ordered())).await?;
        let clip = {
            let shared = self.shared.clone();
            let injector = injector.clone();
            let paste_mod = if cfg!(target_os = "macos") { "Meta" } else { "Ctrl" };
            let on_paste: Box<dyn Fn() + Send> = Box::new(move || {
                let tx = injector.lock().unwrap().clone();
                for (k, down) in [(paste_mod, true), ("v", true), ("v", false), (paste_mod, false)] {
                    let _ = tx.send(Input::Key { k: k.into(), down });
                }
            });
            clipboard::attach(
                clip_dc,
                tokio::runtime::Handle::current(),
                stop.clone(),
                Arc::new(move || shared.allow_control.load(Ordering::Relaxed)),
                Some(on_paste),
            )
        };

        // Video channel
        let video_dc = pc.create_data_channel("video", Some(ordered())).await?;
        {
            let dc = video_dc.clone();
            let stop = stop.clone();
            let keyframe = keyframe.clone();
            let rt = tokio::runtime::Handle::current();
            video_dc.on_open(Box::new(move || {
                let dc = dc.clone();
                let stop = stop.clone();
                let keyframe = keyframe.clone();
                let rt = rt.clone();
                std::thread::Builder::new()
                    .name("capture".into())
                    .spawn(move || video::stream_screen(dc, rt, stop, keyframe))
                    .ok();
                Box::pin(async {})
            }));
        }

        let offer = pc.create_offer(None).await?;
        let local = gather(&pc, offer).await?;
        self.send(json!({"type": "signal", "to": peer, "data": {"sdp": local}}));
        Ok(Session { role: Role::Host, peer, pc, stop, input_dc: Arc::new(Mutex::new(Some(input_dc))), clip: Arc::new(Mutex::new(Some(clip))) })
    }

    async fn start_viewer(&mut self, peer: String) -> anyhow::Result<Session> {
        let pc = new_peer().await?;
        let stop = Arc::new(AtomicBool::new(false));
        let input_slot: Arc<Mutex<Option<Arc<RTCDataChannel>>>> = Arc::new(Mutex::new(None));
        self.watch_state(&pc, peer.clone(), Role::Viewer);

        let shared = self.shared.clone();
        let cmd_tx = self.cmd_tx.clone();
        let count = std::sync::atomic::AtomicU64::new(0);
        let decoder = video::spawn_decoder(
            move |frame| {
                let n = count.fetch_add(1, Ordering::Relaxed) + 1;
                if n == 1 || n % 50 == 0 {
                    log::info!("decoded frame #{n} {}x{}", frame.width, frame.height);
                }
                *shared.frame.lock().unwrap() = Some(frame);
                shared.ctx.request_repaint();
            },
            move || {
                let _ = cmd_tx.send(UiCmd::Input(Input::Keyframe));
            },
        );
        let decoder = Arc::new(Mutex::new(decoder));

        let slot = input_slot.clone();
        let clip_slot: Arc<Mutex<Option<clipboard::Clip>>> = Arc::new(Mutex::new(None));
        let cslot = clip_slot.clone();
        let cstop = stop.clone();
        let rt = tokio::runtime::Handle::current();
        pc.on_data_channel(Box::new(move |dc: Arc<RTCDataChannel>| {
            match dc.label() {
                "video" => {
                    let decoder = decoder.clone();
                    let re = Arc::new(Mutex::new(Reassembler::default()));
                    dc.on_message(Box::new(move |m: DataChannelMessage| {
                        if let Some(frame) = re.lock().unwrap().push(&m.data) {
                            let _ = decoder.lock().unwrap().send(frame);
                        }
                        Box::pin(async {})
                    }));
                }
                "input" => {
                    *slot.lock().unwrap() = Some(dc);
                }
                "clip" => {
                    *cslot.lock().unwrap() = Some(clipboard::attach(dc, rt.clone(), cstop.clone(), Arc::new(|| true), None));
                }
                _ => {}
            }
            Box::pin(async {})
        }));

        Ok(Session { role: Role::Viewer, peer, pc, stop, input_dc: input_slot, clip: clip_slot })
    }

    async fn on_cmd(&mut self, cmd: UiCmd) {
        match cmd {
            UiCmd::Connect { id, password } => {
                if self.session.is_some() {
                    return self.emit(CoreEvent::ConnectError(t(K::InOtherSession).into()));
                }
                self.pending_connect = Some(id.clone());
                self.send(json!({"type": "connect", "to": id, "password": password}));
                let internal = self.internal.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(15)).await;
                    let _ = internal.send(Internal::PeerGone(id, "__timeout".into()));
                });
            }
            UiCmd::Disconnect => self.end_session(None, true).await,
            UiCmd::Input(ev) => {
                let Some(s) = &self.session else { return };
                if s.role != Role::Viewer {
                    return;
                }
                let dc = s.input_dc.lock().unwrap().clone();
                if let Some(dc) = dc {
                    if let Ok(data) = serde_json::to_vec(&ev) {
                        let _ = dc.send(&Bytes::from(data)).await;
                    }
                }
            }
            UiCmd::Paste => {
                let Some(s) = &self.session else { return };
                if s.role != Role::Viewer {
                    return;
                }
                if let Some(c) = s.clip.lock().unwrap().as_ref() {
                    return c.paste();
                }
                // The other machine runs an old version without a clipboard channel: just press Ctrl+V
                for (k, down) in [("v", true), ("v", false)] {
                    let _ = self.cmd_tx.send(UiCmd::Input(Input::Key { k: k.into(), down }));
                }
            }
            UiCmd::Reconnect => {}
        }
    }

    async fn on_internal(&mut self, ev: Internal) {
        match ev {
            Internal::PeerGone(peer, reason) if reason == "__timeout" => {
                if self.pending_connect.as_deref() == Some(&peer) && self.session.is_none() {
                    self.pending_connect = None;
                    self.emit(CoreEvent::ConnectError(t(K::Timeout).into()));
                }
            }
            Internal::PeerGone(peer, reason) => {
                if self.session.as_ref().map(|s| s.peer == peer).unwrap_or(false) {
                    self.end_session(Some(reason), true).await;
                }
            }
        }
    }
}

fn ordered() -> RTCDataChannelInit {
    RTCDataChannelInit { ordered: Some(true), ..Default::default() }
}

async fn new_peer() -> anyhow::Result<Arc<RTCPeerConnection>> {
    let mut m = MediaEngine::default();
    m.register_default_codecs()?;
    let registry = register_default_interceptors(Registry::new(), &mut m)?;
    let api = APIBuilder::new().with_media_engine(m).with_interceptor_registry(registry).build();
    let cfg = RTCConfiguration {
        ice_servers: vec![RTCIceServer {
            urls: vec!["stun:stun.l.google.com:19302".into(), "stun:stun1.l.google.com:19302".into()],
            ..Default::default()
        }],
        ..Default::default()
    };
    Ok(Arc::new(api.new_peer_connection(cfg).await?))
}

/// Set the local description and wait for ICE candidate gathering to finish (no trickle ICE needed).
async fn gather(pc: &Arc<RTCPeerConnection>, desc: RTCSessionDescription) -> anyhow::Result<RTCSessionDescription> {
    let mut done = pc.gathering_complete_promise().await;
    pc.set_local_description(desc).await?;
    let _ = tokio::time::timeout(Duration::from_secs(5), done.recv()).await;
    pc.local_description().await.ok_or_else(|| anyhow::anyhow!("no local description"))
}

/// Main loop of the core, runs for the lifetime of the app.
pub async fn run(
    shared: Arc<Shared>,
    cmd_tx: UnboundedSender<UiCmd>,
    mut cmd_rx: UnboundedReceiver<UiCmd>,
    ui: std::sync::mpsc::Sender<CoreEvent>,
) {
    let mut backoff = 1u64;
    let mut my_id = config::load_id();
    let key = config::load_or_create_key();
    let mut attempts = Attempts::default(); // kept across reconnections to the server
    loop {
        let emit = |text: String, ok: bool| {
            let _ = ui.send(CoreEvent::Server { text, ok });
            shared.ctx.request_repaint();
        };
        emit(t(K::FindingServer).into(), false);
        let url = tokio::task::spawn_blocking(config::resolve_server).await.unwrap_or_default();
        emit(tf(K::ConnectingTo, &[&url]), false);

        let conn = tokio::time::timeout(Duration::from_secs(15), tokio_tungstenite::connect_async(url.as_str())).await;
        let ws = match conn {
            Ok(Ok((ws, _))) => ws,
            Ok(Err(e)) => {
                emit(tf(K::ServerFail, &[&e, &backoff]), false);
                wait_or_reconnect(&mut cmd_rx, backoff).await;
                backoff = (backoff * 2).min(30);
                continue;
            }
            Err(_) => {
                emit(tf(K::ServerNoResp, &[&backoff]), false);
                wait_or_reconnect(&mut cmd_rx, backoff).await;
                backoff = (backoff * 2).min(30);
                continue;
            }
        };
        backoff = 1;
        let (mut sink, mut stream) = ws.split();
        let (out_tx, mut out_rx) = unbounded_channel::<Value>();
        let (internal_tx, mut internal_rx) = unbounded_channel::<Internal>();
        let mut core = Core {
            shared: shared.clone(),
            ui: ui.clone(),
            cmd_tx: cmd_tx.clone(),
            out: out_tx,
            internal: internal_tx,
            my_id: my_id.clone(),
            session: None,
            pending_connect: None,
            attempts: std::mem::take(&mut attempts),
            server_error: None,
        };
        core.send(json!({"type": "register", "id": my_id, "key": key}));
        let mut ping = tokio::time::interval(Duration::from_secs(25));

        let reason = loop {
            tokio::select! {
                msg = stream.next() => match msg {
                    Some(Ok(Message::Text(t))) => {
                        if let Ok(v) = serde_json::from_str::<Value>(&t) { core.on_server_message(v).await; }
                    }
                    Some(Ok(Message::Close(_))) | None => break K::ServerLost,
                    Some(Err(_)) => break K::ServerLost,
                    _ => {}
                },
                Some(v) = out_rx.recv() => {
                    if sink.send(Message::Text(v.to_string().into())).await.is_err() { break K::ServerLost; }
                }
                Some(c) = cmd_rx.recv() => {
                    if matches!(c, UiCmd::Reconnect) { break K::Reconnecting; }
                    core.on_cmd(c).await;
                }
                Some(i) = internal_rx.recv() => core.on_internal(i).await,
                _ = ping.tick() => {
                    if sink.send(Message::Ping(Vec::new().into())).await.is_err() { break K::ServerLost; }
                }
            }
        };
        my_id = core.my_id.clone();
        attempts = std::mem::take(&mut core.attempts);
        let (reason, wait) = match core.server_error {
            _ if reason == K::Reconnecting => (reason, 1),
            // Reconnecting by itself would make the two instances throw each other out forever
            Some(ServerError::Replaced) => (K::Replaced, u32::MAX as u64),
            Some(ServerError::RateLimited) => (K::RateLimited, 30),
            None => (reason, 1),
        };
        core.end_session(Some(t(reason).into()), false).await;
        emit(t(reason).into(), false);
        wait_or_reconnect(&mut cmd_rx, wait).await;
    }
}

async fn wait_or_reconnect(cmd_rx: &mut UnboundedReceiver<UiCmd>, secs: u64) {
    let deadline = tokio::time::sleep(Duration::from_secs(secs));
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            _ = &mut deadline => return,
            c = cmd_rx.recv() => match c {
                Some(UiCmd::Reconnect) | None => return,
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrong_passwords_are_counted_per_id() {
        let mut a = Attempts::default();
        let t0 = Instant::now();
        for _ in 0..Attempts::MAX {
            assert!(!a.locked("111111111", t0));
            a.failed("111111111", t0);
        }
        assert!(a.locked("111111111", t0));
        assert!(!a.locked("222222222", t0), "another ID must not be locked out");
        assert!(!a.locked("111111111", t0 + Attempts::LOCK));
        // After the lockout the count starts again
        a.failed("111111111", t0 + Attempts::LOCK);
        assert!(!a.locked("111111111", t0 + Attempts::LOCK));
        a.failed("222222222", t0);
        a.succeeded("222222222");
        assert!(!a.0.contains_key("222222222"));
    }
}
