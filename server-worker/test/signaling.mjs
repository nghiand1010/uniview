// End-to-end checks of a running signaling server, with simulated machines.
//   node signaling.mjs ws://localhost:8080
// Works for both server-rs and server-worker (wrangler dev). Run it from the same computer: each simulated
// machine gets its own IP through forwarding headers, which are only trusted from localhost.
// Scenarios run at the same time; waiting for the 60-second limits to expire takes most of the ~70 seconds.

const URL_ = process.argv[2] || "ws://localhost:8080";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const run = Date.now() % 250;
let nextIp = 1;
const newIp = () => `10.${run}.${nextIp >> 8}.${nextIp++ & 255}`;
const newKey = () => crypto.randomUUID() + crypto.randomUUID();

class Machine {
  static async open(ip = newIp()) {
    const m = new Machine();
    m.ip = ip;
    m.inbox = [];
    m.closed = false;
    m.ws = new WebSocket(URL_, { headers: { "CF-Connecting-IP": ip, "X-Forwarded-For": ip } });
    m.ws.onmessage = (e) => m.inbox.push(JSON.parse(e.data));
    m.ws.onclose = () => (m.closed = true);
    await new Promise((ok, fail) => {
      m.ws.onopen = ok;
      m.ws.onerror = () => fail(new Error(`cannot connect to ${URL_}`));
    });
    m.ws.onerror = null;
    return m;
  }
  static async register({ id, key, ip } = {}) {
    const m = await Machine.open(ip);
    m.send({ type: "register", id, key });
    const r = await m.expect("registered");
    m.id = r.id;
    return m;
  }
  send(o) {
    this.ws.send(JSON.stringify(o));
  }
  async next(type, ms = 3000) {
    for (const end = Date.now() + ms; Date.now() < end; await sleep(10)) {
      const i = this.inbox.findIndex((m) => m.type === type);
      if (i >= 0) return this.inbox.splice(i, 1)[0];
    }
    return null;
  }
  async expect(type) {
    const m = await this.next(type);
    if (!m) throw new Error(`${this.id ?? "?"} did not receive "${type}", inbox: ${JSON.stringify(this.inbox)}`);
    return m;
  }
  async nothing(type, why) {
    const m = await this.next(type, 500);
    if (m) throw new Error(`${why}: got ${JSON.stringify(m)}`);
  }
  async close() {
    this.ws.close();
    for (let i = 0; i < 200 && !this.closed; i++) await sleep(10);
  }
}
function eq(a, b, what) {
  if (a !== b) throw new Error(`${what}: expected ${JSON.stringify(b)}, got ${JSON.stringify(a)}`);
}
// `viewer` asks, `host` answers
async function ask(viewer, host, answer) {
  viewer.send({ type: "connect", to: host.id, password: "pw" });
  const r = await host.expect("connect-request");
  eq(r.from, viewer.id, "connect-request.from");
  host.send({ type: "connect-response", to: viewer.id, ...answer });
  return viewer.expect("connect-response");
}
async function pair(viewer, host) {
  eq((await ask(viewer, host, { ok: true })).ok, true, "pairing");
}
async function paired(a, b, why) {
  for (const [x, y] of [[a, b], [b, a]]) {
    x.send({ type: "signal", to: y.id, data: { n: 1 } });
    if (!(await y.next("signal"))) throw new Error(`${why}: signal did not get through`);
  }
}
const bad = { ok: false, code: "bad_password", reason: "Wrong password" };

