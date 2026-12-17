'use strict';
// Uniview renderer: kết nối signaling server, chia sẻ màn hình (host) hoặc xem + điều khiển (viewer) qua WebRTC.

const $ = (id) => document.getElementById(id);
const LS = window.localStorage;

const state = {
  ws: null,
  wsRetry: 0,
  myId: LS.getItem('uniview.id') || null,
  password: '',
  role: null,          // null | 'host' | 'viewer'
  peerId: null,
  pc: null,
  dc: null,
  stream: null,
  pendingIce: [],
  failedAttempts: 0,
  lockedUntil: 0,
};

// ---------- Tiện ích ----------
function formatId(id) { return id ? id.replace(/(\d{3})(\d{3})(\d{3})/, '$1 $2 $3') : '— — —'; }

function newPassword() {
  const chars = 'abcdefghjkmnpqrstuvwxyz23456789';
  const buf = new Uint32Array(6);
  crypto.getRandomValues(buf);
  state.password = Array.from(buf, (n) => chars[n % chars.length]).join('');
  $('my-pass').textContent = state.password;
}

// Mặc định lấy từ app/config.json; người dùng có thể ghi đè trong "Cài đặt máy chủ"
const defaults = { server: 'ws://localhost:8080', turnUrl: '', turnUser: '', turnPass: '' };
const SETTING_KEYS = ['server', 'turnUrl', 'turnUser', 'turnPass'];

function settings() {
  const s = {};
  for (const k of SETTING_KEYS) s[k] = LS.getItem('uniview.' + k) || defaults[k] || '';
  return s;
}

async function refreshConfig() {
  try {
    const cfg = await window.uniview.getConfig();
    for (const k of SETTING_KEYS) if (typeof cfg[k] === 'string' && cfg[k]) defaults[k] = cfg[k];
  } catch {}
  if (!LS.getItem('uniview.server')) $('server-url').value = defaults.server;
}

function saveSetting(key, value) {
  if (!value || value === defaults[key]) LS.removeItem('uniview.' + key);
  else LS.setItem('uniview.' + key, value);
}

function rtcConfig() {
  const s = settings();
  const iceServers = [{ urls: ['stun:stun.l.google.com:19302', 'stun:stun1.l.google.com:19302'] }];
  if (s.turnUrl) iceServers.push({ urls: s.turnUrl, username: s.turnUser, credential: s.turnPass });
  return { iceServers };
}

function setServerStatus(text, cls) {
  $('server-status').textContent = text;
  $('server-dot').className = 'dot ' + (cls || '');
}

function send(msg) {
  if (state.ws && state.ws.readyState === WebSocket.OPEN) state.ws.send(JSON.stringify(msg));
}

// ---------- Signaling ----------
function connectServer() {
  const url = settings().server;
  if (state.ws) { state.ws.onclose = null; state.ws.close(); }
  setServerStatus(`Đang kết nối ${url}…`);
  let ws;
  try { ws = new WebSocket(url); } catch (e) { setServerStatus('URL máy chủ không hợp lệ', 'bad'); return; }
  state.ws = ws;

  ws.onopen = () => {
    state.wsRetry = 0;
    send({ type: 'register', id: state.myId || undefined });
  };
  ws.onmessage = (ev) => {
    let msg;
    try { msg = JSON.parse(ev.data); } catch { return; }
    onServerMessage(msg);
  };
  ws.onclose = () => {
    setServerStatus('Mất kết nối máy chủ, đang thử lại…', 'bad');
    const delay = Math.min(30000, 1000 * 2 ** state.wsRetry++);
    setTimeout(async () => { await refreshConfig(); connectServer(); }, delay);
  };
}

function onServerMessage(msg) {
  switch (msg.type) {
    case 'registered':
      state.myId = msg.id;
      LS.setItem('uniview.id', msg.id);
      $('my-id').textContent = formatId(msg.id);
      setServerStatus('Sẵn sàng kết nối (đã kết nối máy chủ)', 'ok');
      break;
    case 'connect-request': onConnectRequest(msg); break;
    case 'connect-response': onConnectResponse(msg); break;
    case 'signal': onSignal(msg); break;
    case 'bye':
      if (msg.from === state.peerId) endSession('Đối tác đã ngắt kết nối', false);
      break;
  }
}

