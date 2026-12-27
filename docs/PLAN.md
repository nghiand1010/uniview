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
| 0.4 | Kết nối được, không rớt, nhanh và nét | Giữ phiên khi mất máy chủ, tự nối lại, hộp thoại Cho phép, đường truyền hình mới, GPU, chọn màn hình, bảng phím, truyền tệp, mật khẩu không qua máy chủ, TURN, ký số |
| 0.5 | An toàn và đủ dùng để hỗ trợ | Duyệt tệp hai bên, chat, tự cập nhật |
| 0.6 | Không cần người ngồi máy | Âm thanh, dịch vụ, sổ địa chỉ |
| 0.7 trở đi | Thêm nền tảng | Wayland, Android, iOS |

| Hạng mục | Giai đoạn | Ưu tiên | Độ lớn | Phụ thuộc |
|---|---|---|---|---|
| Giữ phiên khi mất máy chủ, tự nối lại | 1 | P0 | Vừa | |
| TURN/relay (đã làm) | 1 | P0 | Vừa | |
| Hộp thoại Cho phép/Từ chối | 1 | P0 | Nhỏ | |
| Đổi mật khẩu sau mỗi phiên | 1 | P0 | Nhỏ | |
| Ký số bản Windows | 1 | P0 | Nhỏ | Hồ sơ SignPath |
| Notarize bản macOS | 1 | P1 | Nhỏ | Tài khoản Apple Developer |
| Xác thực không để lộ mật khẩu (đã làm, chuyển lên 0.4) | 1 | P0 | Vừa | |
| Chọn màn hình (đã làm, chuyển lên 0.4) | 1 | P0 | Vừa | |
| Bảng phím đầy đủ (phần chính đã làm, chuyển lên 0.4) | 1 | P0 | Vừa | |
| Truyền tệp (xong bước 1 và 2) | 1 | P0 | Vừa | |
| Chat (đã làm) | 2 | P1 | Nhỏ | |
| Tự cập nhật | 2 | P1 | Vừa | Ký số, notarize |
| Đường truyền hình mới (đã làm, chuyển lên 0.4) | 1 | P0 | Lớn | |
| Chạy như dịch vụ | 3 | P0 | Lớn | Xác thực mới, tự cập nhật |
| Mã hóa bằng GPU (Windows đã làm; còn macOS, Linux) | 1 | P1 | Lớn | Đường truyền hình mới |
| Nhiều phiên, sổ địa chỉ, âm thanh | 3 | P1 | Vừa | |
| Wayland | 4 | P1 | Lớn | |
| Android | 4 | P1 | Lớn | Tách phần lõi |
| iOS | 4 | P2 | Lớn | Tách phần lõi |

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
| Mạng không nối thẳng được | Có từ 0.4 nếu máy chủ bật TURN; mạng chặn UDP từ 0.5 | Có | Có, qua relay | Có |
| Truyền tệp | Chỉ qua clipboard: văn bản và ảnh | Có; tệp lớn 2–8 GB cần trả phí | Có | Có |
| Chat | Không | Có, là điểm mạnh | Có | Có |
| Nhiều màn hình | Không | ? | Có | Có |
| Truy cập không cần người | Không | Có | Có | Có |
| Âm thanh | Không | Trả phí | Có | Có |
| Sổ địa chỉ | Không | Trả phí | Có | Có |
| Ghi hình phiên | Không | Trả phí | Có | Có |
| In từ xa | Không | Không, theo chính hãng | Có, cần Windows 10 trở lên | Có |
| Wayland | Không | – | Thử nghiệm | ? |
| Mã hóa hình bằng GPU | Windows, từ 0.4 | ? | Có | ? |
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

Xếp theo mức ảnh hưởng, đã đối chiếu với mã nguồn bản 0.3.4. Mục 2, 3, 4, 7, 8 và 9 đã được xử lý trong mã nguồn
của 0.4 (mục 9 khi máy bị điều khiển chạy Windows).

**Nghiêm trọng**

1. **Chưa qua được mạng chặn UDP** (đã xử lý, relay qua TCP/TLS). Vẫn chưa qua được mạng bắt buộc dùng proxy HTTP.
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
16. **Không tự cập nhật,** nên các bản vá bảo mật tới người dùng rất chậm. Từ 0.4.2 có báo khi ra bản mới, vẫn phải tự tải.