const tests = {
  "pairing, signal, bye": async () => {
    const [v, h, x] = await Promise.all([Machine.register(), Machine.register(), Machine.register()]);
    await pair(v, h);
    await paired(v, h, "paired machines");
    x.send({ type: "signal", to: h.id, data: {} });
    await h.nothing("signal", "outsider's signal was relayed");
    v.send({ type: "bye" });
    eq((await h.expect("bye")).from, v.id, "bye.from");
  },
  "1. outsider cannot break a session with a forged connect-response": async () => {
    const [v, h, x] = await Promise.all([Machine.register(), Machine.register(), Machine.register()]);
    await pair(v, h);
    for (const t of [v, h]) x.send({ type: "connect-response", to: t.id, ok: true });
    await Promise.all([v, h].flatMap((m) => [m.nothing("bye", "forged response"), m.nothing("connect-response", "forged response")]));
    await paired(v, h, "after forged responses");
  },
  "1. a late answer to an abandoned request cannot break a session": async () => {
    const [v, h, x] = await Promise.all([Machine.register(), Machine.register(), Machine.register()]);
    v.send({ type: "connect", to: x.id, password: "pw" });
    await x.expect("connect-request");
    await pair(v, h);
    x.send({ type: "connect-response", to: v.id, ok: true });
    await h.nothing("bye", "late answer");
    await paired(v, h, "after a late answer");
  },
  "1. an answer works only once": async () => {
    const [v, h] = await Promise.all([Machine.register(), Machine.register()]);
    await pair(v, h);
    h.send({ type: "connect-response", to: v.id, ok: true });
    await v.nothing("connect-response", "second answer");
  },
  "1. requests expire after 60 seconds": async () => {
    const [v, h] = await Promise.all([Machine.register(), Machine.register()]);
    v.send({ type: "connect", to: h.id, password: "pw" });
    await h.expect("connect-request");
    await sleep(61_500);
    h.send({ type: "connect-response", to: v.id, ok: true });
    await v.nothing("connect-response", "expired request");
  },
  "4. losing the server is not reported as hanging up": async () => {
    const key = newKey();
    const [v, h] = await Promise.all([Machine.register({ key }), Machine.register()]);
    await pair(v, h);
    const v2 = await Machine.register({ id: v.id, key }); // replaces the first connection
    eq((await h.expect("bye")).lost, true, "bye after a lost connection");
    await pair(v2, h);
    v2.send({ type: "bye" });
    eq((await h.expect("bye")).lost, undefined, "bye after hanging up");
  },
  "4. a pair can connect again without a bye": async () => {
    const [v, h] = await Promise.all([Machine.register(), Machine.register()]);
    await pair(v, h);
    await pair(v, h);
    await Promise.all([v.nothing("bye", "pairing again"), h.nothing("bye", "pairing again")]);
    await paired(v, h, "after pairing again");
  },
  "4. protocol versions are relayed": async () => {
    const [v, h] = await Promise.all([Machine.register(), Machine.register()]);
    for (const n of [1, undefined]) {
      v.send({ type: "connect", to: h.id, password: "pw", v: n });
      eq((await h.expect("connect-request")).v, n ?? 0, "version of the caller");
      h.send({ type: "connect-response", to: v.id, ok: true, v: n });
      eq((await v.expect("connect-response")).v, n ?? 0, "version of the host");
    }
  },
  "2. an owned ID needs its key": async () => {
    const key = newKey();
    const a = await Machine.register({ key });
    await a.close();
    await sleep(200);
    for (const k of [undefined, newKey(), 12345]) {
      const thief = await Machine.register({ id: a.id, key: k });
      if (thief.id === a.id) throw new Error(`ID taken with key ${k}`);
      await thief.close();
    }
    eq((await Machine.register({ id: a.id, key })).id, a.id, "ID returned to its owner");
  },
  "2. the owner replaces its old connection": async () => {
    const key = newKey();
    const [old, p1, p2] = await Promise.all([Machine.register({ key }), Machine.register(), Machine.register()]);
    await pair(p1, old);
    const now = await Machine.register({ id: old.id, key });
    eq(now.id, old.id, "ID after reconnecting");
    eq((await old.expect("error")).code, "replaced", "message to the old connection");
    eq((await p1.expect("bye")).from, old.id, "old peer is told");
    await pair(p2, now);
    await old.close();
    await now.nothing("bye", "closing the old connection");
    await paired(p2, now, "after the old connection closed");
  },
  "2. clients without a key still work": async () => {
    const a = await Machine.register();
    await a.close();
    await sleep(200);
    const b = await Machine.register({ id: a.id });
    eq(b.id, a.id, "old client gets its ID back");
    const c = await Machine.register({ id: a.id, key: newKey() });
    if (c.id === a.id) throw new Error("ID in use was given away");
    await paired2(c, b);
  },
  "3. wrong passwords are limited per IP": async () => {
    const ip = newIp();
    const [h1, h2, good] = await Promise.all([Machine.register(), Machine.register(), Machine.register()]);
    // Changing ID does not help, neither does changing target or leaving before the answer
    for (let i = 0; i < 4; i++) {
      const x = await Machine.register({ ip });
      const r = await ask(x, i % 2 ? h1 : h2, bad);
      eq(r.code, "bad_password", "code is relayed");
      eq(r.reason, "Wrong password", "reason is relayed");
      await x.close();
    }
    const x = await Machine.register({ ip });
    x.send({ type: "connect", to: h1.id, password: "no" });
    await h1.expect("connect-request");
    await x.close();
    await sleep(200);
    h1.send({ type: "connect-response", to: x.id, ...bad });
    await sleep(200);
    const y = await Machine.register({ ip });
    y.send({ type: "connect", to: h1.id, password: "no" });
    eq((await y.expect("connect-response")).code, "locked", "6th attempt");
    await h1.nothing("connect-request", "6th attempt reached the host");
    await pair(good, h1); // another IP is not affected
    await sleep(61_500);
    await pair(y, h2);
  },
  "3. a burst does not get around the limit": async () => {
    const [x, h] = await Promise.all([Machine.register(), Machine.register()]);
    for (let i = 0; i < 12; i++) x.send({ type: "connect", to: h.id, password: String(i) });
    await sleep(700);
    eq(h.inbox.filter((m) => m.type === "connect-request").length, 5, "requests that reached the host");
    eq((await x.expect("connect-response")).code, "rate_limited", "the others are refused");
  },
  "3. old hosts without codes are counted too": async () => {
    const [x, h] = await Promise.all([Machine.register(), Machine.register()]);
    for (let i = 0; i < 6; i++) await ask(x, h, { ok: false, reason: "Máy đối tác đang trong một phiên khác" });
    for (let i = 0; i < 5; i++) await ask(x, h, { ok: false, reason: "Sai mật khẩu" });
    x.send({ type: "connect", to: h.id, password: "pw" });
    eq((await x.expect("connect-response")).code, "locked", "after 5 wrong passwords");
  },
  "3. connect is limited per IP": async () => {
    const x = await Machine.register();
    for (let i = 0; i < 21; i++) {
      x.send({ type: "connect", to: "000000000", password: "" });
      eq((await x.expect("connect-response")).code, i < 20 ? "offline" : "rate_limited", `connect #${i + 1}`);
    }
  },
  "3. register is limited per IP": async () => {
    const ip = newIp();
    for (let i = 0; i < 30; i++) (await Machine.register({ ip })).ws.close(); // do not wait: it must fit in one window
    const x = await Machine.open(ip);
    x.send({ type: "register" });
    eq((await x.expect("error")).code, "rate_limited", "31st register");
    await Machine.register(); // another IP is not affected
  },
};
async function paired2(v, h) {
  await pair(v, h);
  await paired(v, h, "new and old client");
}

let failed = 0;
const warm = await Machine.open().catch((e) => (console.error(e.message), process.exit(2)));
await warm.close();
await Promise.all(
  Object.entries(tests).map(([name, f]) =>
    f().then(
      () => console.log(`ok    ${name}`),
      (e) => (failed++, console.log(`FAIL  ${name}\n      ${e.message}`)),
    ),
  ),
);
console.log(failed ? `${failed} of ${Object.keys(tests).length} failed` : "all passed");
process.exit(failed ? 1 : 0);
