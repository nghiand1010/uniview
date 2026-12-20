# Kế hoạch cải tiến Uniview

Mục tiêu: dễ dùng như TeamViewer/UltraViewer và chạy trên nhiều nền tảng như RustDesk, mà vẫn miễn phí, mã nguồn mở
và không cần tài khoản.

## Tóm tắt

Thứ tự đề xuất:

1. **Giai đoạn 1 – Kết nối được và an toàn:** TURN, hộp thoại Cho phép/Từ chối, xác thực không để lộ mật khẩu, notarize
   bản macOS.
2. **Giai đoạn 2 – Dùng được hằng ngày:** chọn màn hình, bảng phím đầy đủ, truyền tệp, chat, tự cập nhật.
3. **Giai đoạn 3 – Mượt và không cần người ngồi máy:** video qua RTP, mã hóa bằng GPU, chạy như dịch vụ.
4. **Giai đoạn 4 – Mở rộng nền tảng:** Wayland, Android, iOS.

Lý do: người dùng bỏ đi trước hết vì không kết nối được hoặc không tin tưởng, sau đó mới vì thiếu tính năng. Truy cập
không cần người chỉ nên làm sau khi xác thực đã chắc, vì đó là tính năng nguy hiểm nhất nếu mật khẩu bị lộ.

| Hạng mục | Giai đoạn | Ưu tiên | Độ lớn | Phụ thuộc |
|---|---|---|---|---|
| TURN/relay | 1 | P0 | Vừa | |
| Hộp thoại Cho phép/Từ chối | 1 | P0 | Nhỏ | |
| Xác thực không để lộ mật khẩu | 1 | P0 | Vừa | |
| Notarize bản macOS | 1 | P1 | Nhỏ | Tài khoản Apple Developer |
| Chọn màn hình | 2 | P0 | Vừa | |
| Bảng phím đầy đủ | 2 | P0 | Vừa | |
| Truyền tệp | 2 | P1 | Vừa | |
| Chat | 2 | P2 | Nhỏ | |
| Tự cập nhật | 2 | P1 | Vừa | Ký bản phát hành, notarize |
| Video qua RTP, bitrate tự điều chỉnh | 3 | P0 | Lớn | |
| Mã hóa bằng GPU | 3 | P1 | Lớn | Video qua RTP |
| Chạy như dịch vụ | 3 | P0 | Lớn | Xác thực mới, tự cập nhật |
| Wayland | 4 | P1 | Lớn | |
| Android | 4 | P1 | Lớn | Tách phần lõi, video qua RTP |
| iOS | 4 | P2 | Lớn | Tách phần lõi, video qua RTP |

P0 là việc phải có để kết thúc giai đoạn; P1 nên có; P2 có thể lùi.

## Hiện trạng

- Hai máy kết nối trực tiếp qua WebRTC và chỉ dùng STUN. Mạng chặn UDP hoặc NAT đối xứng ở cả hai phía sẽ báo lỗi.
- Video H.264 mã hóa bằng CPU (openh264), cố định 25 hình/giây, 3 Mbps, rộng tối đa 1920, gửi qua DataChannel tin cậy
  và có thứ tự. Mất một gói thì mọi khung hình sau phải chờ.
- Chỉ chụp màn hình chính.
- Phím được gửi theo tên phím hoặc ký tự. Bàn phím số, phím Windows và các phím khóa chưa được truyền đầy đủ.
- Đúng mật khẩu là vào thẳng, người ngồi máy không được hỏi.
- Mật khẩu đi qua máy chủ trung gian ở dạng đọc được. Máy chủ cũng chuyển SDP, nên một máy chủ bị chiếm có thể vừa biết
  mật khẩu vừa chen vào giữa phiên.
- Máy chủ đã chặn phản hồi kết nối giả, gắn ID với khóa bí mật của từng máy và giới hạn tần suất theo IP.

## Giai đoạn 1 – Kết nối được và an toàn

### TURN/relay (P0)

- Dùng giao thức TURN chuẩn vì thư viện WebRTC đã hỗ trợ sẵn, không cần tự viết relay. Dữ liệu qua TURN vẫn được mã hóa
  DTLS giữa hai máy.
- Máy chủ trung gian cấp tài khoản TURN tạm thời, hạn ngắn, chỉ cho cặp máy đã được chấp nhận. Không nhúng mật khẩu TURN
  vào ứng dụng.