**Vận hành**

17. Linux chụp từng ảnh một thay vì liên tục, nên chậm hơn; chưa điều khiển được trên Wayland.
18. Kiểm thử không chạy tự động khi đẩy mã (đã xử lý; từ 0.4.2 chạy cả trên macOS và trước khi phát hành).
19. Mọi máy dùng chung một Durable Object; ID đã có chủ được giữ mãi.

Đã xử lý ở 0.3.4: phản hồi kết nối giả, chiếm ID, và khóa máy người khác bằng mật khẩu sai.

## Giai đoạn 1 – Kết nối được và không rớt (0.4)

### Giữ phiên khi mất máy chủ, tự nối lại (P0) – đã làm

- Phiên sống theo kết nối giữa hai máy, không theo máy chủ. Mất máy chủ thì phiên vẫn chạy, client nối lại máy chủ ở nền.
- Máy chủ đánh dấu `lost` trong `bye` khi một bên chỉ mất kết nối máy chủ; client mới bỏ qua, client cũ kết thúc phiên như trước.
- Khi đường truyền giữa hai máy đứt, máy xem nối lại bằng mã phiên tạm thời, không hỏi mật khẩu, thử trong 60 giây.
- Đã thử với hai client thật trên cùng một máy: tắt máy chủ 15 giây thì phiên không gián đoạn; treo máy xem 14 giây thì
  phiên tự nối lại.
- **Còn phải thử:** đổi từ Wi-Fi sang mạng điện thoại trên hai máy thật, và macOS, Linux.

### Đường truyền hình mới (P0) – đã làm

Ban đầu định làm ở 0.6, được đưa lên vì "nhanh và nét" là ưu tiên số một.

- Màn hình được chia thành ô 32x32. Vùng đứng yên và thay đổi nhỏ (gõ chữ, di chuột) gửi đúng từng điểm ảnh, đủ màu. Cuộn trang
  gửi bằng lệnh "chép từ chỗ kia". Chỉ chuyển động lớn mới dùng H.264, và vùng đó được thay bằng điểm ảnh gốc sau khi đứng yên
  120 ms. Vùng kiểu ảnh chụp được phép sai tối đa 3/255, mắt không thấy được.
- Giữ nguyên độ phân giải màn hình, tối đa 60 hình/giây. Hình động tự nhỏ lại khi mạng hoặc máy chậm. Người xem chọn
  ưu tiên mượt hay nét, và bấm vào số fps để xem độ trễ, băng thông, gói mất.
- Gói tin tự thiết kế, đi trong RTP nên vẫn được WebRTC mã hóa: có gói bù, gửi lại gói mất, tự ước lượng băng thông. Máy xem báo
  về khi nó xử lý không kịp, để độ trễ không dồn lại.
- Mã hóa bằng GPU qua Media Foundation trên Windows; lỗi thì tự chuyển về CPU. Con trỏ chuột của máy Windows được gửi riêng.
- Máy dùng bản cũ vẫn dùng đường truyền cũ, đã thử hai chiều với 0.3.4.

Kết quả đo, màn hình 1920x1200, cả hai bên chạy trên cùng một laptop (Core Ultra 5 125U):

| Tình huống | Kết quả |
|---|---|
| Bản cũ, trang toàn chữ 1080p | Nén mất nét (21,7 dB), tối đa 25 hình/giây |
| Cuộn trang toàn chữ, không giới hạn mạng | 56–63 hình/giây, trễ 12–15 ms, 15–19 Mbps, gần như luôn đúng từng điểm ảnh |
| Phim chiếm phần lớn màn hình, nén bằng GPU | 48–59 hình/giây, trễ 41–55 ms, 14–17 Mbps |
| Cũng phim đó, nén bằng CPU | 39–52 hình/giây, trễ 53–94 ms, hình động tự giảm còn 1280x800 |
| Phim, mạng 20 Mbps, ping 50 ms, mất 1% | 47–55 hình/giây, trễ 94–146 ms |
| Cuộn, mạng 10 Mbps, ping 100 ms, mất 3% | 17–56 hình/giây, trễ 145–305 ms; ưu tiên nét: 13–47 hình/giây, trễ 151–327 ms |
| Cuộn, mạng 3 Mbps, ping 80 ms, mất 1% | 37–55 hình/giây, trễ 126–185 ms |

