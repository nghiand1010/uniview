# Kế hoạch cải tiến Uniview

Mục tiêu: dễ dùng như TeamViewer/UltraViewer và chạy trên nhiều nền tảng như RustDesk, mà vẫn miễn phí, mã nguồn mở
và không cần tài khoản.

## Tóm tắt

Uniview hiện tốt ở ba điểm: miễn phí hoàn toàn, không cần cài đặt hay tài khoản, và chạy được trên Windows, macOS, Linux.
Điểm yếu lớn nhất là **độ tin cậy**, chứ chưa phải thiếu tính năng: nhiều mạng không kết nối được, và phiên đang chạy bị
ngắt mỗi khi mất kết nối máy chủ trung gian.

Hướng đi đề xuất: **dễ như UltraViewer, mở như RustDesk**, nhắm vào việc hỗ trợ nhanh cho người thân, khách hàng nhỏ. Không
chạy theo phần quản trị doanh nghiệp của TeamViewer.

| Bản | Mục tiêu | Nội dung chính |
|---|---|---|
| 0.4 | Kết nối được và không rớt | Giữ phiên khi mất máy chủ, tự nối lại, TURN, hộp thoại Cho phép, ký số |
| 0.5 | An toàn và đủ dùng để hỗ trợ | Mật khẩu không qua máy chủ, chọn màn hình, bảng phím, truyền tệp, chat, tự cập nhật |
| 0.6 | Mượt và không cần người ngồi máy | Video RTP, GPU, âm thanh, dịch vụ, sổ địa chỉ |
| 0.7 trở đi | Thêm nền tảng | Wayland, Android, iOS |

| Hạng mục | Giai đoạn | Ưu tiên | Độ lớn | Phụ thuộc |
|---|---|---|---|---|
| Giữ phiên khi mất máy chủ, tự nối lại | 1 | P0 | Vừa | |
| TURN/relay | 1 | P0 | Vừa | |
| Hộp thoại Cho phép/Từ chối | 1 | P0 | Nhỏ | |
| Đổi mật khẩu sau mỗi phiên | 1 | P0 | Nhỏ | |
| Ký số bản Windows | 1 | P0 | Nhỏ | Hồ sơ SignPath |
| Notarize bản macOS | 1 | P1 | Nhỏ | Tài khoản Apple Developer |
| Xác thực không để lộ mật khẩu | 2 | P0 | Vừa | Phiên bản giao thức |
| Chọn màn hình | 2 | P0 | Vừa | |
| Bảng phím đầy đủ | 2 | P0 | Vừa | |
| Truyền tệp | 2 | P0 | Vừa | |
| Chat | 2 | P1 | Nhỏ | |
| Tự cập nhật | 2 | P1 | Vừa | Ký số, notarize |
| Video qua RTP, bitrate tự điều chỉnh | 3 | P0 | Lớn | |
| Chạy như dịch vụ | 3 | P0 | Lớn | Xác thực mới, tự cập nhật |
| Mã hóa bằng GPU | 3 | P1 | Lớn | Video qua RTP |
| Nhiều phiên, sổ địa chỉ, âm thanh | 3 | P1 | Vừa | |
| Wayland | 4 | P1 | Lớn | |
| Android | 4 | P1 | Lớn | Tách phần lõi, video qua RTP |
| iOS | 4 | P2 | Lớn | Tách phần lõi, video qua RTP |

P0 là việc phải có để kết thúc giai đoạn; P1 nên có; P2 có thể lùi. Truy cập không cần người chỉ làm sau khi xác thực đã
chắc, vì đó là tính năng nguy hiểm nhất nếu mật khẩu bị lộ.

## So sánh

Thông tin tra ngày 20/12/2026, ưu tiên trang chính thức của từng hãng; phần chưa đối chiếu được ghi ngay dưới bảng. Dấu "?" là chưa kiểm chứng được.

