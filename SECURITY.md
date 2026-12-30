# Bảo mật Packet Link

Không phần mềm nào an toàn tuyệt đối. Trang này nói rõ ứng dụng làm gì và **không** làm gì.

## Chọn chế độ

| | Kết nối nhanh | HTTPS tin cậy |
|---|---|---|
| Người nghe lén trong LAN đọc được nội dung | Không | Không |
| Kẻ đứng giữa thay được trang web và lấy khóa | **Có thể** | Không, nếu chứng chỉ đúng |
| Dùng cho | Mạng riêng tin cậy | Dữ liệu nhạy cảm, file lớn |

Đừng dùng Kết nối nhanh trên Wi-Fi khách, quán cà phê, khách sạn hoặc mạng bạn không kiểm soát.

## Ứng dụng làm

- Chỉ mở một cổng trên một địa chỉ LAN, chỉ sau khi bạn bấm Bắt đầu chia sẻ.
- Từ chối mạng Public, Domain, VPN, bộ điều hợp ảo và máy ngoài subnet. Dừng khi mạng đổi hoặc PC ngủ.
- Cần QR và bấm Cho phép. Mỗi lượt gửi đều cần bên nhận đồng ý.
- Không bao giờ ghi đè file. File nhận được gắn dấu từ Internet để Windows và phần mềm diệt virus kiểm tra như thường lệ.
- Mã của Packet Link không gửi gì ra Internet: không đo lường, không tự cập nhật, không quảng cáo. Lịch sử tắt sẵn.

## Ứng dụng không làm

- Không quét virus. File đã nhận vẫn có thể độc hại.
- Không sửa Firewall, hồ sơ mạng, chứng chỉ, Defender, SmartScreen, dịch vụ hay registry hệ thống. Không cần quyền quản trị.
- Không che được việc hai máy đang trao đổi dữ liệu và dung lượng gần đúng.

## WebView2 của Microsoft vẫn tự kết nối

Cửa sổ trên PC dùng WebView2, một thành phần của Microsoft. Khi mở app, tiến trình `msedgewebview2.exe` tạo một kết nối TLS tới dải địa chỉ của Microsoft (đo được `40.99.x.x`, `40.104.x.x`, `52.98.x.x`, cổng 443). Packet Link đã tắt mạng nền, cấm phân giải tên miền và chạy ở chế độ InPrivate, nhưng kết nối này vẫn còn. Nội dung của nó chưa được xác định. App không cần kết nối đó để hoạt động; IT có thể chặn nó bằng Firewall. File không đi qua WebView2, nhưng tên file và văn bản hiển thị thì có.

## Trên máy công ty

Hãy hỏi bộ phận IT trước khi dùng. Truyền file ra điện thoại có thể vi phạm quy định dữ liệu dù kết nối được mã hóa. Bản build **chưa ký số**; đối chiếu SHA-256 trong `SHA256SUMS.txt`, không tắt SmartScreen.

Chi tiết: `docs/THREAT_MODEL.md`, `docs/SECURITY_REVIEW.md`.