Nén bằng GPU giúp máy bị điều khiển tốn ít CPU hơn: 16 giây CPU so với 29 giây cho cùng một lượt thử, dù hình lớn hơn.
Bốn lượt mạng (không giới hạn, 10, 3 và 20 Mbps) đều cho hình đứng yên ở hai bên giống nhau, sai tối đa 3/255.
Độ trễ là từ lúc chụp tới lúc có hình ở máy xem, chưa tính thời gian hiển thị; bỏ 1–2 giây đầu khi
ứng dụng còn đang dò tốc độ. Mạng yếu là giả lập.

Còn lại:

- Đo trên hai máy thật, qua Internet và Wi-Fi, và **so sánh trực tiếp với TeamViewer, UltraViewer, RustDesk** trước khi quảng bá
  là nhanh hơn hay nét hơn.
- macOS và Linux: chưa chạy thử đường truyền mới; vẫn mã hóa bằng CPU. Việc tiếp theo là VideoToolbox và VAAPI.
- Giải mã ở máy xem vẫn bằng CPU (khoảng 15–18 ms mỗi hình khi xem phim), là chỗ chậm nhất hiện nay. Nên chuyển sang GPU.
- Giữ khung hình trên GPU từ lúc chụp tới lúc mã hóa. H.265/AV1 xét sau, H.265 cần xem xét bằng sáng chế.

### TURN/relay (P0) – đã làm, bật trên máy chủ ngày 20/12/2026

- Dùng TURN của Cloudflare (1.000 GB đầu mỗi tháng miễn phí, sau đó 0,05 USD/GB) cho Worker, và coturn cho người tự dựng
  máy chủ. Dữ liệu qua TURN vẫn được mã hóa DTLS giữa hai máy.
- Máy chủ trung gian cấp tài khoản TURN dùng trong 4 giờ, chỉ cho hai máy vừa chấp nhận nhau, tối đa 30 lần mỗi giờ cho một
  IP. Phiên dài hơn 4 giờ tự nối lại và nhận tài khoản mới.
- **Trần chi phí:** Cloudflare không có giới hạn tiền cho TURN, nên Worker tự đo lưu lượng (5 phút một lần) và ngừng cấp khi 31
  ngày gần nhất dùng hết 900 GB. Không đo được thì cũng không cấp. Phiên đang chạy vẫn tiếp tục, nên có thể vượt một ít.
- Ưu tiên nối thẳng; khi qua TURN, giao diện báo rõ, và hình cùng tệp mỗi thứ bị giới hạn khoảng 8 Mbps.
- **Chưa có:** trần dung lượng riêng cho từng IP. Một người cố ý phá có thể dùng hết phần miễn phí của cả tháng.
- **Mạng chặn UDP – đã làm (`native/src/tunnel.rs`):** webrtc-rs 0.12 chỉ nói UDP với TURN, nên ứng dụng mở một cổng UDP trên
  chính máy mình rồi chuyển tiếp qua TLS hoặc TCP tới TURN, ưu tiên cổng 443. Chỉ dùng khi TURN không trả lời qua UDP. Đã thử
  phiên thật với TURN thử nghiệm qua TCP khi một hoặc cả hai bên không dùng UDP, kể cả TURN sập giữa chừng, và kiểm tra TLS với
  máy chủ Cloudflare thật. **Còn phải làm:** deploy Worker mới để máy chủ gửi địa chỉ TCP/TLS, rồi thử trên mạng chặn UDP thật.
- Đã thử phiên thật qua TURN của Cloudflare trên một máy. **Còn phải thử:** hai máy thật đều sau NAT đối xứng.

### Hộp thoại Cho phép/Từ chối (P0) – đã làm

- Sau khi đúng mật khẩu, máy được điều khiển hiện ID người kết nối và các nút **Cho phép**, **Chỉ xem**, **Từ chối**. Không
  trả lời trong 30 giây thì tự từ chối (12 giây với người kết nối dùng bản cũ, vì bản cũ chỉ chờ 15 giây).
