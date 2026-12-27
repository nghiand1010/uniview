// Uniview signaling server running on Cloudflare Workers (free, fixed *.workers.dev address).
// Same protocol as server/server.js and server-rs: register / connect / connect-response / signal / bye.
// All machines connect to ONE Durable Object ("global") so they can find each other.
// Uses WebSocket Hibernation: when there are no messages, the Durable Object sleeps and is not billed for run time.
// Per-connection info (id, peer) is stored in the socket's "attachment" so it survives hibernation.
// ID owners, unanswered connection requests and rate limits are in the Durable Object's SQLite storage,
// so that waiting for the object to hibernate does not reset them.
import { DurableObject } from "cloudflare:workers";

const MAX_MSG = 64 * 1024;
// A "connect" that has not been answered is forgotten after this long
const PENDING_TTL = 60_000;
// Per-IP limits, counted over RATE_WINDOW
const RATE_WINDOW = 60_000;
const MAX_REGISTER = 30;
const MAX_CONNECT = 20;
const MAX_BAD_PASSWORD = 5;
// Relaying through Cloudflare TURN, for machines that cannot reach each other directly. See README for the setup.
const RELAY_TTL = 4 * 3600; // seconds; a longer session reconnects by itself and gets new credentials
const RELAY_WINDOW = 3600_000;
const MAX_RELAY = 30; // credentials per IP and RELAY_WINDOW
const USAGE_FRESH = 5 * 60_000; // measure the traffic at most this often
const USAGE_RETRY = 60_000;
const USAGE_STALE = 3600_000; // go on with the last measurement for this long if measuring fails
// Any billing month fits into this many days, whatever day it starts on
const USAGE_DAYS = 31;

// Rate-limit key: the address itself for IPv4, the /64 network for IPv6 (one user usually has a whole /64)
export function ipKey(ip) {
  if (!ip.includes(":")) return ip;
  const v4 = ip.match(/^::ffff:(\d+\.\d+\.\d+\.\d+)$/i);
  if (v4) return v4[1];
  const [head, tail] = ip.toLowerCase().split("::");
  const h = head ? head.split(":") : [];
  const t = tail ? tail.split(":") : [];
  const groups = tail === undefined ? h : [...h, ...Array(Math.max(0, 8 - h.length - t.length)).fill("0"), ...t];
  return groups.slice(0, 4).map((g) => parseInt(g, 16).toString(16)).join(":") + "::/64";
}

