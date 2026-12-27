// Checks how the Worker hands out access to Cloudflare TURN, against a made-up Cloudflare API.
//   node turn.mjs            (starts `wrangler dev` by itself, takes about 30 seconds)
// With "serve <port> <secret>" it only runs the made-up API; its credentials work with native/examples/turn.rs.
import { createServer } from "node:http";
import { createHmac } from "node:crypto";
import { spawn, execSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const serve = process.argv[2] === "serve";
const API = serve ? Number(process.argv[3]) : 9700;
const SECRET = process.argv[4] || "north";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const requests = [];

// The path starts with the traffic to report in GB, or with what goes wrong
createServer(async (req, res) => {
  let body = "";
  for await (const c of req) body += c;
  body = JSON.parse(body);
  const [, mode, ...path] = req.url.split("/");
  requests.push({ mode, path: path.join("/"), body, auth: req.headers.authorization });
  const reply = (status, o) => res.writeHead(status, { "content-type": "application/json" }).end(JSON.stringify(o));
  if (path.at(-1) === "graphql") {
    if (mode === "denied") return reply(200, { data: null, errors: [{ message: "not authorized" }] });
    const groups = mode === "unused" ? [] : [{ sum: { egressBytes: Number(mode) * 1e9 } }];
    return reply(200, { data: { viewer: { accounts: [{ callsTurnUsageAdaptiveGroups: groups }] } }, errors: null });
  }
  const username = String(Math.floor(Date.now() / 1000) + body.ttl);
  const credential = createHmac("sha1", SECRET).update(username).digest("base64");
  const host = process.env.TURN_HOST || "turn.example.com:3478";
  const urls = [`turn:${host}?transport=udp`, `turn:${host}?transport=tcp`, "turns:turn.example.com:5349?transport=tcp"];
  reply(201, { iceServers: [{ urls: ["stun:stun.example.com:3478"] }, { urls, username, credential }] });
}).listen(API, "127.0.0.1");
if (serve) await new Promise(() => {});

class Machine {
  static async register(port, v) {
    const m = new Machine();
    m.inbox = [];
    m.ws = new WebSocket(`ws://127.0.0.1:${port}`);
    m.ws.onmessage = (e) => m.inbox.push(JSON.parse(e.data));
    await new Promise((ok, fail) => ((m.ws.onopen = ok), (m.ws.onerror = fail)));
    m.send({ type: "register", v });
    m.registered = await m.next("registered");
    m.id = m.registered.id;
    return m;
  }
  send(o) {
    this.ws.send(JSON.stringify(o));
  }
  async next(type, ms = 4000) {
    for (const end = Date.now() + ms; Date.now() < end; await sleep(10)) {
      const i = this.inbox.findIndex((m) => m.type === type);
      if (i >= 0) return this.inbox.splice(i, 1)[0];
    }
    return null;
  }
}
// The viewer's answer and the host's "relay" message
async function pair(port, viewerV, hostV) {
  const [v, h] = await Promise.all([Machine.register(port, viewerV), Machine.register(port, hostV)]);
  v.send({ type: "connect", to: h.id, password: "pw", v: viewerV });
  await h.next("connect-request");
  h.send({ type: "connect-response", to: v.id, ok: true, v: hostV });
  const answer = await v.next("connect-response");
  return { v, h, answer, relay: await h.next("relay", answer?.relay ? 2000 : 500) };
}
let failed = 0;
function check(name, ok, got) {
  if (!ok) failed++;
  console.log(ok ? `ok    ${name}` : `FAIL  ${name}: ${JSON.stringify(got)}`);
}

const cwd = join(import.meta.dirname, "..");
const dirs = [];
const children = [];
async function worker(port, mode) {
  const dir = mkdtempSync(join(tmpdir(), "uniview-turn-"));
  dirs.push(dir);
  const base = `http://127.0.0.1:${API}/${mode}`;
  const vars = { TURN_KEY_ID: "key", TURN_KEY_API_TOKEN: "t1", ACCOUNT_ID: "acc", ANALYTICS_TOKEN: "t2", CF_API: base, TURN_API: base };
  const args = Object.entries(mode ? vars : {}).flatMap(([k, v]) => ["--var", `${k}:${v}`]);
  const wrangler = join(cwd, "node_modules/wrangler/bin/wrangler.js");
  const all = [wrangler, "dev", "--port", port, "--inspector-port", port + 100, "--persist-to", dir, ...args].map(String);
  children.push(spawn(process.execPath, all, { cwd, stdio: "ignore" }));
  for (let i = 0; i < 120; i++) {
    const text = await fetch(`http://127.0.0.1:${port}`).then((r) => r.text(), () => null);
    if (text) return text;
    await sleep(250);
  }
  throw new Error(`wrangler did not start for ${mode}`);
}

try {
  const [ready, full, denied, off] = await Promise.all([worker(9711, "899"), worker(9712, "900"), worker(9713, "denied"), worker(9714, "")]);
  check("status: ready below the limit", ready.includes("relay: ready"), ready);
  check("status: limit reached", full.includes("limit reached"), full);
  check("status: cannot be measured", denied.includes("cannot be measured"), denied);
  check("status: not set up", off.includes("relay: off\n"), off);

  const usage = requests.find((r) => r.path.endsWith("graphql"));
  const days = (new Date(usage.body.variables.to) - new Date(usage.body.variables.from)) / 86400_000 + 1;
  check("31 days are measured with the right token", days === 31 && usage.auth === "Bearer t2" && usage.body.variables.account === "acc", usage);

  const a = await pair(9711, 1, 1);
  const servers = a.answer?.relay;
  check("both learn that there is relaying", a.v.registered.relay === true && a.h.registered.relay === true, a.v.registered);
  check("both get the same credentials", servers?.[0]?.credential && JSON.stringify(servers) === JSON.stringify(a.relay?.relay), [a.answer, a.relay]);
  const wanted = ["turn:turn.example.com:3478?transport=udp", "turn:turn.example.com:3478?transport=tcp", "turns:turn.example.com:5349?transport=tcp"];
  check("TURN over UDP, TCP and TLS, no STUN", servers?.length === 1 && servers[0].urls.join() === wanted.join(), servers);
  const asked = requests.find((r) => r.path.includes("credentials"));
  check("credentials are asked for correctly", asked?.path === "keys/key/credentials/generate-ice-servers" && asked.auth === "Bearer t1" && asked.body.ttl === 14400, asked);
  check("the secrets are not given away", !/"(t1|t2|acc)"/.test(JSON.stringify([a.answer, a.relay, a.v.registered])), a.answer);

  for (const [name, viewer, host] of [["old viewer", 0, 1], ["old host", 1, 0]]) {
    const o = await pair(9711, viewer, host);
    check(`${name}: connected without relaying`, o.answer?.ok === true && !o.answer.relay && !o.relay, [o.answer, o.relay]);
  }
  for (const [name, port] of [["limit reached", 9712], ["not measurable", 9713]]) {
    const o = await pair(port, 1, 1);
    check(`${name}: connected, told that there is none`, o.answer?.ok && o.answer.relay?.length === 0 && o.relay?.relay.length === 0, [o.answer, o.relay]);
  }
  const n = await pair(9714, 1, 1);
  check("not set up: nothing changes", n.answer?.ok && !n.answer.relay && !n.relay && !n.v.registered.relay, [n.answer, n.relay]);
  const issued = requests.filter((r) => r.path.includes("credentials"));
  check("no credentials without a pair or over the limit", issued.length === 1, issued);
  check("the traffic is not measured again and again", requests.filter((r) => r.mode === "899" && r.path.endsWith("graphql")).length === 1, requests.length);

  // Refusals do not reach the host: use one pair again and again, as when a session is resumed
  let got = 0;
  for (let i = 0; i < 18; i++) {
    a.v.send({ type: "connect", to: a.h.id, password: "pw", v: 1 });
    if (!(await a.h.next("connect-request", 1500))) break;
    a.h.send({ type: "connect-response", to: a.v.id, ok: true, v: 1 });
    if ((await a.v.next("connect-response"))?.relay?.length) got++;
  }
  check("resuming gets new credentials", got >= 10, got);
} catch (e) {
  failed++;
  console.log("FAIL ", e);
}
for (const c of children) {
  if (process.platform === "win32") execSync(`taskkill /pid ${c.pid} /t /f`, { stdio: "ignore" });
  else c.kill();
}
await sleep(1000);
for (const d of dirs) rmSync(d, { recursive: true, force: true, maxRetries: 5, retryDelay: 300 });
console.log(failed ? `${failed} failed` : "all passed");
process.exit(failed ? 1 : 0);