- Chuẩn bị hai lựa chọn: dịch vụ TURN của Cloudflare (hợp với Worker hiện có) và coturn cho người tự dựng máy chủ.
- Cần có TURN qua TCP/TLS cổng 443, vì nhiều mạng công ty chỉ mở cổng này.
- Giao diện hiện "Trực tiếp" hay "Qua máy chủ chuyển tiếp".
- **Cần quyết định:** ai trả tiền băng thông. Ở 3 Mbps, một giờ dùng hết khoảng 1,35 GB mỗi chiều. Nên đặt trần dung lượng
  theo IP và theo phiên, đồng thời giảm bitrate khi đi qua relay.
- **Xong khi:** hai máy ở hai mạng chặn UDP hoàn toàn vẫn kết nối được.

### Hộp thoại Cho phép/Từ chối (P0)

- Sau khi đúng mật khẩu, máy được điều khiển hiện ID người kết nối và các nút **Cho phép**, **Chỉ xem**, **Từ chối**. Hết
  30 giây thì tự từ chối.
- Máy người hỗ trợ hiện "Đang chờ đối tác đồng ý". Thời gian chờ ở client hiện là 15 giây, phải tăng lên; máy chủ giữ yêu
  cầu 60 giây nên đã đủ.
- Thêm mã phản hồi `denied`. Máy chủ đã chuyển tiếp trường `code` nên không phải sửa.
- Cho phép tắt hộp thoại với máy truy cập không cần người (giai đoạn 3).
- **Xong khi:** không ai xem được màn hình trước khi người ngồi máy bấm đồng ý, trừ khi họ đã tự tắt hộp thoại.

### Xác thực không để lộ mật khẩu (P0)

- Dùng giao thức PAKE (SPAKE2 hoặc CPace) giữa hai máy. Máy chủ chỉ chuyển tiếp thông điệp, không biết mật khẩu và không
  thể dò ngoại tuyến. Băm mật khẩu rồi gửi là không đủ, vì mật khẩu 6 ký tự dò được rất nhanh.
- Dùng khóa thu được từ PAKE để xác thực dấu vân tay DTLS của cả hai bên. Đây là phần ngăn máy chủ chen vào giữa.
- Chống dò mật khẩu ở máy được điều khiển vẫn giữ như hiện nay, vì PAKE chỉ chặn dò ngoại tuyến.
- Chuyển đổi: thêm số phiên bản giao thức, cho chạy song song một thời gian có cảnh báo, rồi bỏ cách cũ. Phải chống việc
  máy chủ ép hai máy quay về cách cũ.
- Cùng lúc, thay khóa giữ ID gửi thẳng lên máy chủ bằng cặp khóa Ed25519: máy chủ gửi thử thách, client ký. Khi đó đổi
  hoặc lộ máy chủ không làm lộ khóa.
- Nên nhờ một người ngoài rà soát trước khi phát hành.
- **Xong khi:** có bài kiểm thử cho thấy máy chủ bị sửa đổi không đọc được mật khẩu và không chen được vào phiên.

### Notarize bản macOS (P1)

- Cần tài khoản Apple Developer (trả phí hằng năm) và chứng chỉ Developer ID.
- Trong GitHub Actions: ký với hardened runtime thay cho chữ ký tạm hiện nay, gửi bằng `notarytool`, rồi `stapler staple`.
- Chữ ký ổn định còn giúp macOS không hỏi lại quyền Screen Recording và Accessibility sau mỗi bản cập nhật.
- Kèm theo: màn hình hướng dẫn cấp hai quyền này, có nút mở đúng mục trong System Settings.
- **Xong khi:** tải file `.dmg` về mở được bằng cách bấm đúp, không có cảnh báo.

## Giai đoạn 2 – Dùng được hằng ngày

### Chọn màn hình (P0)

- Máy được điều khiển gửi danh sách màn hình (tên, kích thước, vị trí, màn hình chính). Người hỗ trợ chọn trên thanh công cụ.
- Tọa độ chuột phải quy đổi theo màn hình đang xem, kể cả tọa độ âm và tỉ lệ phóng khác nhau giữa các màn hình.
- Xử lý cắm, rút màn hình giữa phiên. Chế độ xem tất cả màn hình làm sau.
- **Xong khi:** chuột trúng đích trên máy có hai màn hình với tỉ lệ 100% và 150%.

### Bảng phím đầy đủ (P0)

- Thêm cách gửi theo vị trí phím vật lý (scancode), giữ cách gửi văn bản hiện nay cho gõ tiếng Việt và Unicode.
- Bổ sung bàn phím số, CapsLock/NumLock/ScrollLock, PrintScreen, Pause, Menu, F13–F24, phím phương tiện, phân biệt phím
  trái và phải, AltGr.
