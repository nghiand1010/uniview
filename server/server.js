// Uniview signaling server
// - Cấp ID cho mỗi máy, chuyển tiếp yêu cầu kết nối và tín hiệu WebRTC giữa 2 máy.
// - Không đi qua đây: hình ảnh màn hình và thao tác chuột/phím (đi thẳng P2P, mã hoá DTLS/SRTP).
const http = require('http');
const { WebSocketServer } = require('ws');

const PORT = Number(process.env.PORT) || 8080;
const MAX_MSG = 64 * 1024;

const clients = new Map(); // id -> ws
const pairs = new Map();   // id -> partner id (sau khi host đồng ý)

function randomId() {
  let id;
  do {
    id = String(100000000 + Math.floor(Math.random() * 900000000));
  } while (clients.has(id));
  return id;
}

function send(ws, msg) {
  if (ws && ws.readyState === ws.OPEN) ws.send(JSON.stringify(msg));
}

function unpair(id) {
  const partner = pairs.get(id);
  if (partner) {
    pairs.delete(partner);
    send(clients.get(partner), { type: 'bye', from: id });
  }
  pairs.delete(id);
}

const httpServer = http.createServer((req, res) => {
  res.writeHead(200, { 'Content-Type': 'text/plain; charset=utf-8' });
  res.end(`Uniview signaling server - online: ${clients.size}\n`);
});

const wss = new WebSocketServer({ server: httpServer, maxPayload: MAX_MSG });

wss.on('connection', (ws) => {
  ws.id = null;
  ws.isAlive = true;
  ws.on('pong', () => { ws.isAlive = true; });

  ws.on('message', (raw) => {
    let msg;
    try { msg = JSON.parse(raw); } catch { return; }
    if (!msg || typeof msg.type !== 'string') return;
    if (process.env.DEBUG) console.log(new Date().toISOString(), ws.id, '->', msg.to || '', msg.type);

    if (msg.type === 'register') {
      if (ws.id) return;
      const wanted = typeof msg.id === 'string' && /^\d{9}$/.test(msg.id) ? msg.id : null;
      ws.id = wanted && !clients.has(wanted) ? wanted : randomId();
      clients.set(ws.id, ws);
      send(ws, { type: 'registered', id: ws.id });
      return;
    }
    if (!ws.id) return;

    const target = clients.get(String(msg.to || ''));

    switch (msg.type) {
      // Máy điều khiển xin kết nối -> chuyển mật khẩu cho máy được điều khiển tự kiểm tra
      case 'connect':
        if (!target || msg.to === ws.id) {
          send(ws, { type: 'connect-response', from: msg.to, ok: false, reason: 'ID không tồn tại hoặc đang offline' });
          return;
        }
        send(target, { type: 'connect-request', from: ws.id, password: String(msg.password || '').slice(0, 64) });
        break;

      // Máy được điều khiển trả lời; nếu đồng ý thì server ghi nhận cặp
      case 'connect-response':
        if (!target) return;
        if (msg.ok) {
          unpair(ws.id);
          unpair(target.id);
          pairs.set(ws.id, target.id);
          pairs.set(target.id, ws.id);
        }
        send(target, { type: 'connect-response', from: ws.id, ok: !!msg.ok, reason: msg.reason });
        break;

      // Tín hiệu WebRTC chỉ được chuyển giữa 2 máy đã ghép cặp
      case 'signal':
        if (!target || pairs.get(ws.id) !== target.id) return;
        send(target, { type: 'signal', from: ws.id, data: msg.data });
        break;

      case 'bye':
        unpair(ws.id);
        break;
    }
  });

  ws.on('close', () => {
    if (process.env.DEBUG) console.log(new Date().toISOString(), ws.id, 'closed');
    if (!ws.id) return;
    unpair(ws.id);
    if (clients.get(ws.id) === ws) clients.delete(ws.id);
  });
});

// Ngắt các kết nối chết
setInterval(() => {
  for (const ws of wss.clients) {
    if (!ws.isAlive) { ws.terminate(); continue; }
    ws.isAlive = false;
    ws.ping();
  }
}, 30000);

httpServer.listen(PORT, () => {
  console.log(`Uniview signaling server listening on :${PORT}`);
});
