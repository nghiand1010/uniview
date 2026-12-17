//! Uniview signaling server (Rust).
//! - Cấp ID cho mỗi máy, chuyển yêu cầu kết nối và tín hiệu WebRTC giữa 2 máy.
//! - Không đi qua đây: hình ảnh màn hình và thao tác chuột/phím (đi thẳng P2P, mã hoá DTLS).
//! Giao thức giống hệt server/server.js nên app Electron và app Rust đều dùng được.
//!
//! Chạy: uniview-server            (cổng 8080)
//!       PORT=8098 uniview-server   (hoặc: uniview-server 8098)

use futures_util::{SinkExt, StreamExt};
use rand::Rng;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::Message;

const MAX_MSG: usize = 64 * 1024;
const PING_EVERY: Duration = Duration::from_secs(30);
const DEAD_AFTER: Duration = Duration::from_secs(75);

struct Client {
    tx: UnboundedSender<Message>,
    conn: u64,
}

#[derive(Default)]
struct State {
    clients: HashMap<String, Client>,
    /// id -> đối tác (sau khi máy được điều khiển đồng ý)
    pairs: HashMap<String, String>,
    next_conn: u64,
}

type Shared = Arc<Mutex<State>>;

impl State {
    fn send(&self, id: &str, v: Value) {
        if let Some(c) = self.clients.get(id) {
            let _ = c.tx.send(Message::Text(v.to_string().into()));
        }
    }

    fn random_id(&self) -> String {
        let mut rng = rand::thread_rng();
        loop {
            let id = rng.gen_range(100_000_000u32..1_000_000_000).to_string();
            if !self.clients.contains_key(&id) {
                return id;
            }
        }
    }

    /// Huỷ ghép cặp và báo "bye" cho đối tác
    fn unpair(&mut self, id: &str) {
        if let Some(partner) = self.pairs.remove(id) {
            self.pairs.remove(&partner);
            self.send(&partner, json!({"type": "bye", "from": id}));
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

    let state: Shared = Arc::default();
    loop {
        let (stream, _) = listener.accept().await?;
        let state = state.clone();
        tokio::spawn(async move {
            let _ = stream.set_nodelay(true);
            if let Err(e) = handle(stream, state).await {
                log(format!("connection error: {e}"));
            }
        });
    }
}

/// Đọc trước phần header HTTP: nếu là WebSocket thì nâng cấp, nếu không thì trả trang trạng thái.
async fn handle(stream: TcpStream, state: Shared) -> anyhow_lite::Result<()> {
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
    let ws = tokio_tungstenite::accept_async_with_config(stream, Some(cfg)).await?;
    let (mut sink, mut source) = ws.split();
    let (tx, mut rx) = unbounded_channel::<Message>();

    // Luồng ghi: gửi mọi thứ trong hàng đợi ra socket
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
                            on_message(&state, &tx, conn, &mut my_id, v);
                        }
                    }
                    Message::Close(_) => break,
                    _ => {} // Ping/Pong do thư viện tự xử lý
                }
            }
            _ = ping.tick() => {
                if last_seen.elapsed() > DEAD_AFTER { break; }
                let _ = tx.send(Message::Ping(Vec::new().into()));
            }
        }
    }

    // Ngắt kết nối: huỷ ghép cặp, xoá khỏi danh sách
    if let Some(id) = &my_id {
        let mut st = state.lock().unwrap();
        st.unpair(id);
        if st.clients.get(id).map(|c| c.conn == conn).unwrap_or(false) {
            st.clients.remove(id);
        }
        log(format!("{id} closed (online {})", st.clients.len()));
    }
    drop(tx);
    let _ = writer.await;
    Ok(())
}

fn on_message(state: &Shared, tx: &UnboundedSender<Message>, conn: u64, my_id: &mut Option<String>, msg: Value) {
    let kind = msg["type"].as_str().unwrap_or("");
    let mut st = state.lock().unwrap();

    if kind == "register" {
        if my_id.is_some() {
            return;
        }
        let wanted = msg["id"].as_str().filter(|s| s.len() == 9 && s.chars().all(|c| c.is_ascii_digit()));
        let id = match wanted {
            Some(w) if !st.clients.contains_key(w) => w.to_string(),
            _ => st.random_id(),
        };
        st.clients.insert(id.clone(), Client { tx: tx.clone(), conn });
        st.send(&id, json!({"type": "registered", "id": id}));
        log(format!("{id} registered (online {})", st.clients.len()));
        *my_id = Some(id);
        return;
    }
    let Some(me) = my_id.clone() else { return };
    let to = msg["to"].as_str().unwrap_or("").to_string();
    let target_online = st.clients.contains_key(&to);
    log(format!("{me} -> {to} {kind}"));

    match kind {
        // Máy điều khiển xin kết nối -> chuyển mật khẩu để máy được điều khiển tự kiểm tra
        "connect" => {
            if !target_online || to == me {
                st.send(&me, json!({"type": "connect-response", "from": to, "ok": false, "reason": "ID không tồn tại hoặc đang offline"}));
                return;
            }
            let password: String = msg["password"].as_str().unwrap_or("").chars().take(64).collect();
            st.send(&to, json!({"type": "connect-request", "from": me, "password": password}));
        }
        // Máy được điều khiển trả lời; nếu đồng ý thì ghi nhận cặp
        "connect-response" => {
            if !target_online {
                return;
            }
            let ok = msg["ok"].as_bool().unwrap_or(false);
            if ok {
                st.unpair(&me);
                st.unpair(&to);
                st.pairs.insert(me.clone(), to.clone());
                st.pairs.insert(to.clone(), me.clone());
            }
            let mut reply = json!({"type": "connect-response", "from": me, "ok": ok});
            if let Some(r) = msg.get("reason") {
                reply["reason"] = r.clone();
            }
            st.send(&to, reply);
        }
        // Tín hiệu WebRTC chỉ được chuyển giữa 2 máy đã ghép cặp
        "signal" => {
            if st.pairs.get(&me) == Some(&to) {
                st.send(&to, json!({"type": "signal", "from": me, "data": msg["data"]}));
            }
        }
        "bye" => st.unpair(&me),
        _ => {}
    }
}

/// Kiểu lỗi gọn nhẹ (không cần thêm thư viện anyhow).
mod anyhow_lite {
    pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
}