// ---------- Phía được điều khiển (host) ----------
function onConnectRequest(msg) {
  const reject = (reason) => send({ type: 'connect-response', to: msg.from, ok: false, reason });
  if (state.role) return reject('Máy đối tác đang trong một phiên khác');
  if (Date.now() < state.lockedUntil) return reject('Sai mật khẩu quá nhiều lần, thử lại sau 1 phút');
  if (msg.password !== state.password) {
    if (++state.failedAttempts >= 5) { state.lockedUntil = Date.now() + 60000; state.failedAttempts = 0; }
    return reject('Sai mật khẩu');
  }
  state.failedAttempts = 0;
  send({ type: 'connect-response', to: msg.from, ok: true });
  startHost(msg.from).catch((err) => {
    console.error(err);
    endSession('Không chia sẻ được màn hình: ' + err.message);
  });
}

async function startHost(peerId) {
  state.role = 'host';
  state.peerId = peerId;
  $('connect-error').textContent = '';
  $('host-peer').textContent = formatId(peerId);
  $('host-banner').classList.remove('hidden');

  const stream = await navigator.mediaDevices.getDisplayMedia({
    video: { frameRate: { ideal: 30, max: 30 } },
    audio: false,
  });
  if (state.peerId !== peerId) { stream.getTracks().forEach((t) => t.stop()); return; }
  state.stream = stream;
  const track = stream.getVideoTracks()[0];
  track.contentHint = 'detail'; // ưu tiên chữ rõ nét

  const pc = createPeer();
  const sender = pc.addTrack(track, stream);

  const dc = pc.createDataChannel('input', { ordered: true });
  setupDataChannel(dc);

  const offer = await pc.createOffer();
  await pc.setLocalDescription(offer);
  send({ type: 'signal', to: peerId, data: { sdp: pc.localDescription } });

  try {
    const params = sender.getParameters();
    params.encodings = params.encodings && params.encodings.length ? params.encodings : [{}];
    params.encodings[0].maxBitrate = 6_000_000;
    params.degradationPreference = 'maintain-resolution';
    await sender.setParameters(params);
  } catch { /* không hỗ trợ thì bỏ qua */ }
}

function handleRemoteInput(ev) {
  if (state.role !== 'host' || !$('allow-control').checked) return;
  window.uniview.sendInput(ev);
}

// ---------- Phía điều khiển (viewer) ----------
function onConnectResponse(msg) {
  $('btn-connect').disabled = false;
  if (msg.from !== state.peerId || state.role) return;
  if (!msg.ok) {
    $('connect-error').textContent = msg.reason || 'Bị từ chối';
    state.peerId = null;
    return;
  }
  state.role = 'viewer';
  $('connect-error').textContent = '';
  $('viewer-peer').textContent = formatId(msg.from);
  $('viewer-status').textContent = 'Đang thiết lập kết nối…';
  $('viewer').classList.remove('hidden');
  $('remote-video').focus();
}

$('connect-form').addEventListener('submit', (e) => {
  e.preventDefault();
  const id = $('partner-id').value.replace(/\D/g, '');
  const password = $('partner-pass').value.trim();
  $('connect-error').textContent = '';
  if (id.length !== 9) { $('connect-error').textContent = 'ID phải gồm 9 chữ số'; return; }
  if (id === state.myId) { $('connect-error').textContent = 'Không thể tự kết nối vào chính mình'; return; }
  if (!state.ws || state.ws.readyState !== WebSocket.OPEN) { $('connect-error').textContent = 'Chưa kết nối được máy chủ'; return; }
  if (state.role) { $('connect-error').textContent = 'Đang trong một phiên khác'; return; }
  state.peerId = id;
  $('btn-connect').disabled = true;
  send({ type: 'connect', to: id, password });
  setTimeout(() => {
    if (!state.role && state.peerId === id) {
      $('btn-connect').disabled = false;
      $('connect-error').textContent = 'Hết thời gian chờ phản hồi';
      state.peerId = null;
    }
  }, 15000);
});

