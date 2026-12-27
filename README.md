# Uniview – free remote desktop

A free, open-source remote desktop app in the spirit of TeamViewer/AnyDesk, written in **Rust**, for **Windows, macOS and Linux**.

- Each computer gets a **9-digit ID** and a **random password**.
- A helper enters the ID and password to view the screen and, if the user allows it, control the mouse and keyboard.
- The person at the computer is asked first: **Allow control**, **View only** or **Deny** (can be turned off).
- A banner with a **Disconnect** button is always shown on the controlled computer.
- Screen (H.264), input and clipboard travel **peer-to-peer** over WebRTC, encrypted with DTLS. The signaling server only pairs the two computers. It never sees the screen, and since 0.4 not the password either. Computers that cannot reach each other directly can use a relay (TURN) server, which only sees encrypted data.

## Download

From the [Releases](https://github.com/nghiand1010/uniview/releases/latest) page:

| OS | File |
|---|---|
| Windows 10/11 | `Uniview-windows-x64.exe` (portable, no installer) |
| macOS (Apple silicon) | `Uniview-macos-arm64.dmg` |
| macOS (Intel) | `Uniview-macos-x64.dmg` |
| Ubuntu 24.04+ | `uniview_<version>_amd64.deb` (`sudo apt install ./uniview_*.deb`) or `uniview-linux-x64` |

### Windows: "Windows protected your PC"

Windows releases are not signed yet (see [Code signing policy](#code-signing-policy)), so the first time you open
`Uniview-windows-x64.exe` Windows SmartScreen may show *Windows protected your PC* with *Unknown publisher*. This is
because the file has no signature and few people have downloaded it yet, not because something was found in it.

To open it anyway: click **More info**, check that the file name is `Uniview-windows-x64.exe`, then click **Run anyway**.
Do this only for a file you downloaded yourself from the [Releases](https://github.com/nghiand1010/uniview/releases/latest)
page, and check it first as below. Never run a copy that someone sent you to "fix" your computer.

### Check the download

Each release since 0.4.2 has a `SHA256SUMS` file with the SHA-256 hash of every file in it. Compare the hash of your
file with the line for it:

- Windows (PowerShell): `(Get-FileHash .\Uniview-windows-x64.exe).Hash`
- macOS: `shasum -a 256 Uniview-macos-arm64.dmg`
- Linux: `sha256sum -c SHA256SUMS --ignore-missing` (in the folder with the downloaded files)

If the hashes differ, do not open the file. Hashes are compared without regard to letter case.

The app finds its server by reading [server.json](server.json) from GitHub; if that fails it falls back to
`wss://uniview.uniview-worker.workers.dev`.

The interface is available in English, Vietnamese, Chinese (Simplified), Japanese, Korean, Spanish, French, German, Portuguese (Brazil), Russian and Indonesian. It follows the OS language and can be changed from the language menu.

## Features

- ID + password, 1-minute lockout after 5 wrong passwords (per connecting computer)
- The two computers prove to each other that they know the password (SPAKE2) without showing it to the server, and notice if the server interferes with the connection (both need 0.4 or later; there is a warning before connecting to an older version)
- Screen viewing at up to 60 fps in the native resolution: text stays sharp even while scrolling, because still areas, typing and scrolling are sent as exact pixels and only large motion as video
- Adapts to the speed of the network and of both computers; choose between *Smooth* and *Sharp* video, and click the fps display for latency, bandwidth and packet loss
- H.264 encoding on the GPU on Windows, on the CPU elsewhere
- Shows the shape and position of the remote mouse pointer (Windows hosts)
- Fit-to-window and full screen
- Mouse (left/right/middle, wheel) and keyboard control; view-only mode
- File transfer in both directions by drag and drop or the *Send file* button: continues after an interruption, checked with SHA-256, never overwrites or opens anything
- Two-pane file browser for getting files from the controlled computer and putting them into any folder there. Off until its user allows it; never overwrites, deletes or opens anything (both need 0.5 or later)
- Chat beside the session (Ctrl+Alt+Shift+M): messages written while the connection is interrupted arrive once it is back, and the conversation is deleted when the session ends (both need 0.5 or later)
- Choose which monitor to view
- System keys such as the Windows key, Alt+Tab and Alt+F4 go to the remote computer (Windows viewers; Ctrl+Alt+Shift+X turns this off and on), plus a *Keys* menu
- Two-way clipboard sync for text and images
- Typing through the OS input method (e.g. Vietnamese with ibus-unikey / Unikey)
- A session keeps running when the signaling server is unreachable, and resumes by itself for up to 60 seconds when the connection between the computers breaks (both need 0.4 or later)
- Goes through a relay server when there is no direct way, also on networks that block UDP (0.5 or later), and says so; uses at most about 8 Mbps then (both need 0.4 or later, and a signaling server with a relay)
- New password after each session (can be turned off)
- Tells you when a new version is out, with a link to the download page; it installs nothing by itself
- Automatic reconnect to the server, keeps the same ID between launches

## Project layout

```
Uniview/
├── native/            Desktop app (Rust)
│   └── src/
│       ├── main.rs      UI (egui)
│       ├── core.rs      Signaling client + WebRTC sessions
│       ├── auth.rs      Proves that both sides know the password, without showing it to the server
│       ├── stream.rs    Screen pipeline: capture, encode, send / receive, decode, draw
│       ├── screen.rs    Splits the screen into tiles: exact, copied (scrolling) or video
│       ├── transport.rs Packets, retransmission, parity and bandwidth estimate
│       ├── codec.rs     H.264 encoders: openh264 (CPU); codec_win.rs: Media Foundation (GPU)
│       ├── convert.rs   Color conversion and scaling
│       ├── video.rs     Screen capture (xcap), and the video stream for versions before 0.4
│       ├── tunnel.rs    TURN over TCP and TLS, where UDP is blocked
│       ├── files.rs     File transfer
│       ├── browse.rs    Folders for the two-pane file browser
│       ├── chat.rs      Chat during a session
│       ├── keys.rs      Keys sent to the other computer, including system keys
│       ├── inject.rs    Mouse/keyboard injection (enigo)
│       ├── clipboard.rs Clipboard sync (arboard)
│       ├── i18n.rs      UI translations (11 languages)
│       ├── update.rs    Looks for a newer release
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
The tag must match the version in `native/Cargo.toml` and `native/packaging/Info.plist`, and nothing is published unless all tests pass.

Useful environment variables for testing:
- `UNIVIEW_SERVER=ws://localhost:8080` – use a different server
- `UNIVIEW_PASSWORD=...` – fixed password
- `UNIVIEW_ANSWER=control|view|deny` – answer connection requests automatically (debug builds only)
- `UNIVIEW_RELAY_ONLY=1` – connect only through a relay (debug builds only)
- `UNIVIEW_NO_UDP=1` – as if the network blocked UDP: only a relay over TCP or TLS works (debug builds only)
- `UNIVIEW_BROWSE=here|there` – open the file browser with these folders; `UNIVIEW_BROWSE_ALL=1` also transfers all files in them (debug builds only)
- `UNIVIEW_FAKE_SCREEN=1` – pretend to have twice as many monitors; `UNIVIEW_NO_INJECT=1` – log input instead of performing it (debug builds only)
- `UNIVIEW_TEST_VERSION=0.1.0` – pretend to be an old version, to see the update notice (debug builds only)
- `UNIVIEW_CHAT=text` – send this chat message as soon as a session starts (debug builds only)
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

### Relay (TURN)

Some networks do not let two computers connect directly. For these, the signaling server can hand out access to a TURN
server, for 4 hours at a time and only to two computers that have just accepted each other. Without this setup everything
else works as before. Where a network blocks UDP, the app (0.5 or later) reaches
the TURN server over TLS or TCP instead, on ports such as 443. It does not use HTTP proxies.

**Cloudflare** (with `server-worker`): 1,000 GB a month are free, then $0.05 per GB. Cloudflare has no spending limit for
TURN, so the Worker measures the traffic and stops handing out access at 900 GB in 31 days (`TURN_LIMIT_GB` in
`wrangler.toml`). Sessions already running go on for up to 4 hours, so the traffic can end up somewhat higher.

1. In the Cloudflare dashboard, create a TURN key under *Realtime*. This gives a key ID and a secret.
2. Create an API token with only the permission *Account Analytics: Read*, for measuring the traffic.
3. Store them, and the account ID, as secrets of the Worker (each command asks for the value), then deploy:

```powershell
cd server-worker
npx wrangler secret put TURN_KEY_ID
npx wrangler secret put TURN_KEY_API_TOKEN
npx wrangler secret put ACCOUNT_ID
npx wrangler secret put ANALYTICS_TOKEN
npx wrangler deploy
```

Opening the server's address in a browser then shows `relay: ready`. If it says that the traffic cannot be measured,
check the account ID and the API token; nothing is relayed until that works.

**coturn** (with `uniview-server`): use these settings in `turnserver.conf`, and limit its bandwidth there too.

```
use-auth-secret
static-auth-secret=<a long random text>
realm=turn.example.com
no-multicast-peers
denied-peer-ip=10.0.0.0-10.255.255.255
denied-peer-ip=172.16.0.0-172.31.255.255
denied-peer-ip=192.168.0.0-192.168.255.255
```

Then start the signaling server with `UNIVIEW_TURN=turn:turn.example.com:3478` and `UNIVIEW_TURN_SECRET=<the same text>`.

For networks that block UDP, let coturn also listen with TLS, best on port 443, with a certificate from a public authority
such as Let's Encrypt (`tls-listening-port=443`, `cert=...`, `pkey=...`), and name all addresses, separated by commas:
`UNIVIEW_TURN=turn:turn.example.com:3478,turns:turn.example.com:443?transport=tcp,turn:turn.example.com:3478?transport=tcp`.

### Protocol

WebSocket, JSON: `register {id, key}` → `registered {id}`; `connect {to, password}` → `connect-request`;
`connect-response {to, ok, code}` pairs the two peers if it answers a `connect` from the last 60 seconds; `signal {to, data}` is relayed only between paired peers; `bye`.
`bye {lost: true}` means that the peer only lost its connection to the server. `v` in `connect` and `connect-response` is
the version of the app's protocol (1 since 0.4, absent before); the server just relays it.
`key` is a random secret created by the app; the server stores only its SHA-256 and gives an owned ID only to the
holder of its key. Limits per IP and minute: 30 `register`, 20 `connect`, 5 wrong passwords.

With a relay, `registered` has `relay: true`. After a successful `connect-response` between two apps with `v` 1 or higher,
the caller finds the TURN servers in its `relay` field and the controlled computer gets them as `relay {to, relay}`, for
which it waits before sending its offer. The list is empty when nothing may be relayed right now.

The `password` and `code` fields carry the SPAKE2 exchange described in [auth.rs](native/src/auth.rs), so a server must
relay at least 64 characters of both. `server-worker/test/evil-server.mjs` is a server that attacks its users, for testing.

`node server-worker/test/signaling.mjs ws://localhost:8080` checks a running server (about 70 seconds).
`node server-worker/test/turn.mjs` checks the Worker's relay rules against a made-up Cloudflare API, and
`cargo run --example turn` in `native` is a small TURN server for trying out the app.

## Platform notes

- **macOS**: grant *Screen Recording* and *Accessibility* to Uniview in System Settings › Privacy & Security. The app is not notarized yet: open it the first time with right-click › Open.
- **Windows**: windows running as Administrator can't be controlled unless Uniview also runs as Administrator.
- **Linux**: to be controlled, log in with the **"Ubuntu on Xorg"** session (Wayland blocks input injection).
- If Uniview has to stop, it says why. Its log is `uniview.log` in the settings folder: `%APPDATA%\Uniview` on Windows,
  `~/Library/Application Support/Uniview` on macOS, `~/.config/Uniview` on Linux.

## Roadmap

- Audio
- Sending whole folders
- All monitors at once
- Unattended access (fixed password, start on boot)

## License

[MIT](LICENSE).

## Code signing policy

Windows releases are **not signed yet**, so Windows SmartScreen may warn when you open the app for the first time. The plan
is to use the free code signing of [SignPath.io](https://signpath.io), with a certificate by
[SignPath Foundation](https://signpath.org), under these rules:

- Committers and reviewers: [repository members](https://github.com/nghiand1010/uniview/graphs/contributors)
- Approvers: [@nghiand1010](https://github.com/nghiand1010) (repository owner)
- Every release is built from this repository by GitHub Actions ([native.yml](.github/workflows/native.yml)) and each
  signing request will be approved manually by an approver. Only binaries built from this project's own source code will be
  signed.

## Privacy policy

Uniview does not collect telemetry and has no user accounts. It connects to other networked systems only as needed
to work:

- At startup it downloads [server.json](server.json) from GitHub to find the signaling server, then keeps a
  WebSocket connection to that server (currently Cloudflare Workers). The server sees the computer's ID, its IP
  address, and connection requests (including the password typed by the person connecting if one of the two computers
  runs a version before 0.4). It stores, for each ID, a SHA-256 hash of the secret key that reserves the ID
  for its computer, and, for a short time, IP addresses for limiting the number of attempts.
- At startup and once a day it asks GitHub for the number of the newest release. GitHub sees the IP address, as with any
  download, but not the ID or the installed version.
- Screen images, keyboard/mouse input, clipboard contents, chat messages and files are exchanged **only** during a session that the user
  accepted (by sharing their ID and password and, unless they turned the question off, allowing the connection), directly between the two computers. Public STUN servers
  (stun.l.google.com) are used to discover network addresses for this connection.
- If the signaling server offers a relay (Cloudflare TURN for the server above), both computers contact it when a session
  starts. If they cannot reach each other directly, the session's data passes through it, still encrypted between the two
  computers. The relay sees their IP addresses and the amount of data, not the contents.
