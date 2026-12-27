//! Network core: signaling server connection, connect-request handling, WebRTC session setup.

use crate::auth::{self, Request, Secret};
use crate::chat::Chat;
use crate::files::{self, Files};
use crate::proto::{self, Control, Input, Reassembler, Screen};
use crate::screen::Canvas;
use crate::stream::{self, HostStream};
use crate::i18n::{t, tf, K};
use crate::{clipboard, config, i18n, inject, tunnel, video};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio_tungstenite::tungstenite::Message;
use webrtc::api::interceptor_registry::register_default_interceptors;
use webrtc::api::media_engine::MediaEngine;
use webrtc::api::media_engine::MIME_TYPE_H264;
use webrtc::api::setting_engine::SettingEngine;
use webrtc::data_channel::data_channel_state::RTCDataChannelState;
use webrtc::rtp_transceiver::rtp_codec::RTCRtpCodecCapability;
use webrtc::track::track_local::track_local_static_rtp::TrackLocalStaticRTP;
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

/// How long to keep trying to get a broken session back.
const RESUME_FOR: Duration = Duration::from_secs(60);
/// The host waits a little longer than the viewer keeps trying.
const HOST_KEEPS_FOR: Duration = Duration::from_secs(75);
/// The server needs a moment to get access to a relay for us.
const RELAY_TIMEOUT: Duration = Duration::from_secs(6);
const RESUME_EVERY: Duration = Duration::from_secs(5);
/// Time for the two machines to reach each other after the connection is accepted.
const SETUP_TIMEOUT: Duration = Duration::from_secs(25);
/// Time for the user to answer "someone wants to connect". Versions before 0.4 give up after 15 seconds.
const ASK_TIMEOUT: Duration = Duration::from_secs(30);
const ASK_TIMEOUT_OLD: Duration = Duration::from_secs(12);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(45);
/// The two messages of a viewer proving that it knows the password must follow each other within this time.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_HANDSHAKES: usize = 100;

/// Commands from the UI to the core
pub enum UiCmd {
    /// `plain`: the other machine runs a version before 0.4, which has to be sent the password itself, so that the
    /// server can read it. Only after the user has agreed
    Connect { id: String, password: String, plain: bool },
    Disconnect,
    Input(Input),
    /// Ctrl+V on the controlling machine: send the latest clipboard, then paste on the other machine
    Paste,
    Reconnect,
    /// The user's answer to `CoreEvent::Ask` with the same number
    Answer { ask: u64, allow: bool },
    /// A request from the viewer to the host
    Control(Control),
}

/// Events from the core to the UI
pub enum CoreEvent {
    Server { text: String, ok: bool },
    Registered(String),
    ConnectError(String),
    ViewerStarted(String),
    ViewerState(String),
    HostStarted(String),
    /// Someone entered the right password: ask the user whether to let them in
    /// `secure`: without the server being able to read it
    Ask { ask: u64, peer: String, timeout: Duration, secure: bool },
    /// The other machine seems to run a version before 0.4: ask the user before sending the password itself
    OldHost { id: String, password: String },
    /// The question is no longer relevant
    AskGone,
    SessionEnded(Option<String>),
}

/// State shared between the UI and the core
pub struct Shared {
    pub password: Mutex<String>,
    pub allow_control: AtomicBool,
    /// Ask the user before letting someone in
    pub ask_first: AtomicBool,
    /// Change the password after each session
    pub rotate_password: AtomicBool,
    /// The remote screen
    pub canvas: Arc<Mutex<Canvas>>,
    pub stats: Arc<Mutex<stream::Stats>>,
    /// Remote mouse pointer: position (0..1) and shape
    pub cursor: Mutex<Option<(f32, f32, String)>>,
    /// What encodes the video on the remote computer
    pub encoder: Mutex<String>,
    /// What the remote computer allows; None = not known (versions before 0.4)
    pub access: Mutex<Option<Access>>,
    /// The remote monitors, and the number of the one shown
    pub screens: Mutex<(Vec<Screen>, u32)>,
    /// The monitor chosen by the user, 0 = none
    pub screen: AtomicU32,
    /// Whoever connects to this computer may send files
    pub allow_files: AtomicBool,
    /// ... and use all folders of this computer. Only together with `allow_files`
    pub allow_browse: AtomicBool,
    pub files: Arc<Files>,
    pub chat: Arc<Chat>,
    /// The connection goes through a relay (TURN) server, whose traffic costs money
    pub relayed: Arc<AtomicBool>,
    pub ctx: egui::Context,
}

/// See `Control::Access`
#[derive(Clone)]
pub struct Access {
    pub control: bool,
    pub files: bool,
    pub browse: Option<bool>,
    pub os: String,
}

#[derive(Clone, Copy, PartialEq)]
enum Role {
    Host,
    Viewer,
}

struct Session {
    /// Distinguishes events of this connection from those of earlier ones
    n: u64,
    role: Role,
    peer: String,
    link: Link,
    /// The offer that was sent or accepted; the answer has to belong to it
    offer: String,
    /// Secret for resuming: created by the host, received by the viewer
    token: Arc<Mutex<Option<String>>>,
    /// The two machines are connected to each other right now
    live: bool,
    /// They have been at some point, possibly through an earlier connection of the same session
    was_live: bool,
    /// When the connection broke; None = not broken. Cleared once it is live again.
    lost_at: Option<Instant>,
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
    /// The state of session n's connection changed
    State(u64, RTCPeerConnectionState),
    /// The other machine ended session n
    PeerBye(u64),
    SetupTimeout(u64),
    /// Time to try to resume broken session n again
    Resume(u64),
    ConnectTimeout(u64),
    AskTimeout(u64),
    /// The server has not told us about a relay in time
    RelayTimeout(u64),
}

/// What the two machines have agreed on before connecting
#[derive(Clone)]
struct Link {
    /// Protocol version of the other machine
    peer_v: u64,
    /// Shared key; None = the other machine runs a version before 0.4
    key: Option<auth::Key>,
}

/// A connection waiting for the user's permission
struct Ask {
    n: u64,
    from: String,
    link: Link,
}

/// Host: a viewer has been let in, but the server has not told us yet which relay to use
struct Admitted {
    n: u64,
    from: String,
    link: Link,
    /// Back to the current session
    resume: bool,
}

/// Host: somebody has started to prove that they know the secret
struct Handshake {
    from: String,
    what: Secret,
    secret: String,
    key: auth::Key,
    at: Instant,
}

