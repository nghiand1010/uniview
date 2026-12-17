# Uniview – điều khiển máy tính từ xa miễn phí

Ứng dụng kiểu TeamViewer/AnyDesk, mã nguồn mở, viết bằng **Rust**, chạy trên **Windows, macOS, Linux**.

- Mỗi máy có **ID 9 số** và **mật khẩu ngẫu nhiên**.
- Người hỗ trợ nhập ID + mật khẩu → xem màn hình và điều khiển chuột/bàn phím.
- Hình ảnh (H.264) và thao tác đi **trực tiếp giữa 2 máy (P2P)** qua WebRTC, được mã hoá (DTLS). Máy chủ chỉ làm "tổng đài" ghép nối, không nhìn thấy màn hình.

## Tải về

Trang [Releases](https://github.com/nghiand1010/uniview/releases/latest):

| Hệ điều hành | File |
|---|---|
| Windows 10/11 | `Uniview-windows-x64.exe` (chạy luôn, không cần cài) |
| macOS chip M | `Uniview-macos-arm64.dmg` |
| macOS Intel | `Uniview-macos-x64.dmg` |
| Ubuntu 24.04+ | `uniview_<phiên bản>_amd64.deb` (`sudo apt install ./uniview_*.deb`) hoặc `uniview-linux-x64` |

App tự tìm máy chủ: đọc [server.json](server.json) trên GitHub; nếu không đọc được thì dùng
`wss://uniview.uniview-worker.workers.dev`.

## Cấu trúc

```
Uniview/
├── native/          Ứng dụng desktop (Rust)
│   └── src/
│       ├── main.rs    Giao diện (egui)
│       ├── core.rs    Kết nối máy chủ + WebRTC
│       ├── video.rs   Chụp màn hình (xcap) + nén/giải nén H.264 (openh264)
│       ├── inject.rs  Giả lập chuột/bàn phím (enigo)
│       ├── proto.rs   Giao thức điều khiển, chia gói hình
│       └── config.rs  ID, địa chỉ máy chủ
├── server-worker/   Máy chủ chính: Cloudflare Workers (miễn phí, địa chỉ cố định)
├── server-rs/       Máy chủ Rust để tự host (1 file chạy, có Dockerfile)
├── server.json      Địa chỉ máy chủ hiện tại (app đọc file này)
└── start-server.ps1 Chạy máy chủ trên máy Windows + Cloudflare Quick Tunnel (dự phòng)
```

## Build từ mã nguồn

Cần Rust (rustup) và **NASM** (để bộ nén H.264 dùng SIMD, nhanh hơn ~4 lần).
Windows cần thêm Visual Studio Build Tools (C++).

```powershell
cd native; cargo build --release     # -> target/release/uniview(.exe)
```

Linux cần thêm: `sudo apt install nasm clang libclang-dev pkg-config libxcb1-dev libxrandr-dev libxdo-dev libxtst-dev libxkbcommon-dev libwayland-dev libgl1-mesa-dev libegl1-mesa-dev libgbm-dev libdbus-1-dev libpipewire-0.3-dev libspa-0.2-dev`

GitHub Actions ([native.yml](.github/workflows/native.yml)) build cả 3 hệ điều hành; đẩy tag `v*` để phát hành.

Biến môi trường hữu ích khi thử:
- `UNIVIEW_SERVER=ws://localhost:8080` – dùng máy chủ khác
- `UNIVIEW_PASSWORD=...` – mật khẩu cố định
- `RUST_LOG=info` – in log

## Máy chủ

**Cloudflare Workers** (đang dùng):
```powershell
cd server-worker; npm install; npx wrangler login; npx wrangler deploy
```

**Tự host** (VPS, máy trong LAN):
```bash
uniview-server 8080                      # file tải ở trang Releases
docker build -t uniview-server ./server-rs && docker run -d --restart=always -p 8080:8080 uniview-server
```
Rồi sửa `server.json` thành địa chỉ máy chủ mới (`wss://...`) để mọi app tự chuyển sang.

## Lưu ý theo hệ điều hành

- **macOS**: cấp quyền *Screen Recording* và *Accessibility* cho Uniview trong System Settings › Privacy & Security. App chưa ký số: lần đầu mở bằng chuột phải › Open.
- **Windows**: không điều khiển được cửa sổ chạy quyền Admin nếu Uniview không chạy bằng quyền Admin. SmartScreen có thể cảnh báo vì file chưa ký số.
- **Linux**: để bị điều khiển, dùng phiên **"Ubuntu on Xorg"** (Wayland chặn giả lập chuột/phím).

## Nên làm tiếp

- TURN server cho mạng chặn chặt (hiện chỉ dùng STUN)
- Hộp thoại "Cho phép / Từ chối" khi có người kết nối
- Truyền file, chat, âm thanh
- Chọn màn hình khi có nhiều màn hình
- Truy cập không cần người ngồi máy (mật khẩu cố định, chạy nền khi khởi động)

## Giấy phép

[MIT](LICENSE).

---

## English summary

Uniview is a free, open-source (MIT) remote desktop application for Windows, macOS and Linux, written in Rust.
Each computer gets a 9-digit ID and a random password; a helper who knows both can view the screen and, if the
user allows it, control the mouse and keyboard. A banner with a **Disconnect** button is always shown on the
controlled computer. Screen and input travel peer-to-peer over WebRTC (DTLS-encrypted); the signaling server only
pairs the two computers.

### Code signing policy

Windows releases are signed. Free code signing provided by [SignPath.io](https://signpath.io), certificate by
[SignPath Foundation](https://signpath.org).

- Committers and reviewers: [repository members](https://github.com/nghiand1010/uniview/graphs/contributors)
- Approvers: [@nghiand1010](https://github.com/nghiand1010) (repository owner)
- Every release is built from this repository by GitHub Actions ([native.yml](.github/workflows/native.yml)) and each
  signing request is approved manually by an approver. Only binaries built from this project's own source code are signed.

### Privacy policy

Uniview does not collect telemetry and has no user accounts. It connects to other networked systems only as needed
to work:

- At startup it downloads [server.json](server.json) from GitHub to find the signaling server, then keeps a
  WebSocket connection to that server (currently Cloudflare Workers). The server sees the computer's ID, its IP
  address, and connection requests (including the password typed by the person connecting, which is forwarded to
  the target computer for checking). Nothing is stored.
- Screen images, keyboard/mouse input and clipboard contents are exchanged **only** during a session that the user
  accepted (by sharing their ID and password), directly between the two computers. Public STUN servers
  (stun.l.google.com) are used to discover network addresses for this connection.
