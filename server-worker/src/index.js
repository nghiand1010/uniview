// Uniview signaling server chạy trên Cloudflare Workers (miễn phí, địa chỉ cố định *.workers.dev).
// Cùng giao thức với server/server.js và server-rs: register / connect / connect-response / signal / bye.
// Mọi máy kết nối vào MỘT Durable Object ("global") để tìm thấy nhau.
// Dùng WebSocket Hibernation: khi không có tin nhắn, Durable Object ngủ và không tính thời gian chạy.
// Thông tin mỗi kết nối (id, đối tác) được lưu trong "attachment" của socket nên không mất khi ngủ.
import { DurableObject } from "cloudflare:workers";

const MAX_MSG = 64 * 1024;

export default {
  async fetch(request, env) {
    const hub = env.HUB.get(env.HUB.idFromName("global"));
    return hub.fetch(request);
  },
};

export class Hub extends DurableObject {
  async fetch(request) {
    if ((request.headers.get("Upgrade") || "").toLowerCase() !== "websocket") {
      const online = this.ctx.getWebSockets().filter((ws) => this.att(ws).id).length;
      return new Response(`Uniview signaling server (Cloudflare Workers) - online: ${online}\n`, {
        headers: { "content-type": "text/plain; charset=utf-8" },
      });
    }
    const [client, server] = Object.values(new WebSocketPair());
    this.ctx.acceptWebSocket(server);
    server.serializeAttachment({ id: null, partner: null });
    return new Response(null, { status: 101, webSocket: client });
  }

  att(ws) {
    return ws.deserializeAttachment() || {};
  }
  setAtt(ws, patch) {
    ws.serializeAttachment({ ...this.att(ws), ...patch });
  }
  find(id) {
    if (!id) return null;
    return this.ctx.getWebSockets().find((ws) => this.att(ws).id === id) || null;
  }
  send(ws, obj) {
    try {
      ws.send(JSON.stringify(obj));
    } catch {}
  }
  randomId() {
    for (;;) {
      const n = 100000000 + (crypto.getRandomValues(new Uint32Array(1))[0] % 900000000);
      const id = String(n);
      if (!this.find(id)) return id;
    }
  }
  // Huỷ ghép cặp và báo "bye" cho đối tác
  unpair(ws) {
    const me = this.att(ws);
    if (!me.partner) return;
    this.setAtt(ws, { partner: null });
    const p = this.find(me.partner);
    if (p && this.att(p).partner === me.id) {
      this.setAtt(p, { partner: null });
      this.send(p, { type: "bye", from: me.id });
    }
  }

  async webSocketMessage(ws, raw) {
    if (typeof raw !== "string" || raw.length > MAX_MSG) return;
    let msg;
    try {
      msg = JSON.parse(raw);
    } catch {
      return;
    }
    if (!msg || typeof msg !== "object") return;
    const me = this.att(ws);

    if (msg.type === "register") {
      if (me.id) return;
      const wanted = typeof msg.id === "string" && /^\d{9}$/.test(msg.id) ? msg.id : null;
      const id = wanted && !this.find(wanted) ? wanted : this.randomId();
      this.setAtt(ws, { id });
      this.send(ws, { type: "registered", id });
      return;
    }
    if (!me.id) return;
    const to = typeof msg.to === "string" ? msg.to : "";
    const target = to && to !== me.id ? this.find(to) : null;

    switch (msg.type) {
      // Máy điều khiển xin kết nối -> chuyển mật khẩu để máy được điều khiển tự kiểm tra
      case "connect":
        if (!target) {
          this.send(ws, { type: "connect-response", from: to, ok: false, reason: "ID không tồn tại hoặc đang offline" });
          return;
        }
        this.send(target, { type: "connect-request", from: me.id, password: String(msg.password ?? "").slice(0, 64) });
        break;
      // Máy được điều khiển trả lời; nếu đồng ý thì ghi nhận cặp
      case "connect-response": {
        if (!target) return;
        const ok = msg.ok === true;
        if (ok) {
          this.unpair(ws);
          this.unpair(target);
          this.setAtt(ws, { partner: to });
          this.setAtt(target, { partner: me.id });
        }
        const reply = { type: "connect-response", from: me.id, ok };
        if (msg.reason !== undefined) reply.reason = msg.reason;
        this.send(target, reply);
        break;
      }
      // Tín hiệu WebRTC chỉ được chuyển giữa 2 máy đã ghép cặp
      case "signal":
        if (target && me.partner === to) this.send(target, { type: "signal", from: me.id, data: msg.data });
        break;
      case "bye":
        this.unpair(ws);
        break;
    }
  }

  async webSocketClose(ws) {
    this.unpair(ws);
    this.setAtt(ws, { id: null });
  }
  async webSocketError(ws) {
    this.unpair(ws);
    this.setAtt(ws, { id: null });
  }
}