async function sha256Hex(s) {
  const d = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(s));
  return [...new Uint8Array(d)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

// Protocol version of the sender, so that each side knows what the other understands. 0 = before 0.4
function version(msg) {
  return Number.isSafeInteger(msg.v) && msg.v >= 0 ? msg.v : 0;
}

// Versions before 0.3.0 send no code, only a Vietnamese reason
function isBadPassword(code, reason) {
  if (code !== undefined) return code === "bad_password";
  return typeof reason === "string" && reason.toLowerCase().includes("sai mật khẩu");
}

// Relaying needs the traffic to be measurable: Cloudflare itself has no spending limit for TURN
function relayConfigured(env) {
  return !!(env.TURN_KEY_ID && env.TURN_KEY_API_TOKEN && env.ACCOUNT_ID && env.ANALYTICS_TOKEN);
}

async function postJson(url, token, body) {
  const r = await fetch(url, {
    method: "POST",
    headers: { authorization: `Bearer ${token}`, "content-type": "application/json" },
    body: JSON.stringify(body),
    signal: AbortSignal.timeout(2000),
  });
  if (!r.ok) throw new Error(`HTTP ${r.status}`);
  return r.json();
}

// Bytes sent by TURN to its users (the part that costs money) in the last USAGE_DAYS days
async function measureUsage(env) {
  const day = (ago) => new Date(Date.now() - ago * 86400_000).toISOString().slice(0, 10);
  const query = `query ($account: string!, $from: Date!, $to: Date!) { viewer { accounts(filter: { accountTag: $account }) {
    callsTurnUsageAdaptiveGroups(limit: 1, filter: { date_geq: $from, date_leq: $to }) { sum { egressBytes } } } } }`;
  const variables = { account: env.ACCOUNT_ID, from: day(USAGE_DAYS - 1), to: day(0) };
  const url = `${env.CF_API || "https://api.cloudflare.com/client/v4"}/graphql`;
  const r = await postJson(url, env.ANALYTICS_TOKEN, { query, variables });
  const account = r.data?.viewer?.accounts?.[0];
  if (r.errors?.length || !account) throw new Error(r.errors?.[0]?.message || "account not found");
  return account.callsTurnUsageAdaptiveGroups[0]?.sum.egressBytes ?? 0;
}

async function relayCredentials(env) {
  const url = `${env.TURN_API || "https://rtc.live.cloudflare.com/v1/turn"}/keys/${env.TURN_KEY_ID}/credentials/generate-ice-servers`;
  const { iceServers } = await postJson(url, env.TURN_KEY_API_TOKEN, { ttl: RELAY_TTL });
  // UDP is best; TCP and TLS are for networks that block it (the app uses these since 0.5, older versions skip them)
  return iceServers
    .filter((s) => s.username)
    .map((s) => ({ ...s, urls: s.urls.filter((u) => /^turns?:/.test(u)) }));
}

export default {
  async fetch(request, env) {
    const hub = env.HUB.get(env.HUB.idFromName("global"));
    return hub.fetch(request);
  },
};

export class Hub extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.sql = ctx.storage.sql;
    this.lastSweep = 0;
    this.measuring = null;
    this.measureFailed = 0;
    // owners: id -> SHA-256 of the owner's key.
    // pending: "connect" forwarded to the controlled machine, waiting for its "connect-response".
    //   live = 0: superseded, can no longer create a pair, but a wrong password still counts.
    this.sql.exec(`
      CREATE TABLE IF NOT EXISTS owners (id TEXT PRIMARY KEY, hash TEXT NOT NULL) WITHOUT ROWID;
      CREATE TABLE IF NOT EXISTS pending (
        n INTEGER PRIMARY KEY AUTOINCREMENT, from_id TEXT, from_conn TEXT, to_id TEXT, to_conn TEXT,
        ip TEXT, at INTEGER, live INTEGER);
      CREATE TABLE IF NOT EXISTS rates (k TEXT PRIMARY KEY, n INTEGER, start INTEGER) WITHOUT ROWID;
      CREATE TABLE IF NOT EXISTS usage (one INTEGER PRIMARY KEY, bytes INTEGER, at INTEGER);
    `);
  }

  async fetch(request) {
    if ((request.headers.get("Upgrade") || "").toLowerCase() !== "websocket") {
      const online = this.ctx.getWebSockets().filter((ws) => this.att(ws).id).length;
      return new Response(`Uniview signaling server (Cloudflare Workers) - online: ${online}\nrelay: ${await this.relayState()}\n`, {
        headers: { "content-type": "text/plain; charset=utf-8" },
      });
    }
    const [client, server] = Object.values(new WebSocketPair());
    this.ctx.acceptWebSocket(server);
    // Cloudflare sets CF-Connecting-IP itself; clients cannot forge it
    const ip = ipKey(request.headers.get("CF-Connecting-IP") || "unknown");
    server.serializeAttachment({ id: null, partner: null, conn: crypto.randomUUID(), ip });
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
      if (!this.find(id) && !this.owner(id)) return id;
    }
  }
  owner(id) {
    return this.sql.exec("SELECT hash FROM owners WHERE id = ?", id).toArray()[0]?.hash;
  }
  // Choose the ID for a registration. An owned ID is only given to the holder of its key.
  assignId(wanted, keyHash) {
    const owner = wanted && this.owner(wanted);
    if (owner && owner === keyHash) return wanted;
    const id = wanted && !owner && !this.find(wanted) ? wanted : this.randomId();
    if (keyHash) this.sql.exec("INSERT INTO owners (id, hash) VALUES (?, ?)", id, keyHash);
    return id;
  }

  // "ready", or why there is no relaying right now
  async relayState() {
    if (!relayConfigured(this.env)) return "off";
    const last = () => this.sql.exec("SELECT bytes, at FROM usage").toArray()[0];
    const now = Date.now();
    if (now - (last()?.at ?? 0) >= USAGE_FRESH && now - this.measureFailed >= USAGE_RETRY) {
      this.measuring ??= measureUsage(this.env)
        .then((bytes) => {
          this.sql.exec("INSERT OR REPLACE INTO usage (one, bytes, at) VALUES (1, ?, ?)", bytes, Date.now());
        })
        .catch((e) => {
          this.measureFailed = Date.now();
          console.error("cannot measure the relay traffic:", e.message);
        })
        .finally(() => (this.measuring = null));
      await this.measuring;
    }
    const usage = last();
    if (!usage || Date.now() - usage.at >= USAGE_STALE) return "off, its traffic cannot be measured";
    return usage.bytes < Number(this.env.TURN_LIMIT_GB || 900) * 1e9 ? "ready" : "off, limit reached";
  }
  // TURN servers for a pair that has just been accepted; empty = none
  async relayFor(ip) {
    if (this.count("relay", ip, RELAY_WINDOW) >= MAX_RELAY) return [];
    this.hit("relay", ip, RELAY_WINDOW);
    if ((await this.relayState()) !== "ready") return [];
    return relayCredentials(this.env).catch((e) => {
      console.error("no relay credentials:", e.message);
      return [];
    });
  }

  count(limit, ip, window = RATE_WINDOW) {
    const row = this.sql.exec("SELECT n, start FROM rates WHERE k = ?", `${limit} ${ip}`).toArray()[0];
    return row && Date.now() - row.start < window ? row.n : 0;
  }
  hit(limit, ip, window = RATE_WINDOW) {
    const now = Date.now();
    this.sql.exec(
      `INSERT INTO rates (k, n, start) VALUES (?1, 1, ?2) ON CONFLICT (k) DO UPDATE SET
         n = CASE WHEN start > ?3 THEN n + 1 ELSE 1 END, start = CASE WHEN start > ?3 THEN start ELSE ?2 END`,
      `${limit} ${ip}`, now, now - window,
    );
  }
  // Why this IP may not connect right now: [code, reason], or null if it may
  connectRefusal(ip) {
    const bad = this.count("bad_password", ip);
    if (bad >= MAX_BAD_PASSWORD) return ["locked", "Sai mật khẩu quá nhiều lần, thử lại sau 1 phút"];
    // Unanswered attempts may all turn out to be wrong passwords: without counting them, a burst
    // sent before the first answer comes back would get past the limit.
    const waiting = this.sql
      .exec("SELECT COUNT(*) AS n FROM pending WHERE ip = ? AND at > ?", ip, Date.now() - PENDING_TTL)
      .one().n;
    if (bad + waiting >= MAX_BAD_PASSWORD || this.count("connect", ip) >= MAX_CONNECT) {
      return ["rate_limited", "Thao tác quá nhanh, thử lại sau 1 phút"];
    }
    return null;
  }
  // Drop expired rows, at most once per window
  sweep() {
    const now = Date.now();
    if (now - this.lastSweep < RATE_WINDOW) return;
    this.lastSweep = now;
    this.sql.exec("DELETE FROM pending WHERE at <= ?", now - PENDING_TTL);
    this.sql.exec("DELETE FROM rates WHERE start <= IIF(k LIKE 'relay %', ?, ?)", now - RELAY_WINDOW, now - RATE_WINDOW);
  }
  // Unpair and send "bye" to the peer. `lost` = this machine did not hang up, only its connection to the
  // server broke: the peers may still be connected to each other and should not end the session.
  unpair(ws, lost = false) {
    const me = this.att(ws);
    if (!me.partner) return;
    this.setAtt(ws, { partner: null });
    const p = this.find(me.partner);
    if (p && this.att(p).partner === me.id) {
      this.setAtt(p, { partner: null });
      this.send(p, { type: "bye", from: me.id, ...(lost && { lost }) });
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
    this.sweep();

    if (msg.type === "register") {
      // Older clients send no key: they get an ID as before, but it is not reserved for them
      const hasKey = typeof msg.key === "string" && msg.key.length >= 16 && msg.key.length <= 256;
      const keyHash = hasKey ? await sha256Hex(msg.key) : null;
      // No await below this line, so two registrations cannot interleave
      const me = this.att(ws);
      if (me.id || me.replaced || ws.readyState !== WebSocket.OPEN) return;
      if (this.count("register", me.ip) >= MAX_REGISTER) {
        this.send(ws, { type: "error", code: "rate_limited" });
        ws.close(4029, "rate_limited");
        return;
      }
      this.hit("register", me.ip);
      const wanted = typeof msg.id === "string" && /^\d{9}$/.test(msg.id) ? msg.id : null;
      const id = this.assignId(wanted, keyHash);
      const old = this.find(id);
      if (old) {
        // Right key, but an older connection still holds the ID: replace it
        this.unpair(old, true);
        this.setAtt(old, { id: null, replaced: true });
        this.send(old, { type: "error", code: "replaced" });
        try {
          old.close(4001, "replaced");
        } catch {}
      }
      this.setAtt(ws, { id, v: version(msg) });
      this.send(ws, { type: "registered", id, ...(relayConfigured(this.env) && { relay: true }) });
      return;
    }
    const me = this.att(ws);
    if (!me.id) return;
    const to = typeof msg.to === "string" ? msg.to : "";
    const target = to && to !== me.id ? this.find(to) : null;

    switch (msg.type) {
      // Controller requests a connection -> forward the password for the controlled machine to verify itself
      case "connect": {
        const refusal = this.connectRefusal(me.ip);
        if (refusal) {
          const [code, reason] = refusal;
          this.send(ws, { type: "connect-response", from: to, ok: false, code, reason });
          return;
        }
        this.hit("connect", me.ip); // also slows down scanning for IDs that are online
        if (!target) {
          this.send(ws, { type: "connect-response", from: to, ok: false, code: "offline", reason: "ID không tồn tại hoặc đang offline" });
          return;
        }
        // A machine waits for one answer at a time: earlier requests to others can no longer pair
        this.sql.exec("UPDATE pending SET live = 0 WHERE from_conn = ? AND to_id <> ? AND live = 1", me.conn, to);
        this.sql.exec(
          "INSERT INTO pending (from_id, from_conn, to_id, to_conn, ip, at, live) VALUES (?, ?, ?, ?, ?, ?, 1)",
          me.id, me.conn, to, this.att(target).conn, me.ip, Date.now(),
        );
        this.send(target, { type: "connect-request", from: me.id, password: String(msg.password ?? "").slice(0, 64), v: version(msg) });
        break;
      }
      // Controlled machine replies; only valid as the answer to a "connect" we forwarded to it
      case "connect-response": {
        const req = this.sql
          .exec(
            "SELECT * FROM pending WHERE from_id = ? AND to_conn = ? AND at > ? ORDER BY n LIMIT 1",
            to, me.conn, Date.now() - PENDING_TTL,
          )
          .toArray()[0];
        if (!req) return;
        this.sql.exec("DELETE FROM pending WHERE n = ?", req.n);
        const ok = msg.ok === true;
        const code = typeof msg.code === "string" ? msg.code.slice(0, 64) : undefined;
        // Counts even if the caller has already left
        if (!ok && isBadPassword(code, msg.reason)) this.hit("bad_password", req.ip);
        if (!req.live || !target || this.att(target).conn !== req.from_conn) return;
        if (ok) {
          // Already paired with each other: they are re-establishing their session, nobody hung up
          if (me.partner !== to) {
            this.unpair(ws);
            this.unpair(target);
          }
          // Neither side is waiting for another answer any more
          this.sql.exec("UPDATE pending SET live = 0 WHERE from_conn IN (?, ?) AND live = 1", me.conn, req.from_conn);
          this.setAtt(ws, { partner: to });
          this.setAtt(target, { partner: me.id });
        }
        const reply = { type: "connect-response", from: me.id, ok, v: version(msg) };
        if (code !== undefined) reply.code = code;
        if (msg.reason !== undefined) reply.reason = msg.reason;
        // Only if both understand it: an older controlled machine sends its signal without waiting for us
        if (ok && version(msg) >= 1 && this.att(target).v >= 1 && relayConfigured(this.env)) {
          const relay = await this.relayFor(req.ip);
          // Meanwhile one of them may have hung up or been replaced
          if (this.att(ws).partner !== to || this.att(target).partner !== me.id) {
            this.send(target, { type: "connect-response", from: me.id, ok: false, code: "offline" });
            return;
          }
          reply.relay = relay;
          this.send(target, reply);
          this.send(ws, { type: "relay", to, relay });
          return;
        }
        this.send(target, reply);
        break;
      }
      // WebRTC signals are only relayed between 2 paired machines
      case "signal":
        if (target && me.partner === to) this.send(target, { type: "signal", from: me.id, data: msg.data });
        break;
      case "bye":
        this.unpair(ws);
        break;
    }
  }

  // A replaced connection no longer has an ID or a partner, so closing it does not affect the new one
  async webSocketClose(ws) {
    this.unpair(ws, true);
    this.setAtt(ws, { id: null });
  }
  async webSocketError(ws) {
    this.unpair(ws, true);
    this.setAtt(ws, { id: null });
  }
}