- Bắt phím hệ thống khi đang điều khiển (Alt+Tab, phím Windows) bằng hook bàn phím. Phải có phím tắt thoát rõ ràng.
- Thêm menu gửi tổ hợp: Ctrl+Alt+Del, Win+L, Alt+F4, Ctrl+Shift+Esc. Ctrl+Alt+Del trên Windows cần dịch vụ ở giai đoạn 3.
- Tùy chọn đổi Ctrl và Cmd khi hai máy khác hệ điều hành.
- **Xong khi:** bảng kiểm thử phím đạt trên từng cặp Windows, macOS, Linux.

### Truyền tệp (P1)

- Dùng DataChannel riêng để không làm nghẽn chuột và bàn phím.
- Bước 1: kéo thả vào cửa sổ và nút "Gửi tệp", có tiến độ, hủy, gửi tiếp khi đứt và kiểm tra SHA-256. Bước 2: cửa sổ duyệt
  tệp hai bên. Bước 3: sao chép, dán tệp qua clipboard.
- Quyền truyền tệp tách khỏi quyền điều khiển và hiện trong hộp thoại Cho phép.
- Bên nhận phải làm sạch tên tệp (chống `../`), không ghi đè và không tự mở tệp.
- **Xong khi:** gửi tệp 2 GB, ngắt mạng giữa chừng rồi gửi tiếp được, nội dung khớp.

### Chat (P2)

- Dùng DataChannel riêng, có khung chat hai bên và thông báo khi cửa sổ thu nhỏ.
- Không lưu nội dung sau phiên. Liên kết chỉ mở khi người dùng bấm.

### Tự cập nhật (P1)

- Ứng dụng đọc một tệp mô tả phiên bản có chữ ký Ed25519. Khóa công khai nằm sẵn trong ứng dụng, khóa bí mật không để trong
  kho mã. Kiểm chữ ký và mã băm trước khi cài, từ chối phiên bản cũ hơn.
- Windows: thay tệp `.exe` rồi mở lại. macOS: thay gói `.app` đã notarize. Linux: kho apt, hoặc chỉ báo có bản mới.
- Không cập nhật khi đang có phiên. Có kênh thử nghiệm và cách quay lại bản trước.
- Nên áp dụng chữ ký này cho cả `server.json`, vì tệp đó quyết định mọi ứng dụng kết nối tới đâu.
- **Xong khi:** bản cũ tự lên bản mới trên Windows và macOS; gói bị sửa một byte thì bị từ chối.

## Giai đoạn 3 – Mượt và không cần người ngồi máy

### Video qua RTP, bitrate tự điều chỉnh (P0)

- Chuyển từ DataChannel sang track video RTP, có NACK và PLI. Khi mất gói, bỏ khung cũ và đi tiếp, không chờ.
- Đo băng thông bằng TWCC và thuật toán GCC. Cần kiểm tra trước xem bản `webrtc` đang dùng đã có phần ước lượng băng thông
  hay phải tự viết.
- Điều chỉnh theo thứ tự: bitrate, số hình/giây, độ phân giải. Cho chọn ưu tiên nét hay ưu tiên mượt, tối đa 60 hình/giây.
- Không gửi khung hình khi màn hình không đổi. Gửi con trỏ chuột riêng để chuột phản hồi ngay.
- Giữ đường DataChannel cũ trong vài phiên bản để nói chuyện với client cũ.
- **Xong khi:** với mạng giả lập mất 3% gói và trễ 100 ms, hình không đứng quá nửa giây và độ trễ không tăng dần.

### Mã hóa bằng GPU (P1)

- Tách một giao diện chung cho bộ mã hóa và giải mã, openh264 là phương án dự phòng.
- Windows: Media Foundation trước (phủ cả Intel, AMD, NVIDIA), NVENC/AMF/QSV sau nếu cần. macOS: VideoToolbox.
  Linux: VAAPI.
- Giữ khung hình trên GPU từ lúc chụp tới lúc mã hóa, vì phần sao chép qua CPU có thể lấy mất lợi ích.
- Sau khi ổn định mới xét H.265 hoặc AV1. H.265 cần xem xét vấn đề bằng sáng chế.
- **Xong khi:** 1080p60 dùng ít CPU hơn rõ rệt so với openh264 trên cùng máy, và lỗi GPU thì tự chuyển về CPU.

### Chạy như dịch vụ, truy cập không cần người (P0)

- **Windows:** dịch vụ chạy quyền SYSTEM, mở tiến trình phụ trong phiên của người dùng để chụp và điều khiển. Phải xử lý
  màn hình đăng nhập, UAC và chuyển người dùng. Nhờ đó điều khiển được cả cửa sổ quyền quản trị, hiện chưa làm được.
