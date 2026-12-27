//! Uniview signaling server (Rust).
//! - Assigns an ID to each machine and relays connection requests and WebRTC signaling between 2 machines.
//! - Does NOT pass through here: screen images and mouse/keyboard input (direct P2P, DTLS-encrypted).
//! The protocol is identical to server/server.js, so both the Electron app and the Rust app can use it.
//!
//! Run:  uniview-server            (port 8080)
//!       PORT=8098 uniview-server   (or: uniview-server 8098)
//! ID ownership (id -> SHA-256 of the owner's key) is kept in uniview-ids.json in the working
//! directory; set UNIVIEW_DATA to use another path.
//!
//! For machines that cannot reach each other directly, a TURN server such as coturn can relay (encrypted) data:
//!       UNIVIEW_TURN=turn:turn.example.com:3478  UNIVIEW_TURN_SECRET=<static-auth-secret of coturn>
//! Several addresses are separated by commas; "turns:host:443?transport=tcp" is for networks that block UDP.

use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use hmac::{KeyInit, Mac};
use rand::Rng;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::HeaderMap;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::Message;

const MAX_MSG: usize = 64 * 1024;
const PING_EVERY: Duration = Duration::from_secs(30);
const DEAD_AFTER: Duration = Duration::from_secs(75);


/// A "connect" that has not been answered is forgotten after this long.
const PENDING_TTL: Duration = Duration::from_secs(60);
/// Per-IP limits, counted over RATE_WINDOW.
const RATE_WINDOW: Duration = Duration::from_secs(60);
const MAX_REGISTER: u32 = 30;
const MAX_CONNECT: u32 = 20;
const MAX_BAD_PASSWORD: u32 = 5;

/// How long relay credentials work. A longer session reconnects by itself and gets new ones.
const RELAY_TTL: Duration = Duration::from_secs(4 * 3600);

struct Client {
    tx: UnboundedSender<Message>,
    conn: u64,
    /// Protocol version of the app
    v: u64,
}

/// A TURN server that accepts credentials made from a shared secret ("TURN REST API")
struct Turn {
    urls: Vec<String>,
    secret: String,
}

impl Turn {
    fn from_env() -> std::io::Result<Option<Self>> {
        let var = |name| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
        match (var("UNIVIEW_TURN"), var("UNIVIEW_TURN_SECRET")) {
            (None, None) => Ok(None),
            (Some(urls), Some(secret)) => Ok(Some(Self { urls: urls.split(',').map(|u| u.trim().into()).collect(), secret })),
            _ => Err(std::io::Error::other("UNIVIEW_TURN and UNIVIEW_TURN_SECRET must be set together")),
        }
    }

    fn credentials(&self, now: Duration) -> Value {
        let username = (now + RELAY_TTL).as_secs().to_string();
        let mut mac = hmac::Hmac::<sha1::Sha1>::new_from_slice(self.secret.as_bytes()).expect("any length");
        mac.update(username.as_bytes());
        let credential = base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes());
        json!([{"urls": self.urls, "username": username, "credential": credential}])
    }
}

/// A "connect" forwarded to the controlled machine and still waiting for its "connect-response".
struct Pending {
    from: String,
    from_conn: u64,
    to: String,
    to_conn: u64,
    ip: String,
    at: Instant,
    /// false = superseded: it can no longer create a pair, but a wrong password still counts
    live: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Limit {
    Register,
    Connect,
    BadPassword,
}

#[derive(Default)]
struct State {
    clients: HashMap<String, Client>,
    /// id -> peer (after the controlled machine accepts)
    pairs: HashMap<String, String>,
    pending: Vec<Pending>,
    /// id -> SHA-256 (hex) of its owner's key
    owners: HashMap<String, String>,
    owners_dirty: bool,
    /// (limit, ip) -> (count, start of the window)
    rates: HashMap<(Limit, String), (u32, Instant)>,
    next_conn: u64,
    turn: Option<Turn>,
}

type Shared = Arc<Mutex<State>>;

impl State {
    fn send(&self, id: &str, v: Value) {
        if let Some(c) = self.clients.get(id) {
            let _ = c.tx.send(text(v));
        }
    }