- Cửa sổ tự hiện lại nếu đang thu nhỏ. Tắt được hộp thoại trong ứng dụng.
- Mật khẩu đổi sau mỗi phiên và sau khi từ chối, có tùy chọn giữ nguyên.

### Ký số bản Windows (P0)

- Quy trình SignPath đã có sẵn trong `native.yml` nhưng chỉ chạy khi đặt `SIGNPATH_API_TOKEN`. Cần nộp hồ sơ SignPath Foundation
  rồi thêm khóa vào GitHub.
- README đang ghi "Windows releases are signed", chưa đúng. Sửa câu này, nhưng kiểm tra yêu cầu của SignPath trước khi bỏ phần ghi công
  họ.
- Công bố mã băm SHA-256 của từng tệp trong mỗi bản phát hành: đã làm, có từ 0.4.2.
- **Xong khi:** `Get-AuthenticodeSignature` báo `Valid`, và quy trình phát hành tự dừng nếu tệp chưa ký.

### Notarize bản macOS (P1)

- Cần tài khoản Apple Developer (trả phí hằng năm) và chứng chỉ Developer ID.
- Trong GitHub Actions: ký với hardened runtime thay cho chữ ký tạm hiện nay, gửi bằng `notarytool`, rồi `stapler staple`.
- Chữ ký ổn định còn giúp macOS không hỏi lại quyền Screen Recording và Accessibility sau mỗi bản cập nhật.
- Kèm theo: màn hình hướng dẫn cấp hai quyền này, có nút mở đúng mục trong System Settings.
- **Xong khi:** tải file `.dmg` về mở được bằng cách bấm đúp, không có cảnh báo.

## Giai đoạn 2 – An toàn và đủ dùng để hỗ trợ (0.5)

### Xác thực không để lộ mật khẩu (P0) – đã làm, chuyển lên 0.4

- Hai máy chứng minh với nhau là biết mật khẩu bằng SPAKE2 (`native/src/auth.rs`). Máy chủ chỉ chuyển tiếp, không đọc được
  mật khẩu và không có gì để dò ngoại tuyến. Mỗi lần kết nối, kẻ đứng giữa chỉ đoán được đúng một mật khẩu.
- Khóa thu được dùng để xác thực mô tả kết nối của cả hai bên, trong đó có dấu vân tay chứng chỉ, nên máy chủ không chen vào
  giữa được. Nối lại phiên cũng dùng cách này thay cho mã phiên gửi thẳng.
- Không cần sửa máy chủ: thông điệp đi trong các trường có sẵn, chạy được cả với máy chủ không chuyển số phiên bản.
- Thêm giới hạn 60 mật khẩu sai mỗi phút cho tất cả ID cộng lại, vì máy chủ có thể bịa ra bao nhiêu ID cũng được. Với mức
  này, thử hết các mật khẩu mất khoảng 28 năm. Đổi lại, ai gửi liên tục trên 60 lần sai mỗi phút từ nhiều mạng có thể làm
  máy đó tạm thời không nhận kết nối mới.
- Bản cũ: khi máy bên kia là 0.3.4, người hỗ trợ được cảnh báo và phải đồng ý trước khi mật khẩu được gửi theo cách cũ. Khi
  người xin kết nối dùng 0.3.4, hộp thoại Cho phép ghi rõ điều đó. Sẽ bỏ hẳn cách cũ ở một bản sau.
- Đã thử với ứng dụng thật và máy chủ gian (`server-worker/test/evil-server.mjs`): tráo chứng chỉ ở từng chiều, bỏ bằng
  chứng, giả vờ đã được chấp nhận, ép về cách cũ. Tất cả đều bị phát hiện, và mật khẩu không xuất hiện ở máy chủ.
- **Giới hạn:** nếu người dùng vẫn bấm đồng ý khi được cảnh báo về bản cũ thì máy chủ đọc được mật khẩu. Máy chủ vẫn biết ai
  kết nối với ai và có thể chặn kết nối.
- **Còn lại:** nhờ một người ngoài rà soát (thư viện `spake2` chưa được kiểm định độc lập); thay khóa giữ ID gửi thẳng lên máy
  chủ bằng cặp khóa Ed25519, việc này cần sửa cả hai máy chủ.

### Chọn màn hình (P0) – đã làm

