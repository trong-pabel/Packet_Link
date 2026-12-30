# Threat model

**Tài sản:** file trên PC, nội dung đang truyền, thư mục nhận, khóa phiên, khóa riêng TLS.

| Đối tượng | Chặn bằng | Còn lại |
|---|---|---|
| Máy ngoài LAN, Internet, VPN | Nghe đúng một IPv4 riêng; kiểm tra subnet, route on-link, bộ điều hợp cho từng kết nối và request | Phụ thuộc thông tin Windows trả về |
| Máy khác trong LAN, không có QR | Khóa 256 bit, duyệt trên PC, giới hạn socket và kích thước | Thấy được PC đang mở cổng; có thể gây chậm bằng cách chiếm kết nối |
| Người chụp trộm QR | 60 giây, dùng một lần, so mã 6 số, một thiết bị | Nếu họ quét trước và người dùng duyệt nhầm |
| Nghe lén thụ động | Mã hóa đầu cuối tầng ứng dụng | Thấy địa chỉ, thời điểm, dung lượng gần đúng |
| **Đứng giữa chủ động** (ARP spoofing, Wi-Fi giả) | Chế độ HTTPS với chứng chỉ đã tin cậy | **Kết nối nhanh không chống được:** có thể thay JavaScript và lấy khóa |
| iPhone đã ghép nhưng độc hại | Chấp nhận từng đề nghị, làm sạch tên, không ghi đè, giới hạn dung lượng, xác nhận riêng file nguy hiểm | Người dùng vẫn có thể mở file độc hại |
| Trang web khác trong trình duyệt | `Host` và `Origin` chính xác, không CORS, CSP | |
| Nội dung độc hại trong tên hoặc văn bản | Chỉ là text, CSP, ESLint cấm `innerHTML`, `nosniff` | Lỗi của chính Safari hoặc WebView2 |
| Runtime WebView2 | Chỉ nạp trang đi kèm, tắt mạng nền, InPrivate | Vẫn tự mở một kết nối tới Microsoft, xem `SECURITY.md` |
| Phần mềm chạy cùng tài khoản Windows | **Ngoài phạm vi** | Đọc được bộ nhớ, cấu hình, file |
| Chuỗi cung ứng | Lockfile, `--ignore-scripts`, audit, deny, nguồn duy nhất | Dependency bị chiếm mà chưa có advisory |

Giả định: Windows, Safari và WebView2 được cập nhật; hồ sơ mạng Private đúng thực tế; người dùng so mã trước khi duyệt.