// ---------- WebRTC chung ----------
function createPeer() {
  const pc = new RTCPeerConnection(rtcConfig());
  state.pc = pc;
  state.pendingIce = [];

  pc.onicecandidate = (e) => {
    if (e.candidate) send({ type: 'signal', to: state.peerId, data: { candidate: e.candidate } });
  };
  pc.onconnectionstatechange = () => {
    const s = pc.connectionState;
    if (state.role === 'viewer') {
      $('viewer-status').textContent = {
        connecting: 'Đang thiết lập kết nối…', connected: 'Đã kết nối',
        disconnected: 'Kết nối chập chờn…', failed: 'Kết nối thất bại',
      }[s] || s;
    }
    if (s === 'failed') endSession('Không thể kết nối trực tiếp tới đối tác (có thể cần TURN server)');
  };
  pc.ontrack = (e) => {
    $('remote-video').srcObject = e.streams[0] || new MediaStream([e.track]);
  };
  pc.ondatachannel = (e) => setupDataChannel(e.channel);
  return pc;
}

function setupDataChannel(dc) {
  state.dc = dc;
  dc.onmessage = (e) => {
    let ev;
    try { ev = JSON.parse(e.data); } catch { return; }
    handleRemoteInput(ev);
  };
  dc.onclose = () => { if (state.dc === dc) state.dc = null; };
}

async function onSignal(msg) {
  if (!state.role || msg.from !== state.peerId) return;
  const data = msg.data || {};
  try {
    if (data.sdp) {
      if (data.sdp.type === 'offer') {
        if (state.role !== 'viewer') return;
        const pc = state.pc || createPeer();
        await pc.setRemoteDescription(data.sdp);
        const answer = await pc.createAnswer();
        await pc.setLocalDescription(answer);
        send({ type: 'signal', to: state.peerId, data: { sdp: pc.localDescription } });
      } else if (data.sdp.type === 'answer' && state.pc) {
        await state.pc.setRemoteDescription(data.sdp);
      }
      for (const c of state.pendingIce.splice(0)) await state.pc.addIceCandidate(c);
    } else if (data.candidate) {
      if (state.pc && state.pc.remoteDescription) await state.pc.addIceCandidate(data.candidate);
      else state.pendingIce.push(data.candidate);
    }
  } catch (err) {
    console.error('signal error', err);
  }
}

function endSession(reason, notifyPeer = true) {
  if (!state.role && !state.peerId) return;
  const wasHost = state.role === 'host';
  if (notifyPeer && state.peerId) send({ type: 'bye', to: state.peerId });
  if (state.dc) { try { state.dc.close(); } catch {} }
  if (state.pc) { try { state.pc.close(); } catch {} }
  if (state.stream) state.stream.getTracks().forEach((t) => t.stop());
  if (wasHost) window.uniview.releaseAll();
  releaseViewerKeys();
  Object.assign(state, { role: null, peerId: null, pc: null, dc: null, stream: null, pendingIce: [] });

  $('remote-video').srcObject = null;
  $('viewer').classList.add('hidden');
  $('host-banner').classList.add('hidden');
  $('btn-connect').disabled = false;
  if (document.fullscreenElement) document.exitFullscreen().catch(() => {});
  if (reason) $('connect-error').textContent = reason;
}

$('btn-host-stop').onclick = () => endSession('');
$('btn-viewer-stop').onclick = () => endSession('');
$('btn-fullscreen').onclick = () => {
  if (document.fullscreenElement) document.exitFullscreen();
  else $('viewer').requestFullscreen();
};

// ---------- Bắt chuột / bàn phím ở phía viewer ----------
const video = $('remote-video');
const pressedCodes = new Set();
let pendingMove = null;

function sendInput(ev) {
  if (state.role === 'viewer' && state.dc && state.dc.readyState === 'open') state.dc.send(JSON.stringify(ev));
}