- Máy được điều khiển gửi danh sách màn hình; từ hai màn hình trở lên thì thanh công cụ có ô chọn. Cắm, rút hoặc đổi độ phân
  giải giữa phiên thì danh sách và hình tự cập nhật. Nối lại phiên thì vẫn xem màn hình đã chọn.
- Chuột và con trỏ tính theo màn hình đang xem. Trên Windows, bài kiểm thử cho thấy mọi điểm ảnh đều trúng đích, kể cả màn
  hình nằm bên trái hoặc phía trên màn hình chính.
- **Còn phải thử:** máy thật có hai màn hình ở tỉ lệ 100% và 150% (máy phát triển chỉ có một màn hình, nên mới thử với màn
  hình thứ hai giả lập), macOS, Linux.
- Chế độ xem tất cả màn hình làm sau.

### Bảng phím đầy đủ (P0) – đã làm một phần

- Đã có: phím Windows, Alt+Tab, Alt+F4, Alt+Esc, Ctrl+Esc, PrintScreen, Pause, Menu, ScrollLock, F13–F24. Trên Windows các phím
  này được bắt bằng hook, chỉ khi cửa sổ Uniview ở phía trước. Ctrl+Alt+Shift+X bật hoặc tắt.
- Menu "Phím" gửi Windows, Alt+Tab, Alt+F4, Ctrl+Shift+Esc, PrintScreen; thêm Ctrl+Alt+Del khi máy kia không chạy Windows.
- Ctrl và Cmd tự đổi chỗ khi một bên là máy Mac.
- Sửa lỗi cũ: các tổ hợp với dấu như Ctrl+-, Ctrl+=, Ctrl+/ trước đây không tới được máy kia.
- Không gửi: CapsLock và NumLock (chữ và số gửi sang đã đúng sẵn), phím âm lượng và đa phương tiện (giữ cho máy đang ngồi).
- **Còn lại:** gửi theo scancode cho trò chơi và máy ảo; phân biệt phím trái, phải và phím trên bàn phím số; AltGr khi hai máy
  khác bố cục phím; Win+L; Ctrl+Alt+Del trên Windows (cần dịch vụ ở giai đoạn 3); bắt phím hệ thống trên macOS và Linux.
- **Xong khi:** bảng kiểm thử phím đạt trên từng cặp Windows, macOS, Linux.

### Truyền tệp (P0) – xong bước 1 và 2

- Gửi được cả hai chiều bằng kéo thả hoặc nút "Gửi tệp"; có tiến độ, hủy, gửi tiếp khi nối lại phiên và kiểm tra SHA-256.
- Tệp vào thư mục Tải xuống. Tên tệp được làm sạch, không ghi đè, không tự mở, và trên Windows được đánh dấu là tệp từ Internet.
- Quyền nhận tệp tách khỏi quyền điều khiển, có trong cài đặt và hộp thoại Cho phép. Phía người hỗ trợ được hỏi với từng tệp.
- Dùng DataChannel riêng và tự nhường đường truyền cho hình. Đo trên một máy: khoảng 17 MB/giây khi mạng không giới hạn. Với
  mạng giả lập 10 Mbps, hình giữ khoảng 45–55 hình/giây trong lúc gửi, tệp đi khoảng 5 Mbps.
- Đã thử với ứng dụng thật trên một máy: tệp 2 GB, máy gửi bị treo 14 giây giữa chừng, gửi tiếp từ chỗ dừng và nội dung khớp.
- **Bước 2, cửa sổ duyệt tệp hai bên:** người hỗ trợ xem thư mục của cả hai máy, chọn nhiều tệp để gửi hoặc lấy về. Mặc định
  tắt; người ngồi máy bật trong cài đặt hoặc hộp thoại Cho phép, và thấy mọi tệp đi, đến. Chỉ chiều này: máy được điều khiển
  không xem được máy người hỗ trợ. Không có xóa, đổi tên hay ghi đè. Đường dẫn mạng (\\máy\...) bị từ chối, vì chỉ cần xem
  là Windows đã gửi thông tin đăng nhập tới máy chủ đó. Mỗi thư mục hiện tối đa 5.000 mục.