    /// Is `conn` the connection currently holding this ID?
    fn is_current(&self, id: &str, conn: u64) -> bool {
        self.clients.get(id).is_some_and(|c| c.conn == conn)
    }

    fn random_id(&self) -> String {
        let mut rng = rand::thread_rng();
        loop {
            let id = rng.gen_range(100_000_000u32..1_000_000_000).to_string();
            if !self.clients.contains_key(&id) && !self.owners.contains_key(&id) {
                return id;
            }
        }
    }

    /// Choose the ID for a registration. An owned ID is only given to the holder of its key.
    fn assign_id(&mut self, wanted: Option<&str>, key_hash: Option<String>) -> String {
        let id = match wanted {
            Some(w) => match self.owners.get(w) {
                Some(owner) if Some(owner) == key_hash.as_ref() => return w.to_string(),
                None if !self.clients.contains_key(w) => w.to_string(),
                _ => self.random_id(),
            },
            None => self.random_id(),
        };
        if let Some(h) = key_hash {
            self.owners.insert(id.clone(), h);
            self.owners_dirty = true;
        }
        id
    }

    /// Unpair and send "bye" to the peer. `lost` = this machine did not hang up, only its connection to the
    /// server broke: the peers may still be connected to each other and should not end the session.
    fn unpair(&mut self, id: &str, lost: bool) {
        if let Some(partner) = self.pairs.remove(id) {
            self.pairs.remove(&partner);
            let mut bye = json!({"type": "bye", "from": id});
            if lost {
                bye["lost"] = true.into();
            }
            self.send(&partner, bye);
        }
    }

    fn count(&self, limit: Limit, ip: &str) -> u32 {
        match self.rates.get(&(limit, ip.to_string())) {
            Some((n, start)) if start.elapsed() < RATE_WINDOW => *n,
            _ => 0,
        }
    }

    fn hit(&mut self, limit: Limit, ip: &str) {
        let e = self.rates.entry((limit, ip.to_string())).or_insert((0, Instant::now()));
        if e.1.elapsed() >= RATE_WINDOW {
            *e = (0, Instant::now());
        }
        e.0 += 1;
    }

    /// Why this IP may not connect right now, if it may not.
    fn connect_refusal(&self, ip: &str) -> Option<(&'static str, &'static str)> {
        let bad = self.count(Limit::BadPassword, ip);
        if bad >= MAX_BAD_PASSWORD {
            return Some(("locked", "Sai mật khẩu quá nhiều lần, thử lại sau 1 phút"));
        }
        // Unanswered attempts may all turn out to be wrong passwords: without counting them, a burst
        // sent before the first answer comes back would get past the limit.
        let waiting = self.pending.iter().filter(|p| p.ip == ip && p.at.elapsed() < PENDING_TTL).count() as u32;
        if bad + waiting >= MAX_BAD_PASSWORD || self.count(Limit::Connect, ip) >= MAX_CONNECT {
            return Some(("rate_limited", "Thao tác quá nhanh, thử lại sau 1 phút"));
        }
        None
    }