| | Uniview 0.3.4 | UltraViewer | RustDesk 1.5.5 | TeamViewer |
|---|---|---|---|---|
| Giá | Miễn phí | Miễn phí có quảng cáo; trả phí 3,99–7,99 USD/tháng | Miễn phí; máy chủ Pro từ 11,88 USD/tháng | Miễn phí cho cá nhân, phi thương mại; còn lại trả phí |
| Mã nguồn | Mở, MIT | Đóng | Mở, AGPL-3.0 | Đóng |
| Tự dựng máy chủ | Có | ? | Có | ? |
| Windows / macOS / Linux | Có / Có / Có (X11) | Trang tải chỉ có Windows | Có / Có / Có | Có / Có / Có |
| Android / iOS | Không | Không thấy | Có / Có | Có / Có |
| Mạng không nối thẳng được | **Không kết nối được** | Có | Có, qua relay | Có |
| Truyền tệp | Chỉ qua clipboard: văn bản và ảnh | Có; tệp lớn 2–8 GB cần trả phí | Có | Có |
| Chat | Không | Có, là điểm mạnh | Có | Có |
| Nhiều màn hình | Không | ? | Có | Có |
| Truy cập không cần người | Không | Có | Có | Có |
| Âm thanh | Không | Trả phí | Có | Có |
| Sổ địa chỉ | Không | Trả phí | Có | Có |
| Ghi hình phiên | Không | Trả phí | Có | Có |
| In từ xa | Không | Không, theo chính hãng | Có, cần Windows 10 trở lên | Có |
| Wayland | Không | – | Thử nghiệm | ? |
| Mã hóa hình bằng GPU | Không | ? | Có | ? |
| Máy chủ của hãng không đọc được phiên | Chưa chắc chắn, xem hạn chế 5 | ? | ? | Hãng công bố mã hóa đầu cuối |

Chưa đối chiếu với tài liệu của hãng, chỉ dựa vào hiểu biết chung hoặc trang bên thứ ba: khả năng đi qua mạng khó của cả ba phần
mềm; truy cập không cần người của UltraViewer; chat, âm thanh, ghi hình, sổ địa chỉ và nhiều màn hình của RustDesk; âm thanh, ghi
hình và sổ địa chỉ của TeamViewer. Nên cài thử cả ba trước khi dùng bảng này để quảng bá.

### Rút ra cho Uniview

- **Học UltraViewer:** tệp tải rất nhỏ (3,5 MB), mở lên là dùng được, chat nằm ngay cạnh phiên, hỗ trợ nhiều khách cùng lúc.
  Đây là đối thủ gần nhất với người dùng Việt Nam. Uniview có lợi thế là chạy trên macOS, Linux và không quảng cáo.
- **Học RustDesk:** relay tự dựng, dịch vụ chạy nền, nhiều định dạng phát hành. Đây là đối thủ gần nhất về triết lý. Lưu ý giấy
  phép: RustDesk dùng AGPL-3.0, nên **không được chép mã của họ** vào Uniview đang dùng MIT; chỉ tham khảo cách làm.
- **Học TeamViewer:** kết nối được ở mọi mạng và quy trình cấp quyền rõ ràng. Người dùng cá nhân thường phàn nàn vì bị nghi dùng
  thương mại rồi bị giới hạn; Uniview nên cam kết không bao giờ làm vậy.
- **Không nên đuổi theo:** quản lý hàng loạt thiết bị, SSO, tích hợp phiếu hỗ trợ, trợ lý AI.

## Hạn chế hiện tại

Xếp theo mức ảnh hưởng, đã đối chiếu với mã nguồn bản 0.3.4.

**Nghiêm trọng**

1. **Không có relay.** Chỉ dùng STUN, nên mạng chặn UDP hoặc NAT đối xứng hai phía là không kết nối được.
2. **Phiên chết theo máy chủ trung gian.** Dữ liệu đi thẳng giữa hai máy, nhưng khi mất kết nối máy chủ thì client tự kết thúc
   luôn phiên. Mỗi lần deploy Worker hay mạng chớp một chút là người dùng bị văng.
3. **Không tự nối lại.** Đổi Wi-Fi hay mất mạng vài giây là phải nhập lại từ đầu.
4. **Không hỏi người ngồi máy.** Đúng mật khẩu là vào thẳng. Mật khẩu cũng không đổi sau phiên, nên người vừa hỗ trợ có thể quay
   lại bất cứ lúc nào khi ứng dụng còn mở.
5. **Mật khẩu đi qua máy chủ ở dạng đọc được.** Máy chủ còn chuyển cả SDP, nên máy chủ bị chiếm có thể vừa biết mật khẩu vừa chen
   vào giữa phiên.
6. **Bản Windows chưa ký số.** Đã kiểm tra tệp `.exe` của v0.3.3: không có chữ ký, dù README ghi là có. Windows sẽ cảnh báo khi
   mở, rất bất lợi cho một phần mềm điều khiển từ xa. Bản macOS cũng chưa notarize.

**Đáng kể**

