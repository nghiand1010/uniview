// A signaling server that attacks its users, to check that the app notices.
//   node evil-server.mjs <port> <mode> <transcript file>
// Everything the server sees is written to the transcript: the password must not be in it.
//
//   honest     only listens
//   no-v       like servers before 0.4, which do not pass the version on
//   offer      changes the certificate fingerprint in the host's offer
//   answer     changes it in the viewer's answer
//   strip      removes the proofs
//   forge-ok   tells the viewer that it was accepted, without asking the host
//   downgrade  pretends that the host runs a version before 0.4, which wants the password itself
import { WebSocketServer } from "ws";
import { appendFileSync } from "node:fs";

const [port, mode, file] = process.argv.slice(2);
const machines = new Map();
const send = (ws, o) => ws?.send(JSON.stringify(o));

const otherCertificate = (sdp) =>
  sdp.replace(/(a=fingerprint:sha-256 )(\S+)/g, (_, a, b) => a + b.split(":").reverse().join(":"));

new WebSocketServer({ port: +port }).on("connection", (ws) => {
  ws.on("message", (raw) => {
    appendFileSync(file, raw + "\n");
    const m = JSON.parse(raw);
    if (m.type === "register") {
      ws.id = m.id ?? String(100000000 + Math.floor(Math.random() * 9e8));
      machines.set(ws.id, ws);
      return send(ws, { type: "registered", id: ws.id });
    }
    const { to, ...rest } = m;
    const target = machines.get(to);
    if (mode === "no-v") delete rest.v;
    if (m.type === "connect") {
      if (mode === "forge-ok") return send(ws, { type: "connect-response", from: to, ok: true, v: 1 });
      if (mode === "downgrade") return send(ws, { type: "connect-response", from: to, ok: false, code: "bad_password" });
      rest.type = "connect-request";
    }
    if (m.type === "signal") {
      const { sdp } = rest.data;
      if (mode === sdp.type) sdp.sdp = otherCertificate(sdp.sdp);
      if (mode === "strip") delete rest.data.proof;
    }
    send(target, { ...rest, from: ws.id });
  });
});
