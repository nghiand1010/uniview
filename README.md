# Uniview – điều khiển máy tính từ xa miễn phí

Ứng dụng kiểu TeamViewer/AnyDesk, mã nguồn mở, chạy trên **Windows, macOS, Linux**.

- Mỗi máy có **ID 9 số** và **mật khẩu ngẫu nhiên**.
- Người hỗ trợ nhập ID + mật khẩu → xem màn hình và điều khiển chuột/bàn phím.
- Hình ảnh và thao tác đi **trực tiếp giữa 2 máy (P2P)** qua WebRTC, được mã hoá (DTLS/SRTP). Máy chủ chỉ làm "tổng đài" ghép nối, không nhìn thấy màn hình.

## Cấu trúc

```
Uniview/
├── server/          Signaling server (Node.js + WebSocket)
│   ├── server.js
│   └── Dockerfile
└── app/             Ứng dụng desktop (Electron)
    ├── main.js      Tiến trình chính: chụp màn hình, nhận lệnh điều khiển
    ├── input.js     Giả lập chuột/bàn phím (nut-js)
    ├── preload.js
    └── renderer/    Giao diện + WebRTC
```

## Chạy thử trên máy của bạn

Cần Node.js 20 trở lên.

```powershell
cd server; npm install; npm start
```

Mở cửa sổ terminal khác:

```powershell
cd app; npm install; npm start
```

Để thử điều khiển, chạy app trên **2 máy** (hoặc 2 lần trên cùng máy), trên máy A nhập ID + mật khẩu của máy B rồi bấm **Kết nối**.
Nếu 2 máy khác nhau, ở mục **Cài đặt máy chủ** của mỗi app hãy điền địa chỉ server, ví dụ `ws://192.168.1.10:8080`.

## Đưa lên Internet cho mọi người dùng

1. **Thuê 1 VPS** (khoảng 100–150k/tháng là đủ) và chạy signaling server:
   ```bash
   docker build -t uniview-server ./server
   docker run -d --restart=always -p 8080:8080 uniview-server
   ```
   Đặt sau Nginx/Caddy có HTTPS để dùng `wss://ten-mien-cua-ban` (bắt buộc nên làm khi dùng thật).
2. **Cài TURN server (coturn)** trên cùng VPS. Khoảng 10–20% trường hợp 2 máy nằm sau NAT/tường lửa khó, không kết nối trực tiếp được; khi đó dữ liệu đi vòng qua TURN.
3. Sửa giá trị mặc định `ws://localhost:8080` trong `app/renderer/renderer.js` thành địa chỉ server của bạn, rồi đóng gói.

## Đóng gói file cài đặt

```powershell
cd app; npm run dist:win     # .exe (cài đặt + portable)
```
```bash
npm run dist:mac     # .dmg   – phải build trên máy Mac
npm run dist:linux   # .AppImage, .deb
```

Gợi ý: dùng GitHub Actions để build cả 3 hệ điều hành tự động.

## Lưu ý theo hệ điều hành

- **macOS**: cấp quyền *Screen Recording* và *Accessibility* cho Uniview trong System Settings › Privacy & Security. Muốn phát hành rộng cần ký số + notarize (tài khoản Apple Developer 99 USD/năm).
- **Windows**: không điều khiển được cửa sổ chạy quyền Admin (UAC) nếu Uniview không chạy bằng quyền Admin. Nên ký số file .exe để tránh cảnh báo SmartScreen.
- **Linux**: điều khiển chạy trên X11; Wayland hiện chỉ hỗ trợ xem màn hình.

## Đã có / chưa có

Đã có (bản 0.1):
- ID + mật khẩu, khoá 1 phút sau 5 lần sai mật khẩu
- Xem màn hình 30 fps, điều khiển chuột (trái/phải/giữa, cuộn), bàn phím, toàn màn hình
- Chế độ "chỉ xem", nút ngắt kết nối luôn hiện trên máy bị điều khiển
- Tự kết nối lại server, giữ nguyên ID giữa các lần mở

Nên làm tiếp:
- Hộp thoại "Cho phép / Từ chối" khi có người kết nối
- Đồng bộ clipboard, truyền file, chat
- Chọn màn hình khi có nhiều màn hình, gửi âm thanh
- Truy cập không cần người ngồi máy (mật khẩu cố định, chạy nền khi khởi động)
- Gửi Ctrl+Alt+Del, chạy dưới dạng Windows Service

> Nếu bạn cần một sản phẩm hoàn chỉnh ngay, tham khảo **RustDesk** (mã nguồn mở, miễn phí, tự host được server) – có thể fork và đổi thương hiệu thay vì tự viết lại từ đầu.