7. **Hình ảnh cố định:** 25 hình/giây, 3 Mbps, rộng tối đa 1920, mã hóa bằng CPU. Mạng yếu thì giật, mạng mạnh cũng không nét hơn.
8. **Nghẽn khi mất gói:** video đi qua DataChannel tin cậy và có thứ tự, mất một gói thì mọi khung hình sau phải chờ.
9. **Không thấy con trỏ của máy kia** trên Windows, nên không biết nó đang là hình bàn tay, chữ I hay đang quay chờ.
10. **Chỉ xem được màn hình chính.**
11. **Thiếu phím:** bàn phím số, phím Windows, Alt+Tab, Ctrl+Alt+Del chưa truyền đầy đủ.
12. **Không truyền tệp, không chat, không âm thanh.**
13. **Không điều khiển được cửa sổ quyền quản trị** trên Windows, kể cả hộp thoại UAC.
14. **Đóng cửa sổ là mất kết nối:** không có biểu tượng ở khay hệ thống, không tự chạy cùng máy.
15. **Mỗi lần chỉ một phiên,** không có danh sách máy đã kết nối.
16. **Không tự cập nhật,** nên các bản vá bảo mật tới người dùng rất chậm.

**Vận hành**

17. Linux chụp từng ảnh một thay vì liên tục, nên chậm hơn; chưa điều khiển được trên Wayland.
18. Kiểm thử không chạy tự động khi đẩy mã.
19. Mọi máy dùng chung một Durable Object; ID đã có chủ được giữ mãi.

Đã xử lý ở 0.3.4: phản hồi kết nối giả, chiếm ID, và khóa máy người khác bằng mật khẩu sai.

## Giai đoạn 1 – Kết nối được và không rớt (0.4)

### Giữ phiên khi mất máy chủ, tự nối lại (P0)

- Tách vòng đời phiên khỏi kết nối máy chủ: mất máy chủ thì vẫn giữ phiên và nối lại máy chủ ở nền. Đây là việc nên làm đầu tiên.
- Khi đã nối lại, hai máy không cần ghép cặp lại chừng nào phiên WebRTC còn sống. Máy chủ phải không gửi `bye` ngay khi một bên
  rớt, mà chờ một khoảng ngắn, và chỉ cho đúng chủ ID khôi phục cặp.
- Khi đường truyền giữa hai máy đứt, dùng ICE restart. Nếu không được thì kết nối lại bằng mã phiên tạm thời, không hỏi mật khẩu.
- Màn hình giữ khung hình cuối và hiện "Đang nối lại…" trong tối đa 60 giây.
- **Xong khi:** tắt máy chủ 30 giây giữa phiên mà hình vẫn chạy; đổi từ Wi-Fi sang mạng điện thoại thì tự nối lại.

### TURN/relay (P0)

- Dùng giao thức TURN chuẩn vì thư viện WebRTC đã hỗ trợ sẵn, không cần tự viết relay. Dữ liệu qua TURN vẫn được mã hóa
  DTLS giữa hai máy.
- Máy chủ trung gian cấp tài khoản TURN tạm thời, hạn ngắn, chỉ cho cặp máy đã được chấp nhận. Không nhúng mật khẩu TURN
  vào ứng dụng.
- Chuẩn bị hai lựa chọn: dịch vụ TURN của Cloudflare (hợp với Worker hiện có; miễn phí 1.000 GB đầu mỗi
  tháng, sau đó 0,05 USD/GB, tra ngày 20/12/2026) và coturn cho người tự dựng máy chủ.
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
- Mặc định đổi mật khẩu mới sau mỗi phiên, có tùy chọn giữ nguyên.
- **Xong khi:** không ai xem được màn hình trước khi người ngồi máy bấm đồng ý, trừ khi họ đã tự tắt hộp thoại.

### Ký số bản Windows (P0)

- Quy trình SignPath đã có sẵn trong `native.yml` nhưng chỉ chạy khi đặt `SIGNPATH_API_TOKEN`. Cần nộp hồ sơ SignPath Foundation
  rồi thêm khóa vào GitHub.
- README đang ghi "Windows releases are signed", chưa đúng. Sửa câu này, nhưng kiểm tra yêu cầu của SignPath trước khi bỏ phần ghi công
  họ.
- Công bố mã băm SHA-256 của từng tệp trong mỗi bản phát hành.
- **Xong khi:** `Get-AuthenticodeSignature` báo `Valid`, và quy trình phát hành tự dừng nếu tệp chưa ký.

### Notarize bản macOS (P1)

- Cần tài khoản Apple Developer (trả phí hằng năm) và chứng chỉ Developer ID.
- Trong GitHub Actions: ký với hardened runtime thay cho chữ ký tạm hiện nay, gửi bằng `notarytool`, rồi `stapler staple`.
- Chữ ký ổn định còn giúp macOS không hỏi lại quyền Screen Recording và Accessibility sau mỗi bản cập nhật.
- Kèm theo: màn hình hướng dẫn cấp hai quyền này, có nút mở đúng mục trong System Settings.
- **Xong khi:** tải file `.dmg` về mở được bằng cách bấm đúp, không có cảnh báo.

## Giai đoạn 2 – An toàn và đủ dùng để hỗ trợ (0.5)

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