    fn sweep(&mut self) {
        self.pending.retain(|p| p.at.elapsed() < PENDING_TTL);
        self.rates.retain(|_, (_, start)| start.elapsed() < RATE_WINDOW);
    }
}

fn text(v: Value) -> Message {
    Message::Text(v.to_string().into())
}

fn sha256_hex(s: &str) -> String {
    Sha256::digest(s.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// Rate-limit key: the address itself for IPv4, the /64 network for IPv6 (one user usually has a whole /64).
fn ip_key(ip: IpAddr) -> String {
    match ip.to_canonical() {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => {
            let s = v6.segments();
            format!("{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3])
        }
    }
}

/// Forwarding headers are only trusted when the connection comes from this machine (a tunnel or
/// reverse proxy); anyone else could write whatever they like in them.
fn client_ip(peer: IpAddr, headers: &HeaderMap) -> IpAddr {
    if !peer.to_canonical().is_loopback() {
        return peer;
    }
    // The last X-Forwarded-For entry is the one added by the proxy next to us; earlier ones come from the client.
    let forwarded = headers
        .get_all("x-forwarded-for")
        .iter()
        .next_back()
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.rsplit(',').next())
        .and_then(|v| v.trim().parse().ok());
    let cloudflare = || headers.get("cf-connecting-ip")?.to_str().ok()?.trim().parse().ok();
    forwarded.or_else(cloudflare).unwrap_or(peer)
}

fn load_owners(path: &Path) -> std::io::Result<HashMap<String, String>> {
    match std::fs::read(path) {
        // A damaged file is an error: starting empty would overwrite it and free every ID
        Ok(data) => serde_json::from_slice(&data).map_err(std::io::Error::other),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(HashMap::new()),
        Err(e) => Err(e),
    }
}

fn save_owners(path: &Path, owners: &HashMap<String, String>) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec(owners)?)?;
    std::fs::rename(&tmp, path)
}

/// Write the owners file shortly after a change, and drop expired entries now and then.
async fn housekeeping(state: Shared, path: PathBuf) {
    let mut last_sweep = Instant::now();
    loop {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let snapshot = {
            let mut st = state.lock().unwrap();
            if last_sweep.elapsed() > RATE_WINDOW {
                last_sweep = Instant::now();
                st.sweep();
            }
            std::mem::take(&mut st.owners_dirty).then(|| st.owners.clone())
        };
        if let Some(owners) = snapshot {
            let p = path.clone();
            let saved = tokio::task::spawn_blocking(move || save_owners(&p, &owners)).await;
            if !matches!(saved, Ok(Ok(()))) {
                eprintln!("cannot write {}: {saved:?}", path.display());
                state.lock().unwrap().owners_dirty = true;
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        }
    }
}

fn log(msg: impl AsRef<str>) {
    if std::env::var_os("DEBUG").is_some() {
        println!("{} {}", chrono_now(), msg.as_ref());
    }
}

fn chrono_now() -> String {
    let s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    format!("[{:02}:{:02}:{:02} UTC]", (s / 3600) % 24, (s / 60) % 60, s % 60)
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let port: u16 = std::env::args()
        .nth(1)
        .or_else(|| std::env::var("PORT").ok())
        .and_then(|p| p.parse().ok())
        .unwrap_or(8080);
    let listener = TcpListener::bind(("0.0.0.0", port)).await?;
    println!("Uniview signaling server (Rust) listening on :{port}");

    let data = PathBuf::from(std::env::var_os("UNIVIEW_DATA").unwrap_or_else(|| "uniview-ids.json".into()));
    let owners = load_owners(&data)
        .map_err(|e| std::io::Error::other(format!("cannot read {}: {e}", data.display())))?;
    println!("{} owned IDs in {}", owners.len(), data.display());
    let turn = Turn::from_env()?;
    println!("relay: {}", turn.as_ref().map_or("off".into(), |t| t.urls.join(", ")));
    let state: Shared = Arc::new(Mutex::new(State { owners, turn, ..Default::default() }));
    tokio::spawn(housekeeping(state.clone(), data));
    loop {
        let (stream, peer) = listener.accept().await?;
        let state = state.clone();
        tokio::spawn(async move {
            let _ = stream.set_nodelay(true);
            if let Err(e) = handle(stream, peer, state).await {
                log(format!("connection error: {e}"));
            }
        });
    }
}

/// Peek at the HTTP header: upgrade if it is a WebSocket request, otherwise return a status page.
async fn handle(stream: TcpStream, peer: SocketAddr, state: Shared) -> anyhow_lite::Result<()> {
    let mut buf = [0u8; 4096];
    let deadline = Instant::now() + Duration::from_secs(10);
    let header = loop {
        let n = stream.peek(&mut buf).await?;
        let text = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
        if text.contains("\r\n\r\n") || n == buf.len() {
            break text;
        }
        if n == 0 || Instant::now() > deadline {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    };

    if !header.contains("upgrade: websocket") {
        let online = state.lock().unwrap().clients.len();
        let body = format!("Uniview signaling server (Rust) - online: {online}\n");
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut stream = stream;
        let _ = stream.read(&mut buf).await;
        stream.write_all(resp.as_bytes()).await?;
        let _ = stream.shutdown().await;
        return Ok(());
    }

    let cfg = WebSocketConfig::default().max_message_size(Some(MAX_MSG)).max_frame_size(Some(MAX_MSG));
    let mut ip = peer.ip();
    #[allow(clippy::result_large_err)] // signature required by tungstenite
    let read_ip = |req: &Request, resp: Response| -> Result<Response, ErrorResponse> {
        ip = client_ip(peer.ip(), req.headers());
        Ok(resp)
    };
    let ws = tokio_tungstenite::accept_hdr_async_with_config(stream, read_ip, Some(cfg)).await?;
    let ip = ip_key(ip);
    let (mut sink, mut source) = ws.split();
    let (tx, mut rx) = unbounded_channel::<Message>();

    // Writer task: send everything in the queue out to the socket
    let writer = tokio::spawn(async move {
        while let Some(m) = rx.recv().await {
            if sink.send(m).await.is_err() {
                break;
            }
        }
        let _ = sink.close().await;
    });

    let conn = {
        let mut st = state.lock().unwrap();
        st.next_conn += 1;
        st.next_conn
    };
    let mut my_id: Option<String> = None;
    let mut last_seen = Instant::now();
    let mut ping = tokio::time::interval(PING_EVERY);
    ping.tick().await;

    loop {
        tokio::select! {
            msg = source.next() => {
                let Some(Ok(msg)) = msg else { break };
                last_seen = Instant::now();
                match msg {
                    Message::Text(t) => {
                        if let Ok(v) = serde_json::from_str::<Value>(&t) {
                            on_message(&state, &tx, conn, &ip, &mut my_id, v);
                        }
                    }
                    Message::Close(_) => break,
                    _ => {} // Ping/Pong are handled by the library
                }
            }
            _ = ping.tick() => {
                if last_seen.elapsed() > DEAD_AFTER { break; }
                let _ = tx.send(Message::Ping(Vec::new().into()));
            }
        }
    }

    // Disconnect: unpair and remove from the list, unless a newer connection has taken over this ID
    if let Some(id) = &my_id {
        let mut st = state.lock().unwrap();
        if st.is_current(id, conn) {
            st.unpair(id, true);
            st.clients.remove(id);
        }
        log(format!("{id} closed (online {})", st.clients.len()));
    }
    drop(tx);
    let _ = writer.await;
    Ok(())
}

fn on_message(state: &Shared, tx: &UnboundedSender<Message>, conn: u64, ip: &str, my_id: &mut Option<String>, msg: Value) {
    let kind = msg["type"].as_str().unwrap_or("");
    let mut st = state.lock().unwrap();

    if kind == "register" {
        if my_id.is_some() {
            return;
        }
        if st.count(Limit::Register, ip) >= MAX_REGISTER {
            let _ = tx.send(text(json!({"type": "error", "code": "rate_limited"})));
            let _ = tx.send(Message::Close(None));
            return;
        }
        st.hit(Limit::Register, ip);
        let wanted = msg["id"].as_str().filter(|s| s.len() == 9 && s.chars().all(|c| c.is_ascii_digit()));
        // Older clients send no key: they get an ID as before, but it is not reserved for them
        let key_hash = msg["key"].as_str().filter(|k| (16..=256).contains(&k.len())).map(sha256_hex);
        let id = st.assign_id(wanted, key_hash);
        if st.clients.contains_key(&id) {
            // Right key, but an older connection still holds the ID: replace it
            st.unpair(&id, true);
            if let Some(old) = st.clients.remove(&id) {
                let _ = old.tx.send(text(json!({"type": "error", "code": "replaced"})));
                let _ = old.tx.send(Message::Close(None));
            }
        }
        st.clients.insert(id.clone(), Client { tx: tx.clone(), conn, v: version(&msg) });
        let mut reply = json!({"type": "registered", "id": id});
        if st.turn.is_some() {
            reply["relay"] = true.into();
        }
        st.send(&id, reply);
        log(format!("{id} registered (online {})", st.clients.len()));
        *my_id = Some(id);
        return;
    }
    let Some(me) = my_id.clone() else { return };
    if !st.is_current(&me, conn) {
        return; // this connection was replaced
    }
    let to = msg["to"].as_str().unwrap_or("").to_string();
    let target_online = st.clients.contains_key(&to);
    log(format!("{me} -> {to} {kind}"));

    match kind {
        // Controller requests a connection -> forward the password for the controlled machine to verify itself
        "connect" => {
            if let Some((code, reason)) = st.connect_refusal(ip) {
                st.send(&me, json!({"type": "connect-response", "from": to, "ok": false, "code": code, "reason": reason}));
                return;
            }
            if !target_online || to == me {
                st.hit(Limit::Connect, ip); // also slows down scanning for IDs that are online
                st.send(&me, json!({"type": "connect-response", "from": to, "ok": false, "code": "offline", "reason": "ID không tồn tại hoặc đang offline"}));
                return;
            }
            st.hit(Limit::Connect, ip);
            let to_conn = st.clients[&to].conn;
            // A machine waits for one answer at a time: earlier requests to others can no longer pair
            for p in st.pending.iter_mut().filter(|p| p.from_conn == conn && p.to != to) {
                p.live = false;
            }
            st.pending.push(Pending {
                from: me.clone(),
                from_conn: conn,
                to: to.clone(),
                to_conn,
                ip: ip.to_string(),
                at: Instant::now(),
                live: true,
            });
            let password: String = msg["password"].as_str().unwrap_or("").chars().take(64).collect();
            st.send(&to, json!({"type": "connect-request", "from": me, "password": password, "v": version(&msg)}));
        }
        // Controlled machine replies; only valid as the answer to a "connect" we forwarded to it
        "connect-response" => {
            let asked = |p: &Pending| p.from == to && p.to == me && p.to_conn == conn && p.at.elapsed() < PENDING_TTL;
            let Some(i) = st.pending.iter().position(asked) else { return };
            let req = st.pending.remove(i);
            let ok = msg["ok"].as_bool().unwrap_or(false);
            let code = msg["code"].as_str().map(|c| c.chars().take(64).collect::<String>());
            if !ok && is_bad_password(code.as_deref(), &msg["reason"]) {
                st.hit(Limit::BadPassword, &req.ip); // counts even if the caller has already left
            }
            if !req.live || !st.is_current(&to, req.from_conn) {
                return;
            }
            if ok {
                // Already paired with each other: they are re-establishing their session, nobody hung up
                if st.pairs.get(&me) != Some(&to) {
                    st.unpair(&me, false);
                    st.unpair(&to, false);
                }
                // Neither side is waiting for another answer any more
                for p in st.pending.iter_mut().filter(|p| p.from_conn == conn || p.from_conn == req.from_conn) {
                    p.live = false;
                }
                st.pairs.insert(me.clone(), to.clone());
                st.pairs.insert(to.clone(), me.clone());
            }
            let mut reply = json!({"type": "connect-response", "from": me, "ok": ok, "v": version(&msg)});
            if let Some(c) = code {
                reply["code"] = c.into();
            }
            if let Some(r) = msg.get("reason") {
                reply["reason"] = r.clone();
            }
            // Only if both understand it
            let both = ok && version(&msg) >= 1 && st.clients[&to].v >= 1;
            if let Some(turn) = st.turn.as_ref().filter(|_| both) {
                let relay = turn.credentials(SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default());
                st.send(&me, json!({"type": "relay", "to": to, "relay": relay}));
                reply["relay"] = relay;
            }
            st.send(&to, reply);
        }
        // WebRTC signals are only relayed between 2 paired machines
        "signal" => {
            if st.pairs.get(&me) == Some(&to) {
                st.send(&to, json!({"type": "signal", "from": me, "data": msg["data"]}));
            }
        }
        "bye" => st.unpair(&me, false),
        _ => {}
    }
}

/// Protocol version of the sender, so that each side knows what the other understands. 0 = before 0.4.
fn version(msg: &Value) -> u64 {
    msg["v"].as_u64().unwrap_or(0)
}

/// Versions before 0.3.0 send no code, only a Vietnamese reason.
fn is_bad_password(code: Option<&str>, reason: &Value) -> bool {
    match code {
        Some(c) => c == "bad_password",
        None => reason.as_str().is_some_and(|r| r.to_lowercase().contains("sai mật khẩu")),
    }
}

/// Lightweight error type (no need for the anyhow crate).
mod anyhow_lite {
    pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forwarded_headers_only_from_localhost() {
        let mut h = HeaderMap::new();
        h.insert("cf-connecting-ip", "198.51.100.7".parse().unwrap());
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        assert_eq!(client_ip(ip("203.0.113.9"), &h), ip("203.0.113.9"));
        assert_eq!(client_ip(ip("127.0.0.1"), &h), ip("198.51.100.7"));
        // The client can prepend fake entries; only the last one is ours
        h.insert("x-forwarded-for", "1.2.3.4, 198.51.100.8".parse().unwrap());
        assert_eq!(client_ip(ip("::ffff:127.0.0.1"), &h), ip("198.51.100.8"));
        assert_eq!(client_ip(ip("203.0.113.9"), &h), ip("203.0.113.9"));
        assert_eq!(client_ip(ip("::1"), &HeaderMap::new()), ip("::1"));
    }

    #[test]
    fn ipv6_is_grouped_by_64() {
        let k = |s: &str| ip_key(s.parse().unwrap());
        assert_eq!(k("2001:db8:1:2::1"), k("2001:db8:1:2:ffff::9"));
        assert_ne!(k("2001:db8:1:2::1"), k("2001:db8:1:3::1"));
        assert_eq!(k("::ffff:192.0.2.1"), "192.0.2.1");
    }

    #[test]
    fn relay_credentials_follow_the_turn_rest_api() {
        let turn = Turn { urls: vec!["turn:a:3478".into()], secret: "north".into() };
        let c = turn.credentials(Duration::from_secs(1_433_895_918 - 4 * 3600));
        // openssl dgst -sha1 -hmac north -binary | base64
        assert_eq!(c[0]["username"], "1433895918");
        assert_eq!(c[0]["credential"], "3dkl8uIBelQlraT8v9eCSJTyt+U=");
    }

    #[test]
    fn damaged_owner_file_is_an_error() {
        let p = std::env::temp_dir().join(format!("uniview-ids-test-{}.json", std::process::id()));
        assert!(load_owners(&p).unwrap().is_empty());
        let owners = HashMap::from([("123456789".to_string(), sha256_hex("k"))]);
        save_owners(&p, &owners).unwrap();
        assert_eq!(load_owners(&p).unwrap(), owners);
        std::fs::write(&p, "{broken").unwrap();
        assert!(load_owners(&p).is_err());
        std::fs::remove_file(&p).unwrap();
    }
}