- **macOS:** LaunchDaemon kèm LaunchAgent. **Linux:** dịch vụ systemd; màn hình đăng nhập làm sau.
- Cần bộ cài đặt, bản chạy ngay vẫn giữ cho hỗ trợ nhanh.
- Mật khẩu cố định phải đủ mạnh, lưu dạng băm Argon2 hoặc bản xác minh của PAKE. Thêm danh sách máy tin cậy theo khóa công
  khai, xác thực hai lớp tùy chọn và nhật ký kết nối.
- Mặc định tắt, bật cần quyền quản trị. Luôn hiện biểu tượng và thông báo khi có người điều khiển, để không bị dùng làm
  phần mềm theo dõi lén.
- Thêm sổ địa chỉ lưu trên máy và Wake-on-LAN (P2).
- **Xong khi:** khởi động lại máy Windows, chưa ai đăng nhập, vẫn kết nối và đăng nhập được từ xa.

## Giai đoạn 4 – Mở rộng nền tảng

### Wayland (P1)

- Dùng cổng `xdg-desktop-portal` (RemoteDesktop và ScreenCast) với PipeWire và libei, thay cho cách giả lập của X11.
- Lưu mã khôi phục của portal để không phải hỏi quyền mỗi lần.
- GNOME và KDE trước. Môi trường khác tùy mức hỗ trợ portal. Truy cập không cần người trên Wayland bị giới hạn bởi thiết kế
  của nó, nên phải ghi rõ trong tài liệu.
- **Xong khi:** xem và điều khiển được Ubuntu ở phiên Wayland mặc định.

### Android (P1) và iOS (P2)

- Trước hết tách phần lõi (máy chủ trung gian, WebRTC, giao thức) ra khỏi giao diện egui thành một crate riêng, không phụ
  thuộc `enigo`, `xcap`, `arboard`.
- Làm app **điều khiển** trước: chạm, cuộn hai ngón, phóng to, bàn phím ảo, hàng phím phụ. Giải mã bằng phần cứng của máy.
- **Android được điều khiển:** MediaProjection để chụp, AccessibilityService để điều khiển. Google Play siết chặt quyền này
  nên cần phương án phát hành APK trực tiếp.
- **iOS được xem:** ReplayKit, chỉ xem. iOS không cho ứng dụng điều khiển toàn máy.
- **Cần quyết định:** giao diện native (Kotlin và Swift) hay Flutter. Nên thử một bản mẫu nhỏ bằng Flutter trước, vì một người
  bảo trì hai giao diện native sẽ rất nặng.
- **Xong khi:** từ điện thoại Android điều khiển được máy Windows qua mạng di động.

## Việc nền làm xuyên suốt

- **Kiểm thử tự động:** chạy `server-worker/test/signaling.mjs` với cả hai máy chủ và kiểm thử client trong GitHub Actions ở
  mỗi lần đẩy mã. Hiện workflow chỉ chạy khi gắn thẻ phiên bản.
- **Phiên bản giao thức và khả năng hỗ trợ:** hai bên báo tính năng mình có khi kết nối. Nên làm ngay đầu giai đoạn 1, vì hầu hết
  hạng mục sau đều cần để giữ tương thích với bản cũ.
- **ID bỏ không:** ID đã có chủ hiện được giữ mãi. Cần lưu lần dùng cuối và thu hồi sau thời gian dài không dùng.
- **Mở rộng Worker:** mọi máy đang dùng chung một Durable Object. Khi số máy tăng nhiều, cần chia theo ID.
- **Chống lừa đảo:** cảnh báo "không cho người lạ điều khiển máy" trước khi chấp nhận, cùng kênh báo cáo ID lạm dụng.

## Rủi ro chính

| Rủi ro | Cách giảm |
|---|---|
| Chi phí băng thông TURN tăng đột biến | Trần dung lượng theo phiên và IP, giảm bitrate khi qua relay |
| Tự ghép mật mã sai | Dùng thư viện có sẵn, rà soát từ bên ngoài, kiểm thử với máy chủ giả mạo |
| Bị dùng để lừa đảo, diệt virus chặn | Hộp thoại đồng ý, luôn hiện khi bị điều khiển, ký mã |
| Khóa ký bản cập nhật bị lộ | Giữ khóa ngoài GitHub, có sẵn cách thay khóa |
| Quá nhiều nền tảng so với số người làm | Xong tiêu chí của giai đoạn trước mới sang giai đoạn sau |

## Việc nên làm ngay

1. Thêm phiên bản giao thức và danh sách khả năng hỗ trợ.
2. Làm hộp thoại Cho phép/Từ chối: nhỏ, hiệu quả thấy ngay.
3. Chọn nơi chạy TURN và mức trần chi phí, rồi nối vào client.
4. Đăng ký tài khoản Apple Developer, vì khâu duyệt có thể mất thời gian.