/// Viewer: the request sent last, for a new session or to resume one
struct Knock {
    to: String,
    /// Empty when resuming
    password: String,
    stage: Stage,
}

enum Stage {
    Started(auth::Viewer),
    Proved(auth::Key),
    Plain,
}

/// Wrong passwords, counted separately for each connecting ID so that one person
/// cannot lock everybody else out.
#[derive(Default)]
struct Attempts {
    by_id: HashMap<String, (u32, Instant)>,
    /// All of them lately. The server can invent as many IDs as it likes
    all: VecDeque<Instant>,
}

impl Attempts {
    const MAX: u32 = 5;
    /// For everybody together: one per second, so that trying all passwords takes decades
    const MAX_ALL: usize = 60;
    /// Both the lockout time and how long a wrong password is remembered.
    const LOCK: Duration = Duration::from_secs(60);

    fn locked(&self, id: &str, now: Instant) -> bool {
        let all = self.all.iter().filter(|t| now.duration_since(**t) < Self::LOCK).count();
        all >= Self::MAX_ALL || self.by_id.get(id).is_some_and(|(n, last)| *n >= Self::MAX && now.duration_since(*last) < Self::LOCK)
    }

    fn failed(&mut self, id: &str, now: Instant) {
        self.all.push_back(now);
        while self.all.len() > Self::MAX_ALL {
            self.all.pop_front();
        }
        self.by_id.retain(|_, (_, last)| now.duration_since(*last) < Self::LOCK);
        let e = self.by_id.entry(id.to_string()).or_insert((0, now));
        *e = (e.0 + 1, now);
    }

    fn succeeded(&mut self, id: &str) {
        self.by_id.remove(id);
    }
}