### Truyền tệp (P0)

- Dùng DataChannel riêng để không làm nghẽn chuột và bàn phím.
- Bước 1: kéo thả vào cửa sổ và nút "Gửi tệp", có tiến độ, hủy, gửi tiếp khi đứt và kiểm tra SHA-256. Bước 2: cửa sổ duyệt
  tệp hai bên. Bước 3: sao chép, dán tệp qua clipboard.
- Quyền truyền tệp tách khỏi quyền điều khiển và hiện trong hộp thoại Cho phép.
- Bên nhận phải làm sạch tên tệp (chống `../`), không ghi đè và không tự mở tệp.
- **Xong khi:** gửi tệp 2 GB, ngắt mạng giữa chừng rồi gửi tiếp được, nội dung khớp.

### Chat (P1)

- Làm theo UltraViewer: khung chat mở ngay cạnh phiên, có phím tắt bật tắt.
- Dùng DataChannel riêng, có khung chat hai bên và thông báo khi cửa sổ thu nhỏ.
- Không lưu nội dung sau phiên. Liên kết chỉ mở khi người dùng bấm.

### Tự cập nhật (P1)

- Ứng dụng đọc một tệp mô tả phiên bản có chữ ký Ed25519. Khóa công khai nằm sẵn trong ứng dụng, khóa bí mật không để trong
  kho mã. Kiểm chữ ký và mã băm trước khi cài, từ chối phiên bản cũ hơn.
- Windows: thay tệp `.exe` rồi mở lại. macOS: thay gói `.app` đã notarize. Linux: kho apt, hoặc chỉ báo có bản mới.
- Không cập nhật khi đang có phiên. Có kênh thử nghiệm và cách quay lại bản trước.
- Nên áp dụng chữ ký này cho cả `server.json`, vì tệp đó quyết định mọi ứng dụng kết nối tới đâu.
- **Xong khi:** bản cũ tự lên bản mới trên Windows và macOS; gói bị sửa một byte thì bị từ chối.

## Giai đoạn 3 – Mượt và không cần người ngồi máy (0.6)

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
- Wake-on-LAN (P2).
- **Xong khi:** khởi động lại máy Windows, chưa ai đăng nhập, vẫn kết nối và đăng nhập được từ xa.

### Nhiều phiên, sổ địa chỉ, âm thanh (P1)

- Nhiều phiên cùng lúc, mỗi phiên một thẻ. Phần lõi hiện chỉ giữ được một phiên nên phải sửa cấu trúc này trước.
- Sổ địa chỉ và lịch sử kết nối lưu trên máy, không cần tài khoản. Không lưu mật khẩu tạm thời.
- Biểu tượng ở khay hệ thống, đóng cửa sổ vẫn chạy nền nếu người dùng bật.
- Truyền âm thanh máy tính bằng Opus qua WebRTC, mặc định tắt.
- Ghi hình phiên (P2): bên bị ghi phải được báo.

## Giai đoạn 4 – Mở rộng nền tảng (0.7 trở đi)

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

1. Giữ phiên khi mất máy chủ: lỗi gây khó chịu nhất và không phụ thuộc việc khác.
2. Thêm phiên bản giao thức và danh sách khả năng hỗ trợ.
3. Hộp thoại Cho phép/Từ chối và đổi mật khẩu sau phiên: nhỏ, hiệu quả thấy ngay.
4. TURN của Cloudflare, kèm trần dung lượng để không phát sinh chi phí.
5. Sửa phần nói về chữ ký trong README, nộp hồ sơ SignPath và đăng ký Apple Developer, vì các khâu duyệt có thể mất thời gian.

## Nguồn

- UltraViewer: [bảng giá](https://www.ultraviewer.net/en/pricing.html), [trang tải](https://www.ultraviewer.net/en/download.html),
  [bài so sánh với TeamViewer của chính hãng](https://www.ultraviewer.net/en/200000149-ultraviewer-vs-teamviewer-a-detailed-comparison-of-features-pricing-and-ease-of-use.html)
- RustDesk: [bảng giá](https://rustdesk.com/pricing), [kho mã](https://github.com/rustdesk/rustdesk),
  [tài liệu Linux và Wayland](https://rustdesk.com/docs/en/client/linux/)
- TeamViewer: [mô tả sản phẩm](https://www.teamviewer.com/en/legal/product-descriptions/teamviewer-core/),
  [tính năng điều khiển từ xa](https://teamviewer.com/en-us/info/remote-control-software)
- Cloudflare: [câu hỏi về TURN](https://developers.cloudflare.com/realtime/turn/faq/),
  [tài khoản TURN tạm thời](https://developers.cloudflare.com/realtime/turn/generate-credentials/)