- **Còn lại:** gửi cả thư mục; gửi tiếp sau khi đóng ứng dụng; bước 3 là sao chép, dán tệp
  qua clipboard. Chưa thử trên hai máy thật.

### Chat (P1) – đã làm

- Khung chat nằm ngay cạnh phiên ở cả hai máy, bật tắt bằng nút hoặc Ctrl+Alt+Shift+M. Có tin mới thì khung tự mở và cửa sổ
  báo ở thanh tác vụ, nhưng không giành bàn phím.
- Khi đang gõ chat, không phím nào được gửi sang máy kia; bấm vào hình hoặc Esc để điều khiển lại.
- Dùng DataChannel riêng. Tin chưa được xác nhận sẽ gửi lại khi nối lại phiên, không mất và không lặp.
- Không lưu nội dung sau phiên. Liên kết hiện đầy đủ địa chỉ và chỉ mở khi người dùng bấm.
- Đã thử với hai ứng dụng thật trên một máy, kể cả treo máy xem 14 giây. **Còn phải thử:** hai máy thật, macOS, Linux, phím
  tắt và bộ gõ tiếng Việt trong ô chat.

### Tự cập nhật (P1)

- Ứng dụng đọc một tệp mô tả phiên bản có chữ ký Ed25519. Khóa công khai nằm sẵn trong ứng dụng, khóa bí mật không để trong
  kho mã. Kiểm chữ ký và mã băm trước khi cài, từ chối phiên bản cũ hơn.
- Windows: thay tệp `.exe` rồi mở lại. macOS: thay gói `.app` đã notarize. Linux: kho apt, hoặc chỉ báo có bản mới.
- Không cập nhật khi đang có phiên. Có kênh thử nghiệm và cách quay lại bản trước.
- Nên áp dụng chữ ký này cho cả `server.json`, vì tệp đó quyết định mọi ứng dụng kết nối tới đâu.
- **Xong khi:** bản cũ tự lên bản mới trên Windows và macOS; gói bị sửa một byte thì bị từ chối.

## Giai đoạn 3 – Không cần người ngồi máy (0.6)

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
  mỗi lần đẩy mã. Đã làm; bản phát hành cũng chỉ được đăng khi mọi kiểm thử đạt.
- **Phiên bản giao thức và khả năng hỗ trợ:** hai bên báo tính năng mình có khi kết nối. Nên làm ngay đầu giai đoạn 1, vì hầu hết
  hạng mục sau đều cần để giữ tương thích với bản cũ.
- **ID bỏ không:** ID đã có chủ hiện được giữ mãi. Cần lưu lần dùng cuối và thu hồi sau thời gian dài không dùng.
- **Mở rộng Worker:** mọi máy đang dùng chung một Durable Object. Khi số máy tăng nhiều, cần chia theo ID.
- **Chống lừa đảo:** cảnh báo "không cho người lạ điều khiển máy" trước khi chấp nhận (đã có trong hộp thoại Cho phép); còn thiếu
  kênh báo cáo ID lạm dụng.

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
4. Thử TURN với hai máy thật ở hai mạng khác nhau.
5. Nộp hồ sơ SignPath và đăng ký Apple Developer, vì các khâu duyệt có thể mất thời gian.

## Nguồn

- UltraViewer: [bảng giá](https://www.ultraviewer.net/en/pricing.html), [trang tải](https://www.ultraviewer.net/en/download.html),
  [bài so sánh với TeamViewer của chính hãng](https://www.ultraviewer.net/en/200000149-ultraviewer-vs-teamviewer-a-detailed-comparison-of-features-pricing-and-ease-of-use.html)
- RustDesk: [bảng giá](https://rustdesk.com/pricing), [kho mã](https://github.com/rustdesk/rustdesk),
  [tài liệu Linux và Wayland](https://rustdesk.com/docs/en/client/linux/)
- TeamViewer: [mô tả sản phẩm](https://www.teamviewer.com/en/legal/product-descriptions/teamviewer-core/),
  [tính năng điều khiển từ xa](https://teamviewer.com/en-us/info/remote-control-software)
- Cloudflare: [câu hỏi về TURN](https://developers.cloudflare.com/realtime/turn/faq/),
  [tài khoản TURN tạm thời](https://developers.cloudflare.com/realtime/turn/generate-credentials/)