// Toạ độ chuột trên video (đã trừ viền đen do object-fit: contain) -> 0..1
function normPoint(e) {
  const r = video.getBoundingClientRect();
  const vw = video.videoWidth, vh = video.videoHeight;
  if (!vw || !vh) return null;
  const scale = Math.min(r.width / vw, r.height / vh);
  const w = vw * scale, h = vh * scale;
  const x = (e.clientX - r.left - (r.width - w) / 2) / w;
  const y = (e.clientY - r.top - (r.height - h) / 2) / h;
  if (x < 0 || y < 0 || x > 1 || y > 1) return null;
  return { x, y };
}

video.addEventListener('mousemove', (e) => {
  const p = normPoint(e);
  if (!p) return;
  if (!pendingMove) requestAnimationFrame(() => { sendInput({ t: 'move', ...pendingMove }); pendingMove = null; });
  pendingMove = p;
});
video.addEventListener('mousedown', (e) => {
  video.focus();
  const p = normPoint(e);
  if (p) sendInput({ t: 'down', b: e.button, ...p });
  e.preventDefault();
});
video.addEventListener('mouseup', (e) => {
  const p = normPoint(e) || {};
  sendInput({ t: 'up', b: e.button, ...p });
  e.preventDefault();
});
video.addEventListener('contextmenu', (e) => e.preventDefault());
video.addEventListener('wheel', (e) => {
  e.preventDefault();
  const k = e.deltaMode === 1 ? 33 : e.deltaMode === 2 ? 400 : 1;
  sendInput({ t: 'wheel', dx: e.deltaX * k, dy: e.deltaY * k });
}, { passive: false });

window.addEventListener('keydown', (e) => {
  if (state.role !== 'viewer') return;
  e.preventDefault();
  if (e.repeat && pressedCodes.has(e.code)) { sendInput({ t: 'kd', code: e.code }); return; }
  pressedCodes.add(e.code);
  sendInput({ t: 'kd', code: e.code });
}, true);
window.addEventListener('keyup', (e) => {
  if (state.role !== 'viewer') return;
  e.preventDefault();
  pressedCodes.delete(e.code);
  sendInput({ t: 'ku', code: e.code });
}, true);

function releaseViewerKeys() {
  for (const code of pressedCodes) sendInput({ t: 'ku', code });
  pressedCodes.clear();
}
window.addEventListener('blur', releaseViewerKeys);

// ---------- Cài đặt ----------
function loadSettingsForm() {
  const s = settings();
  $('server-url').value = s.server;
  $('turn-url').value = s.turnUrl;
  $('turn-user').value = s.turnUser;
  $('turn-pass').value = s.turnPass;
}
$('btn-save-settings').onclick = () => {
  saveSetting('server', $('server-url').value.trim());
  saveSetting('turnUrl', $('turn-url').value.trim());
  saveSetting('turnUser', $('turn-user').value.trim());
  saveSetting('turnPass', $('turn-pass').value);
  loadSettingsForm();
  state.wsRetry = 0;
  connectServer();
};

$('btn-new-pass').onclick = newPassword;
$('partner-id').addEventListener('input', (e) => {
  const digits = e.target.value.replace(/\D/g, '').slice(0, 9);
  e.target.value = digits.replace(/(\d{3})(?=\d)/g, '$1 ');
});

// ---------- Khởi động ----------
(async function init() {
  newPassword();
  await refreshConfig();
  loadSettingsForm();
  try {
    const info = await window.uniview.inputAvailable();
    if (!info.ok) {
      $('input-warn').textContent = 'Không tải được module điều khiển chuột/phím, máy này chỉ cho xem màn hình.';
      $('input-warn').classList.remove('hidden');
    } else if (window.uniview.platform === 'darwin') {
      $('input-warn').textContent = 'macOS: cần cấp quyền Screen Recording và Accessibility cho Uniview trong System Settings › Privacy & Security.';
      $('input-warn').classList.remove('hidden');
    }
  } catch {}
  connectServer();
})();