struct Core {
    shared: Arc<Shared>,
    ui: std::sync::mpsc::Sender<CoreEvent>,
    cmd_tx: UnboundedSender<UiCmd>,
    /// Messages to the server; None while it is unreachable
    out: Option<UnboundedSender<Value>>,
    internal: UnboundedSender<Internal>,
    my_id: Option<String>,
    session: Option<Session>,
    /// Connection attempt waiting for an answer: (number, ID)
    pending_connect: Option<(u64, String)>,
    ask: Option<Ask>,
    admitted: Option<Admitted>,
    /// The server offers a relay
    server_relays: bool,
    handshakes: Vec<Handshake>,
    knock: Option<Knock>,
    /// Source of numbers for sessions, questions and connection attempts
    counter: u64,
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
        if let Some(out) = &self.out {
            let _ = out.send(v);
        }
    }

    fn next_n(&mut self) -> u64 {
        self.counter += 1;
        self.counter
    }

    fn after(&self, delay: Duration, ev: Internal) {
        let internal = self.internal.clone();
        tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            let _ = internal.send(ev);
        });
    }

    fn rotate_password(&self) {
        if self.shared.rotate_password.load(Ordering::Relaxed) {
            *self.shared.password.lock().unwrap() = config::new_password();
        }
    }

    async fn end_session(&mut self, reason: Option<String>, notify: bool) {
        if let Some(s) = self.session.take() {
            s.stop.store(true, Ordering::Relaxed);
            let dc = s.input_dc.lock().unwrap().take().filter(|_| notify && s.live);
            if notify {
                self.send(json!({"type": "bye", "to": s.peer}));
            }
            let pc = s.pc.clone();
            tokio::spawn(async move {
                // Also tell the other machine directly: the server may be unreachable or have forgotten the pair
                if let Some(dc) = dc {
                    send_control(&dc, &Control::Bye).await;
                    tokio::time::sleep(Duration::from_millis(300)).await;
                }
                let _ = pc.close().await;
            });
            if s.role == Role::Host {
                self.rotate_password();
            }
            *self.shared.canvas.lock().unwrap() = Canvas::default();
            *self.shared.access.lock().unwrap() = None;
            *self.shared.screens.lock().unwrap() = Default::default();
            self.shared.screen.store(0, Ordering::Relaxed);
            self.shared.files.end();
            self.shared.chat.end();
            self.emit(CoreEvent::SessionEnded(reason));
        }
        self.pending_connect = None;
        self.admitted = None;
    }

    /// The machines can no longer reach each other. Keep the session for a while if the viewer is able to
    /// come back to it, otherwise end it.
    async fn connection_lost(&mut self, n: u64) {
        let Some(s) = self.session.as_mut().filter(|s| s.n == n) else { return };
        let can_resume = match s.role {
            Role::Host => s.link.peer_v >= 1,
            Role::Viewer => s.token.lock().unwrap().is_some(),
        };
        if !s.was_live || !can_resume {
            return self.end_session(Some(t(K::NoDirect).into()), true).await;
        }
        log::info!("connection to {} lost, keeping the session", s.peer);
        s.live = false;
        s.lost_at.get_or_insert_with(Instant::now);
        s.stop.store(true, Ordering::Relaxed);
        s.input_dc.lock().unwrap().take();
        s.clip.lock().unwrap().take();
        let pc = s.pc.clone();
        tokio::spawn(async move {
            let _ = pc.close().await;
        });
        if s.role == Role::Viewer {
            self.emit(CoreEvent::ViewerState(t(K::Reconnecting).into()));
        }
        let _ = self.internal.send(Internal::Resume(n));
    }

    /// Ask to be let in, proving that we know the secret.
    fn start_knock(&mut self, to: String, what: Secret, secret: &str) {
        let Some(me) = &self.my_id else { return };
        let (state, msg) = auth::Viewer::start(what, secret, me, &to);
        self.send(json!({"type": "connect", "to": to, "password": msg, "v": proto::VERSION}));
        let password = if what == Secret::Password { secret.to_string() } else { String::new() };
        self.knock = Some(Knock { to, password, stage: Stage::Started(state) });
    }

    /// Runs every few seconds while session n is broken.
    async fn try_resume(&mut self, n: u64) {
        let Some(s) = self.session.as_ref().filter(|s| s.n == n) else { return };
        let Some(lost_at) = s.lost_at else { return };
        let keep = if s.role == Role::Host { HOST_KEEPS_FOR } else { RESUME_FOR };
        if lost_at.elapsed() >= keep {
            return self.end_session(Some(t(K::NoDirect).into()), true).await;
        }
        if s.role == Role::Viewer {
            let token = s.token.lock().unwrap().clone().unwrap_or_default();
            let peer = s.peer.clone();
            self.start_knock(peer, Secret::Token, &token);
        }
        self.after(RESUME_EVERY, Internal::Resume(n));
    }

    /// Replace the broken connection of the current session with a new one.
    async fn restart(&mut self, peer: String, link: Link, relay: Vec<RTCIceServer>) {
        let Some(old) = self.session.take() else { return };
        old.stop.store(true, Ordering::Relaxed);
        let old_pc = old.pc.clone();
        tokio::spawn(async move {
            let _ = old_pc.close().await;
        });
        let n = self.next_n();
        let started = match old.role {
            Role::Host => self.start_host(n, peer, link, old.token.clone(), relay).await,
            Role::Viewer => self.start_viewer(n, peer, link, old.token.clone(), relay).await,
        };
        match started {
            Ok(mut s) => {
                s.was_live = true;
                s.lost_at = old.lost_at.or(Some(Instant::now()));
                self.session = Some(s);
                self.after(SETUP_TIMEOUT, Internal::SetupTimeout(n));
            }
            Err(e) => {
                log::error!("resume: {e}");
                self.shared.chat.end();
                self.emit(CoreEvent::SessionEnded(Some(tf(K::WebrtcError, &[&e]))));
            }
        }
    }

    async fn on_server_message(&mut self, msg: Value) {
        let kind = msg["type"].as_str().unwrap_or("");
        let from = msg["from"].as_str().unwrap_or("").to_string();
        match kind {
            "registered" => {
                self.server_relays = msg["relay"] == true;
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
            "connect-request" => {
                let v = msg["v"].as_u64().unwrap_or(0);
                self.on_connect_request(from, msg["password"].as_str().unwrap_or(""), v).await
            }
            "relay" => {
                if let Some(a) = self.admitted.take_if(|a| msg["to"] == a.from.as_str()) {
                    self.begin(a, relay_servers(&msg)).await;
                }
            }
            "connect-response" => {
                let Some(knock) = self.knock.take_if(|k| k.to == from) else { return };
                let ok = msg["ok"].as_bool() == Some(true);
                let code = msg["code"].as_str().unwrap_or("");
                let mut peer_v = msg["v"].as_u64().unwrap_or(0);
                let mut key = None;
                match knock.stage {
                    Stage::Started(state) if !ok && auth::Viewer::is_reply(code) => {
                        let Some((key, proof)) = state.finish(code) else { return };
                        self.send(json!({"type": "connect", "to": from, "password": proof, "v": proto::VERSION}));
                        self.knock = Some(Knock { to: knock.to, password: knock.password, stage: Stage::Proved(key) });
                        return;
                    }
                    // It took our message for the password itself
                    Stage::Started(_) if !ok && code == "bad_password" && self.session.is_none() => {
                        if self.pending_connect.take().is_some() {
                            self.emit(CoreEvent::OldHost { id: from, password: knock.password });
                        }
                        return;
                    }
                    Stage::Started(_) if ok => {
                        log::error!("accepted without any proof");
                        if self.session.is_none() && self.pending_connect.take().is_some() {
                            self.emit(CoreEvent::ConnectError(t(K::NotVerified).into()));
                        }
                        return;
                    }
                    Stage::Started(_) | Stage::Plain => {}
                    Stage::Proved(k) => {
                        key = Some(k);
                        peer_v = peer_v.max(1); // older servers do not pass it on
                    }
                }
                let link = Link { peer_v, key };
                if let Some(s) = &self.session {
                    // Answer to a resume request; `stop` = its connection is closed and no new one has been started
                    let broken = s.role == Role::Viewer && s.lost_at.is_some() && s.stop.load(Ordering::Relaxed);
                    if broken && s.peer == from {
                        if ok {
                            self.restart(from, link, relay_servers(&msg)).await;
                        } else if msg["code"].as_str() == Some("session_gone") {
                            self.end_session(Some(t(K::PeerLeft).into()), false).await;
                        } // otherwise (offline, rate_limited...) keep trying
                    }
                    return;
                }
                if self.pending_connect.as_ref().map(|(_, id)| id) != Some(&from) {
                    return;
                }
                self.pending_connect = None;
                if !ok {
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
                let n = self.next_n();
                match self.start_viewer(n, from.clone(), link, Arc::default(), relay_servers(&msg)).await {
                    Ok(s) => {
                        self.session = Some(s);
                        self.after(SETUP_TIMEOUT, Internal::SetupTimeout(n));
                        self.emit(CoreEvent::ViewerStarted(from));
                    }
                    Err(e) => self.emit(CoreEvent::ConnectError(tf(K::WebrtcError, &[&e]))),
                }
            }
            "signal" => {
                let Some(s) = &mut self.session else { return };
                if s.peer != from {
                    return;
                }
                let Some(sdp) = msg["data"].get("sdp") else { return };
                let Ok(desc) = serde_json::from_value::<RTCSessionDescription>(sdp.clone()) else { return };
                let pc = s.pc.clone();
                let role = s.role;
                let peer = s.peer.clone();
                // The description says which certificate the other machine uses: make sure it really comes from there
                if let Some(key) = &s.link.key {
                    let proof = msg["data"]["proof"].as_str().unwrap_or("");
                    let genuine = match role {
                        Role::Viewer => key.check_offer(&desc.sdp, proof),
                        Role::Host => key.check_answer(&s.offer, &desc.sdp, proof),
                    };
                    if !genuine {
                        log::error!("the connection data from {peer} has been changed on the way");
                        return self.end_session(Some(t(K::NotVerified).into()), true).await;
                    }
                }
                if role == Role::Viewer {
                    s.offer = desc.sdp.clone();
                }
                let (key, offer) = (s.link.key.clone(), s.offer.clone());
                let res: anyhow::Result<()> = async {
                    pc.set_remote_description(desc).await?;
                    if role == Role::Viewer {
                        let answer = pc.create_answer(None).await?;
                        let local = gather(&pc, answer).await?;
                        self.send(json!({"type": "signal", "to": peer, "data": signed(&local, |sdp| Some(key?.sign_answer(&offer, sdp)))}));
                    }
                    Ok(())
                }
                .await;
                if let Err(e) = res {
                    self.end_session(Some(tf(K::SetupError, &[&e])), true).await;
                }
            }
            "bye" => {
                if msg["lost"].as_bool() != Some(true) {
                    self.admitted.take_if(|a| a.from == from);
                }
                let Some(s) = self.session.as_ref().filter(|s| s.peer == from) else { return };
                // "lost": the peer only lost its server connection. The session does not need the server.
                if msg["lost"].as_bool() == Some(true) && s.was_live {
                    return;
                }
                self.end_session(Some(t(K::PeerLeft).into()), false).await;
            }
            _ => {}
        }
    }

    async fn on_connect_request(&mut self, from: String, password: &str, peer_v: u64) {
        // "code" lets the other side show the reason in its own language; "reason" is for older versions
        let reject = |me: &Self, code: &str, key: K| {
            me.send(json!({"type": "connect-response", "to": from, "ok": false, "code": code, "reason": t(key), "v": proto::VERSION}));
        };
        let request = auth::parse(password);
        // A viewer comes back to its session
        if let Request::Start(Secret::Token, msg) = request {
            let Some(token) = self.hosting_token() else { return reject(self, "session_gone", K::PeerLeft) };
            return self.answer_handshake(from, Secret::Token, token, msg);
        }
        let mut link = Link { peer_v, key: None };
        let mut proved = false;
        if let Request::Confirm(proof) = request {
            // Each handshake is good for one try
            let i = self.handshakes.iter().position(|h| h.from == from && h.at.elapsed() < HANDSHAKE_TIMEOUT);
            let Some(h) = i.map(|i| self.handshakes.remove(i)) else { return reject(self, "bad_password", K::BadPassword) };
            let right = h.key.confirmed(proof);
            link = Link { peer_v: peer_v.max(1), key: Some(h.key) }; // older servers do not pass the version on
            if h.what == Secret::Token {
                if !right || self.hosting_token() != Some(h.secret) {
                    return reject(self, "session_gone", K::PeerLeft);
                }
                log::info!("{from} resumes the session");
                self.send(json!({"type": "connect-response", "to": from, "ok": true, "v": proto::VERSION}));
                return self.admit(from, link, true).await;
            }
            proved = right && *self.shared.password.lock().unwrap() == h.secret;
        }
        // A broken session does not keep others out, and its viewer may also start over with the password
        let in_use = self.session.as_ref().is_some_and(|s| s.role == Role::Viewer || (s.lost_at.is_none() && s.peer != from));
        let others = self.ask.as_ref().is_some_and(|a| a.from != from) || self.admitted.as_ref().is_some_and(|a| a.from != from);
        if in_use || others {
            return reject(self, "busy", K::PeerBusy);
        }
        let now = Instant::now();
        if self.attempts.locked(&from, now) {
            return reject(self, "locked", K::Locked);
        }
        let ok = match request {
            Request::Start(what, msg) => {
                let secret = self.shared.password.lock().unwrap().clone();
                return self.answer_handshake(from, what, secret, msg);
            }
            Request::Confirm(_) => proved,
            Request::Plain(password) => *self.shared.password.lock().unwrap() == password,
        };
        if !ok {
            self.attempts.failed(&from, now);
            return reject(self, "bad_password", K::BadPassword);
        }
        self.attempts.succeeded(&from);
        let secure = link.key.is_some();
        log::info!("{from} knows the password{}", if secure { "" } else { " (old version: the server could read it)" });
        if !self.shared.ask_first.load(Ordering::Relaxed) {
            return self.accept(from, link).await;
        }
        let n = self.next_n();
        let timeout = if link.peer_v >= 1 { ASK_TIMEOUT } else { ASK_TIMEOUT_OLD };
        self.emit(CoreEvent::Ask { ask: n, peer: from.clone(), timeout, secure });
        self.ask = Some(Ask { n, from, link });
        self.after(timeout, Internal::AskTimeout(n));
    }

    /// What a viewer needs to come back to the session hosted here
    fn hosting_token(&self) -> Option<String> {
        self.session.as_ref().filter(|s| s.role == Role::Host).and_then(|s| s.token.lock().unwrap().clone())
    }

    /// Second message of the exchange described in auth.rs. Says nothing about whether the secret is right.
    fn answer_handshake(&mut self, from: String, what: Secret, secret: String, msg: &str) {
        let Some(me) = &self.my_id else { return };
        let Some((key, code)) = auth::host(what, &secret, &from, me, msg) else {
            return log::warn!("invalid handshake from {from}");
        };
        self.handshakes.retain(|h| h.from != from && h.at.elapsed() < HANDSHAKE_TIMEOUT);
        if self.handshakes.len() >= MAX_HANDSHAKES {
            self.handshakes.remove(0);
        }
        self.send(json!({"type": "connect-response", "to": from, "ok": false, "code": code, "v": proto::VERSION}));
        self.handshakes.push(Handshake { from, what, secret, key, at: Instant::now() });
    }

    /// The question is settled without a connection.
    fn decline(&mut self, code: &str, key: K) {
        if let Some(a) = self.ask.take() {
            self.send(json!({
                "type": "connect-response", "to": a.from, "ok": false, "code": code, "reason": t(key), "v": proto::VERSION
            }));
            self.emit(CoreEvent::AskGone);
        }
    }

    async fn accept(&mut self, from: String, link: Link) {
        self.end_session(None, false).await; // a broken one, or an older one with the same viewer
        self.send(json!({"type": "connect-response", "to": from, "ok": true, "v": proto::VERSION}));
        self.admit(from, link, false).await;
    }

    /// We have just told the viewer to come in. Wait for the server to name a relay, if it has one.
    async fn admit(&mut self, from: String, link: Link, resume: bool) {
        let n = self.next_n();
        let wait = self.server_relays && link.peer_v >= 1;
        let a = Admitted { n, from, link, resume };
        if !wait {
            return self.begin(a, Vec::new()).await;
        }
        self.admitted = Some(a);
        self.after(RELAY_TIMEOUT, Internal::RelayTimeout(n));
    }

    async fn begin(&mut self, a: Admitted, relay: Vec<RTCIceServer>) {
        let Admitted { from, link, .. } = a;
        if a.resume {
            return self.restart(from, link, relay).await;
        }
        let n = self.next_n();
        let secret: [u8; 16] = rand::random();
        let token: String = secret.iter().map(|b| format!("{b:02x}")).collect();
        match self.start_host(n, from.clone(), link, Arc::new(Mutex::new(Some(token))), relay).await {
            Ok(s) => {
                self.session = Some(s);
                self.after(SETUP_TIMEOUT, Internal::SetupTimeout(n));
                self.emit(CoreEvent::HostStarted(from));
            }
            Err(e) => {
                log::error!("start_host: {e}");
                self.send(json!({"type": "bye", "to": from}));
            }
        }
    }

    fn watch_state(&self, pc: &Arc<RTCPeerConnection>, n: u64) {
        let internal = self.internal.clone();
        pc.on_peer_connection_state_change(Box::new(move |st: RTCPeerConnectionState| {
            let _ = internal.send(Internal::State(n, st));
            Box::pin(async {})
        }));
    }

    async fn on_state(&mut self, n: u64, st: RTCPeerConnectionState) {
        let Some(s) = self.session.as_mut().filter(|s| s.n == n) else { return };
        log::debug!("session {n}: {st}");
        let text = match st {
            RTCPeerConnectionState::Connecting if s.lost_at.is_some() => t(K::Reconnecting),
            RTCPeerConnectionState::Connecting => t(K::StConnecting),
            RTCPeerConnectionState::Connected => {
                s.live = true;
                s.was_live = true;
                s.lost_at = None;
                let relayed = is_relayed(&s.pc).await;
                self.shared.relayed.store(relayed, Ordering::Relaxed);
                log::info!("connected {}", if relayed { "through a relay" } else { "directly" });
                if relayed { t(K::StRelayed) } else { t(K::StConnected) }
            }
            RTCPeerConnectionState::Disconnected => t(K::StUnstable),
            // Closed: by the other machine, which noticed the problem first (if not by ourselves)
            RTCPeerConnectionState::Failed | RTCPeerConnectionState::Closed if !s.stop.load(Ordering::Relaxed) => {
                return self.connection_lost(n).await
            }
            _ => return,
        };
        log::info!("session with {}: {st}", s.peer);
        if s.role == Role::Viewer {
            self.emit(CoreEvent::ViewerState(text.into()));
        }
    }

    async fn start_host(&mut self, n: u64, peer: String, link: Link, token: Arc<Mutex<Option<String>>>, relay: Vec<RTCIceServer>) -> anyhow::Result<Session> {
        let peer_v = link.peer_v;
        let stop = Arc::new(AtomicBool::new(false));
        let pc = new_peer(tunnel::prepare(relay, &stop).await).await?;
        let keyframe = Arc::new(AtomicBool::new(true));
        self.watch_state(&pc, n);

        let pictures = HostStream::new(self.shared.relayed.clone());
        // Channel receiving input events from the viewer
        let input_dc = pc.create_data_channel("input", Some(ordered())).await?;
        let injector = {
            let pictures = pictures.clone();
            Arc::new(Mutex::new(inject::spawn(Box::new(move || pictures.current()))))
        };
        {
            let shared = self.shared.clone();
            let keyframe = keyframe.clone();
            let injector = injector.clone();
            let internal = self.internal.clone();
            let pictures = pictures.clone();
            input_dc.on_message(Box::new(move |m: DataChannelMessage| {
                if let Ok(c) = serde_json::from_slice(&m.data) {
                    match c {
                        Control::Bye => drop(internal.send(Internal::PeerBye(n))),
                        Control::Quality { sharp } => pictures.sharp.store(sharp, Ordering::Relaxed),
                        Control::Show { id } => pictures.show(id),
                        _ => {}
                    }
                } else if let Ok(ev) = serde_json::from_slice::<Input>(&m.data) {
                    match ev {
                        Input::Keyframe => keyframe.store(true, Ordering::Relaxed),
                        ev if shared.allow_control.load(Ordering::Relaxed) => {
                            if let Input::Move { x, y } | Input::Button { x, y, .. } = &ev {
                                pictures.focus.0.store((x * 65536.0) as i32, Ordering::Relaxed);
                                pictures.focus.1.store((y * 65536.0) as i32, Ordering::Relaxed);
                            }
                            let _ = injector.lock().unwrap().send(ev);
                        }
                        _ => {}
                    }
                }
                Box::pin(async {})
            }));
        }

        {
            let dc = input_dc.clone();
            let token = token.clone();
            let (stop, pictures, shared) = (stop.clone(), pictures.clone(), self.shared.clone());
            input_dc.on_open(Box::new(move || {
                if peer_v >= 1 {
                    tokio::spawn(send_state(dc.clone(), stop, pictures, shared));
                }
                Box::pin(async move {
                    let token = token.lock().unwrap().clone();
                    if let Some(token) = token {
                        send_control(&dc, &Control::Session { token }).await;
                    }
                })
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

        if peer_v >= 1 {
            let chat_dc = pc.create_data_channel("chat", Some(ordered())).await?;
            self.shared.chat.attach(chat_dc, stop.clone());

            let files_dc = pc.create_data_channel("files", Some(ordered())).await?;
            let (shared, pictures_now) = (self.shared.clone(), pictures.clone());
            let policy = move || match (shared.allow_files.load(Ordering::Relaxed), shared.allow_browse.load(Ordering::Relaxed)) {
                (true, true) => files::Policy::Browse,
                (true, false) => files::Policy::Accept,
                _ => files::Policy::Refuse,
            };
            self.shared.files.attach(files_dc, tokio::runtime::Handle::current(), stop.clone(), move || pictures_now.share_for_files(), policy);

            // The screen as an RTP track with our own packets, and the viewer's reports about them
            let track = Arc::new(TrackLocalStaticRTP::new(
                RTCRtpCodecCapability { mime_type: MIME_TYPE_H264.into(), clock_rate: 90_000, ..Default::default() },
                "screen".into(),
                "uniview".into(),
            ));
            pc.add_track(track.clone()).await?;
            let unreliable = RTCDataChannelInit { ordered: Some(false), max_retransmits: Some(0), ..Default::default() };
            let reports = pc.create_data_channel("reports", Some(unreliable)).await?;
            let p = pictures.clone();
            reports.on_message(Box::new(move |m: DataChannelMessage| {
                p.feedback(&m.data);
                Box::pin(async {})
            }));
            let stop = stop.clone();
            reports.on_open(Box::new(move || {
                pictures.start(track, tokio::runtime::Handle::current(), stop);
                Box::pin(async {})
            }));
        } else {
            let video_dc = pc.create_data_channel("video", Some(ordered())).await?;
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
        self.send(json!({"type": "signal", "to": peer, "data": signed(&local, |sdp| Some(link.key.as_ref()?.sign_offer(sdp)))}));
        Ok(Session { n, role: Role::Host, peer, link, offer: local.sdp, token, live: false, was_live: false, lost_at: None, pc, stop, input_dc: Arc::new(Mutex::new(Some(input_dc))), clip: Arc::new(Mutex::new(Some(clip))) })
    }

    async fn start_viewer(&mut self, n: u64, peer: String, link: Link, token: Arc<Mutex<Option<String>>>, relay: Vec<RTCIceServer>) -> anyhow::Result<Session> {
        let peer_v = link.peer_v;
        let stop = Arc::new(AtomicBool::new(false));
        let pc = new_peer(tunnel::prepare(relay, &stop).await).await?;
        let input_slot: Arc<Mutex<Option<Arc<RTCDataChannel>>>> = Arc::new(Mutex::new(None));
        self.watch_state(&pc, n);

        let shared = self.shared.clone();
        let cmd_tx = self.cmd_tx.clone();
        let count = std::sync::atomic::AtomicU64::new(0);
        let decoder = video::spawn_decoder(
            move |frame| {
                let n = count.fetch_add(1, Ordering::Relaxed) + 1;
                if n == 1 || n % 50 == 0 {
                    log::info!("decoded frame #{n} {}x{}", frame.width, frame.height);
                }
                let mut c = shared.canvas.lock().unwrap();
                c.resize(frame.width, frame.height);
                c.rgba = frame.rgba;
                c.touch(0, frame.height);
                drop(c);
                shared.ctx.request_repaint();
            },
            move || {
                let _ = cmd_tx.send(UiCmd::Input(Input::Keyframe));
            },
        );
        let decoder = Arc::new(Mutex::new(decoder));

        let slot = input_slot.clone();
        let internal = self.internal.clone();
        let token_slot = token.clone();
        let control_shared = self.shared.clone();
        *self.shared.cursor.lock().unwrap() = None;
        *self.shared.screens.lock().unwrap() = Default::default();
        let reports: Arc<Mutex<Option<Arc<RTCDataChannel>>>> = Arc::default();
        let reports_slot = reports.clone();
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
                    let internal = internal.clone();
                    let token = token_slot.clone();
                    let shared = control_shared.clone();
                    let control_dc = dc.clone();
                    dc.on_message(Box::new(move |m: DataChannelMessage| {
                        match serde_json::from_slice(&m.data) {
                            Ok(Control::Session { token: new }) => *token.lock().unwrap() = Some(new),
                            Ok(Control::Bye) => {
                                let _ = internal.send(Internal::PeerBye(n));
                            }
                            Ok(Control::Cursor { x, y, icon }) => {
                                *shared.cursor.lock().unwrap() = Some((x, y, icon));
                                shared.ctx.request_repaint();
                            }
                            Ok(Control::Info { encoder }) => *shared.encoder.lock().unwrap() = encoder,
                            Ok(Control::Access { control, files, browse, os }) => {
                                *shared.access.lock().unwrap() = Some(Access { control, files, browse, os });
                                shared.ctx.request_repaint();
                            }
                            Ok(Control::Screens { list, current }) => {
                                log::info!("{} screens, showing {current}", list.len());
                                // Back to the chosen one after the connection was interrupted
                                let wanted = shared.screen.load(Ordering::Relaxed);
                                if wanted != current && list.iter().any(|s| s.id == wanted) && shared.screens.lock().unwrap().0.is_empty() {
                                    let dc = control_dc.clone();
                                    tokio::spawn(async move { send_control(&dc, &Control::Show { id: wanted }).await });
                                }
                                *shared.screens.lock().unwrap() = (list, current);
                                shared.ctx.request_repaint();
                            }
                            _ => {}
                        }
                        Box::pin(async {})
                    }));
                    if peer_v >= 1 && config::load_flag("sharp", false) {
                        let dc = dc.clone();
                        tokio::spawn(async move { send_control(&dc, &Control::Quality { sharp: true }).await });
                    }
                    *slot.lock().unwrap() = Some(dc);
                }
                "clip" => {
                    *cslot.lock().unwrap() = Some(clipboard::attach(dc, rt.clone(), cstop.clone(), Arc::new(|| true), None));
                }
                // This computer asks its user about each file
                "files" => {
                    let relayed = control_shared.relayed.clone();
                    let limit = move || relayed.load(Ordering::Relaxed).then_some(stream::RELAY_RATE);
                    control_shared.files.attach(dc, rt.clone(), cstop.clone(), limit, || files::Policy::Ask)
                }
                "chat" => control_shared.chat.attach(dc, cstop.clone()),
                "reports" => *reports_slot.lock().unwrap() = Some(dc),
                _ => {}
            }
            Box::pin(async {})
        }));
        {
            let (shared, stop, rt) = (self.shared.clone(), stop.clone(), tokio::runtime::Handle::current());
            pc.on_track(Box::new(move |track, _, _| {
                let ctx = shared.ctx.clone();
                let repaint = move || ctx.request_repaint();
                stream::view(track, reports.clone(), shared.canvas.clone(), shared.stats.clone(), repaint, rt.clone(), stop.clone());
                Box::pin(async {})
            }));
        }

        Ok(Session { n, role: Role::Viewer, peer, link, offer: String::new(), token, live: false, was_live: false, lost_at: None, pc, stop, input_dc: input_slot, clip: clip_slot })
    }

    async fn on_cmd(&mut self, cmd: UiCmd) {
        match cmd {
            UiCmd::Connect { id, password, plain } => {
                if self.session.is_some() {
                    return self.emit(CoreEvent::ConnectError(t(K::InOtherSession).into()));
                }
                if plain {
                    self.send(json!({"type": "connect", "to": id, "password": password, "v": proto::VERSION}));
                    self.knock = Some(Knock { to: id.clone(), password, stage: Stage::Plain });
                } else {
                    self.start_knock(id.clone(), Secret::Password, &password);
                }
                let n = self.next_n();
                self.pending_connect = Some((n, id));
                self.after(CONNECT_TIMEOUT, Internal::ConnectTimeout(n));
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
            UiCmd::Answer { ask, allow } => match self.ask.take() {
                Some(a) if a.n == ask && allow => self.accept(a.from, a.link).await,
                Some(a) if a.n == ask => {
                    self.ask = Some(a);
                    self.decline("denied", K::Denied);
                    self.rotate_password(); // they know the password but are not welcome
                }
                other => self.ask = other,
            },
            UiCmd::Control(c) => {
                let s = self.session.as_ref().filter(|s| s.role == Role::Viewer && s.link.peer_v >= 1);
                let dc = s.and_then(|s| s.input_dc.lock().unwrap().clone());
                if let Some(dc) = dc {
                    send_control(&dc, &c).await;
                }
            }
            UiCmd::Reconnect => {} // handled by run()
        }
    }

    async fn on_internal(&mut self, ev: Internal) {
        match ev {
            Internal::State(n, st) => self.on_state(n, st).await,
            Internal::PeerBye(n) => {
                if self.session.as_ref().is_some_and(|s| s.n == n) {
                    self.end_session(Some(t(K::PeerLeft).into()), false).await;
                }
            }
            Internal::SetupTimeout(n) => {
                if self.session.as_ref().is_some_and(|s| s.n == n && !s.live && !s.stop.load(Ordering::Relaxed)) {
                    self.connection_lost(n).await;
                }
            }
            Internal::Resume(n) => self.try_resume(n).await,
            Internal::ConnectTimeout(n) => {
                if self.pending_connect.as_ref().is_some_and(|(p, _)| *p == n) {
                    self.pending_connect = None;
                    self.emit(CoreEvent::ConnectError(t(K::Timeout).into()));
                }
            }
            Internal::RelayTimeout(n) => {
                if let Some(a) = self.admitted.take_if(|a| a.n == n) {
                    log::warn!("the server has not named a relay");
                    self.begin(a, Vec::new()).await;
                }
            }
            Internal::AskTimeout(n) => {
                if self.ask.as_ref().is_some_and(|a| a.n == n) {
                    self.decline("no_answer", K::NoAnswer);
                }
            }
        }
    }

    /// The connection to the server is gone. The session, if any, goes on without it.
    fn server_lost(&mut self, reason: K) {
        self.out = None;
        self.handshakes.clear();
        self.knock = None;
        self.admitted = None;
        if self.ask.take().is_some() {
            self.emit(CoreEvent::AskGone); // the server has forgotten the request
        }
        if self.pending_connect.take().is_some() {
            self.emit(CoreEvent::ConnectError(t(reason).into()));
        }
    }

    /// Wait for `fut` while the session keeps working. None = the user asked to reconnect to the server.
    async fn meanwhile<T>(
        &mut self,
        cmd_rx: &mut UnboundedReceiver<UiCmd>,
        internal_rx: &mut UnboundedReceiver<Internal>,
        fut: impl std::future::Future<Output = T>,
    ) -> Option<T> {
        tokio::pin!(fut);
        loop {
            tokio::select! {
                v = &mut fut => return Some(v),
                Some(c) = cmd_rx.recv() => {
                    if matches!(c, UiCmd::Reconnect) { return None; }
                    self.on_cmd(c).await;
                }
                Some(i) = internal_rx.recv() => self.on_internal(i).await,
            }
        }
    }
}

/// The data of a "signal" message: the description and, if there is a shared key, the proof that it comes from us
fn signed(desc: &RTCSessionDescription, proof: impl FnOnce(&str) -> Option<String>) -> Value {
    json!({"sdp": desc, "proof": proof(&desc.sdp)})
}

async fn send_control(dc: &RTCDataChannel, c: &Control) {
    if let Ok(data) = serde_json::to_vec(c) {
        let _ = dc.send(&Bytes::from(data)).await;
    }
}

/// Tell the viewer about the mouse pointer, the monitors and what it may do, for as long as the session lasts.
async fn send_state(dc: Arc<RTCDataChannel>, stop: Arc<AtomicBool>, pictures: Arc<HostStream>, shared: Arc<Shared>) {
    let (mut last, mut encoder, mut access, mut screens) = (None, String::new(), None, (Vec::new(), 0));
    while !stop.load(Ordering::Relaxed) && dc.ready_state() == RTCDataChannelState::Open {
        let files = shared.allow_files.load(Ordering::Relaxed);
        let allowed = (shared.allow_control.load(Ordering::Relaxed), files, files && shared.allow_browse.load(Ordering::Relaxed));
        if access != Some(allowed) {
            access = Some(allowed);
            send_control(&dc, &Control::Access { control: allowed.0, files: allowed.1, browse: Some(allowed.2), os: std::env::consts::OS.into() }).await;
        }
        let current = pictures.current();
        let now = (pictures.screens.lock().unwrap().clone(), current.as_ref().map_or(0, |s| s.id));
        if now != screens {
            screens = now;
            send_control(&dc, &Control::Screens { list: screens.0.clone(), current: screens.1 }).await;
        }
        let now = stream::pointer(current);
        if let Some((x, y, icon)) = now.filter(|p| last != Some(*p)) {
            send_control(&dc, &Control::Cursor { x, y, icon: icon.into() }).await;
        }
        last = now;
        let e = pictures.encoder.lock().unwrap().clone();
        if e != encoder {
            send_control(&dc, &Control::Info { encoder: e.clone() }).await;
            encoder = e;
        }
        tokio::time::sleep(Duration::from_millis(16)).await;
    }
}

fn ordered() -> RTCDataChannelInit {
    RTCDataChannelInit { ordered: Some(true), ..Default::default() }
}

/// The relay (TURN) servers in a message. Anything we do not understand is left out: a single such address would make
/// the whole connection fail. Those over TCP or TLS need a tunnel (tunnel.rs).
fn relay_servers(msg: &Value) -> Vec<RTCIceServer> {
    let text = |v: &Value| v.as_str().unwrap_or("").to_string();
    let urls = |s: &Value, usable: fn(&str) -> bool, max: usize| -> Vec<String> {
        s["urls"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|u| u.len() < 256 && usable(u)).take(max).map(String::from).collect()
    };
    let list = msg["relay"].as_array().into_iter().flatten().map(|s| RTCIceServer {
        urls: [urls(s, tunnel::is_udp, 2), urls(s, tunnel::is_tcp, 4)].concat(),
        username: text(&s["username"]),
        credential: text(&s["credential"]),
    });
    list.filter(|s| !s.urls.is_empty() && !s.username.is_empty() && !s.credential.is_empty()).take(2).collect()
}

async fn is_relayed(pc: &RTCPeerConnection) -> bool {
    let pair = pc.sctp().transport().ice_transport().get_selected_candidate_pair().await;
    // Its fields are private, but its text names the type of both ends: host, srflx, prflx or relay
    pair.is_some_and(|p| p.to_string().contains(" relay "))
}

async fn new_peer(relay: Vec<RTCIceServer>) -> anyhow::Result<Arc<RTCPeerConnection>> {
    let mut m = MediaEngine::default();
    m.register_default_codecs()?;
    let registry = register_default_interceptors(Registry::new(), &mut m)?;
    // Notice a broken connection after about 10 seconds (the default is 30)
    let mut settings = SettingEngine::default();
    settings.set_ice_timeouts(Some(Duration::from_secs(4)), Some(Duration::from_secs(6)), Some(Duration::from_secs(1)));
    #[cfg(debug_assertions)]
    if let Some(net) = crate::netsim::from_env().await {
        settings.set_udp_network(net);
        // All candidates share the one simulated socket, which only works with a single address
        let probe = std::net::UdpSocket::bind("0.0.0.0:0")?;
        probe.connect("192.0.2.1:9")?; // sends nothing, only selects the interface
        let ours = probe.local_addr()?.ip();
        settings.set_ip_filter(Box::new(move |ip| ip == ours));
    }
    let api = APIBuilder::new().with_setting_engine(settings).with_media_engine(m).with_interceptor_registry(registry).build();
    let mut ice_servers = vec![RTCIceServer {
        urls: vec!["stun:stun.l.google.com:19302".into(), "stun:stun1.l.google.com:19302".into()],
        ..Default::default()
    }];
    ice_servers.extend(relay);
    #[allow(unused_mut)]
    let mut cfg = RTCConfiguration { ice_servers, ..Default::default() };
    // As if the two computers could not reach each other directly
    #[cfg(debug_assertions)]
    if std::env::var_os("UNIVIEW_RELAY_ONLY").is_some() || tunnel::no_udp() {
        cfg.ice_transport_policy = webrtc::peer_connection::policy::ice_transport_policy::RTCIceTransportPolicy::Relay;
    }
    Ok(Arc::new(api.new_peer_connection(cfg).await?))
}

/// Set the local description and wait for ICE candidate gathering to finish (no trickle ICE needed).
async fn gather(pc: &Arc<RTCPeerConnection>, desc: RTCSessionDescription) -> anyhow::Result<RTCSessionDescription> {
    let mut done = pc.gathering_complete_promise().await;
    pc.set_local_description(desc).await?;
    // A server that does not answer must not hold everything up
    let _ = tokio::time::timeout(Duration::from_secs(3), done.recv()).await;
    pc.local_description().await.ok_or_else(|| anyhow::anyhow!("no local description"))
}

/// Main loop of the core, runs for the lifetime of the app. The core outlives connections to the server,
/// because sessions do not need it once the two machines are connected.
pub async fn run(
    shared: Arc<Shared>,
    cmd_tx: UnboundedSender<UiCmd>,
    mut cmd_rx: UnboundedReceiver<UiCmd>,
    ui: std::sync::mpsc::Sender<CoreEvent>,
) {
    let key = config::load_or_create_key();
    let (internal_tx, mut internal_rx) = unbounded_channel::<Internal>();
    let mut core = Core {
        shared,
        ui,
        cmd_tx,
        out: None,
        internal: internal_tx,
        my_id: config::load_id(),
        session: None,
        pending_connect: None,
        ask: None,
        admitted: None,
        server_relays: false,
        handshakes: Vec::new(),
        knock: None,
        counter: 0,
        attempts: Attempts::default(),
        server_error: None,
    };
    let status = |core: &Core, text: String| core.emit(CoreEvent::Server { text, ok: false });
    let mut backoff = 1u64;
    loop {
        // `meanwhile` returns None if the user asked to reconnect: start over right away
        status(&core, t(K::FindingServer).into());
        let resolve = async { tokio::task::spawn_blocking(config::resolve_server).await.unwrap_or_default() };
        let Some(url) = core.meanwhile(&mut cmd_rx, &mut internal_rx, resolve).await else { continue };
        status(&core, tf(K::ConnectingTo, &[&url]));

        let connect = tokio::time::timeout(Duration::from_secs(15), tokio_tungstenite::connect_async(url.as_str()));
        let Some(conn) = core.meanwhile(&mut cmd_rx, &mut internal_rx, connect).await else { continue };
        let ws = match conn {
            Ok(Ok((ws, _))) => ws,
            failed => {
                let text = match failed {
                    Ok(Err(e)) => tf(K::ServerFail, &[&e, &backoff]),
                    _ => tf(K::ServerNoResp, &[&backoff]),
                };
                status(&core, text);
                core.meanwhile(&mut cmd_rx, &mut internal_rx, tokio::time::sleep(Duration::from_secs(backoff))).await;
                backoff = (backoff * 2).min(30);
                continue;
            }
        };
        backoff = 1;
        let (mut sink, mut stream) = ws.split();
        let (out_tx, mut out_rx) = unbounded_channel::<Value>();
        core.out = Some(out_tx);
        core.server_error = None;
        core.send(json!({"type": "register", "id": core.my_id, "key": key, "v": proto::VERSION}));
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
        let (reason, wait) = match core.server_error {
            _ if reason == K::Reconnecting => (reason, 1),
            // Reconnecting by itself would make the two instances throw each other out forever
            Some(ServerError::Replaced) => (K::Replaced, u32::MAX as u64),
            Some(ServerError::RateLimited) => (K::RateLimited, 30),
            None => (reason, 1),
        };
        core.server_lost(reason);
        status(&core, t(reason).into());
        core.meanwhile(&mut cmd_rx, &mut internal_rx, tokio::time::sleep(Duration::from_secs(wait))).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_usable_relays_are_taken() {
        let urls = json!(["turns:a:5349?transport=tcp", "turns:a?transport=udp", "turn:a?x=1", "turn:a:3478?transport=udp", "turn:a:80?transport=tcp", "turn:a:443", 7]);
        let msg = json!({"relay": [{"urls": ["stun:a:1"]}, {"urls": urls, "username": "u", "credential": "c"}, {"urls": ["turn:a:1"]}, "x"]});
        let got = relay_servers(&msg);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].urls, ["turn:a:3478?transport=udp", "turn:a:443", "turns:a:5349?transport=tcp", "turn:a:80?transport=tcp"]);
        let direct = got[0].urls[..2].to_vec();
        assert!(new_peer(vec![RTCIceServer { urls: direct, ..got[0].clone() }]).await.is_ok());
        assert!(relay_servers(&json!({})).is_empty() && relay_servers(&json!({"relay": "x"})).is_empty());
    }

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
        assert!(!a.by_id.contains_key("222222222"));
        // Many IDs together are limited as well
        for i in 0..Attempts::MAX_ALL {
            a.failed(&i.to_string(), t0);
        }
        assert!(a.locked("333333333", t0));
        assert!(!a.locked("333333333", t0 + Attempts::LOCK));
    }
}
