# Uniview – free remote desktop

A free, open-source remote desktop app in the spirit of TeamViewer/AnyDesk, written in **Rust**, for **Windows, macOS and Linux**.

- Each computer gets a **9-digit ID** and a **random password**.
- A helper enters the ID and password to view the screen and, if the user allows it, control the mouse and keyboard.
- A banner with a **Disconnect** button is always shown on the controlled computer.
- Screen (H.264), input and clipboard travel **peer-to-peer** over WebRTC, encrypted with DTLS. The signaling server only pairs the two computers and never sees the screen.

## Download

From the [Releases](https://github.com/nghiand1010/uniview/releases/latest) page:

| OS | File |
|---|---|
| Windows 10/11 | `Uniview-windows-x64.exe` (portable, no installer) |
| macOS (Apple silicon) | `Uniview-macos-arm64.dmg` |
| macOS (Intel) | `Uniview-macos-x64.dmg` |
| Ubuntu 24.04+ | `uniview_<version>_amd64.deb` (`sudo apt install ./uniview_*.deb`) or `uniview-linux-x64` |

The app finds its server by reading [server.json](server.json) from GitHub; if that fails it falls back to
`wss://uniview.uniview-worker.workers.dev`.

The interface is available in English, Vietnamese, Chinese (Simplified), Japanese, Korean, Spanish, French, German, Portuguese (Brazil), Russian and Indonesian. It follows the OS language and can be changed from the language menu.

## Features

- ID + password, 1-minute lockout after 5 wrong passwords (per connecting computer)
- Screen viewing at ~25 fps (H.264 with SIMD), fit-to-window and full screen
- Mouse (left/right/middle, wheel) and keyboard control; view-only mode
- Two-way clipboard sync for text and images
- Typing through the OS input method (e.g. Vietnamese with ibus-unikey / Unikey)
- Automatic reconnect to the server, keeps the same ID between launches

## Project layout

```
Uniview/
├── native/            Desktop app (Rust)
│   └── src/
│       ├── main.rs      UI (egui)
│       ├── core.rs      Signaling client + WebRTC sessions
│       ├── video.rs     Screen capture (xcap) + H.264 encode/decode (openh264)
│       ├── inject.rs    Mouse/keyboard injection (enigo)
│       ├── clipboard.rs Clipboard sync (arboard)
│       ├── i18n.rs      UI translations (11 languages)
│       ├── proto.rs     Input protocol, frame chunking
│       └── config.rs    ID storage, server discovery
├── server-worker/     Main signaling server: Cloudflare Workers (free, fixed address)
├── server-rs/         Self-hosted signaling server in Rust (single binary, Dockerfile)
├── server.json        Current server address (read by the app)
└── start-server.ps1   Run the server on a Windows PC behind a Cloudflare Quick Tunnel (fallback)
```

## Building from source

Requires Rust (rustup) and **NASM** (lets the H.264 encoder use SIMD, about 4× faster).
Windows also needs Visual Studio Build Tools (C++ workload).

```powershell
cd native; cargo build --release     # -> target/release/uniview(.exe)
```

Linux also needs: `sudo apt install nasm clang libclang-dev pkg-config libxcb1-dev libxrandr-dev libxdo-dev libxtst-dev libxkbcommon-dev libwayland-dev libgl1-mesa-dev libegl1-mesa-dev libgbm-dev libdbus-1-dev libpipewire-0.3-dev libspa-0.2-dev`

GitHub Actions ([native.yml](.github/workflows/native.yml)) builds all three platforms; push a `v*` tag to publish a release.

Useful environment variables for testing:
- `UNIVIEW_SERVER=ws://localhost:8080` – use a different server
- `UNIVIEW_PASSWORD=...` – fixed password
- `RUST_LOG=info` – enable logging

## Signaling server

**Cloudflare Workers** (current):
```powershell
cd server-worker; npm install; npx wrangler login; npx wrangler deploy
```

**Self-hosted** (VPS, LAN):
```bash
uniview-server 8080                      # binary from the Releases page
docker build -t uniview-server ./server-rs && docker run -d --restart=always -p 8080:8080 -v uniview-data:/data uniview-server
```
Then point `server.json` at the new address (`wss://...`) and every app switches over automatically.

`uniview-server` keeps the owners of the IDs in `uniview-ids.json` in the working directory (`UNIVIEW_DATA` sets
another path). Keep this file: without it, IDs are no longer reserved for their machines. The server applies limits
per IP address and trusts `X-Forwarded-For` / `CF-Connecting-IP` only for connections from localhost, so a reverse
proxy or tunnel must run on the same machine (with Docker, use `--network host`); otherwise all users share one limit.

The protocol (WebSocket, JSON): `register {id, key}` → `registered {id}`; `connect {to, password}` → `connect-request`;
`connect-response {to, ok, code}` pairs the two peers if it answers a `connect` from the last 60 seconds; `signal {to, data}` is relayed only between paired peers; `bye`.
`key` is a random secret created by the app; the server stores only its SHA-256 and gives an owned ID only to the
holder of its key. Limits per IP and minute: 30 `register`, 20 `connect`, 5 wrong passwords.

`node server-worker/test/signaling.mjs ws://localhost:8080` checks a running server (about 70 seconds).

## Platform notes

- **macOS**: grant *Screen Recording* and *Accessibility* to Uniview in System Settings › Privacy & Security. The app is not notarized yet: open it the first time with right-click › Open.
- **Windows**: windows running as Administrator can't be controlled unless Uniview also runs as Administrator.
- **Linux**: to be controlled, log in with the **"Ubuntu on Xorg"** session (Wayland blocks input injection).

## Roadmap

- TURN server for restrictive networks (only STUN for now)
- "Allow / Deny" prompt when someone connects
- File transfer, chat, audio
- Multi-monitor selection
- Unattended access (fixed password, start on boot)

## License

[MIT](LICENSE).

## Code signing policy

Windows releases are signed. Free code signing provided by [SignPath.io](https://signpath.io), certificate by
[SignPath Foundation](https://signpath.org).

- Committers and reviewers: [repository members](https://github.com/nghiand1010/uniview/graphs/contributors)
- Approvers: [@nghiand1010](https://github.com/nghiand1010) (repository owner)
- Every release is built from this repository by GitHub Actions ([native.yml](.github/workflows/native.yml)) and each
  signing request is approved manually by an approver. Only binaries built from this project's own source code are signed.

## Privacy policy

Uniview does not collect telemetry and has no user accounts. It connects to other networked systems only as needed
to work:

- At startup it downloads [server.json](server.json) from GitHub to find the signaling server, then keeps a
  WebSocket connection to that server (currently Cloudflare Workers). The server sees the computer's ID, its IP
  address, and connection requests (including the password typed by the person connecting, which is forwarded to
  the target computer for checking). It stores, for each ID, a SHA-256 hash of the secret key that reserves the ID
  for its computer, and, for a short time, IP addresses for limiting the number of attempts.
- Screen images, keyboard/mouse input and clipboard contents are exchanged **only** during a session that the user
  accepted (by sharing their ID and password), directly between the two computers. Public STUN servers
  (stun.l.google.com) are used to discover network addresses for this connection.
