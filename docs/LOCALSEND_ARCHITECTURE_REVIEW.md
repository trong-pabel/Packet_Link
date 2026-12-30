# Đánh giá kiến trúc LocalSend

Commit `e81861cbb444a423a86262b2731c917ba7ed2eaf` (v1.19.1), đọc tĩnh ngày 2026-12-30. Tên file nguồn đã đọc: `web.rs`, `save.rs`, `pin.rs`, `connection_limit.rs`, `peer_ip.rs`, `collect_to_json.rs`, `cert.rs`, `server/mod.rs`, `interface.rs`, `filename.rs`, `upload.html`, `download.html`, `web_share_page.dart`.

| Feature | LocalSend implementation | Packet Link proposed implementation | Security | Performance | Reuse decision |
|---|---|---|---|---|---|
| Web server nhúng | hyper, wildcard IPv4 và IPv6 (`server/mod.rs`) | hyper/axum, đúng một IPv4 LAN | Ít bề mặt hơn | Tương đương | Ý tưởng, viết độc lập |
| Hướng truyền | `WebMode` Download **hoặc** Upload (`web.rs`) | Một phiên hai chiều, nhiều lượt | Một đường xác thực | Không phải quét lại | Viết độc lập |
| Xác thực | PIN tùy chọn trong query, phiên theo IP (`pin.rs`, `web.rs`) | Khóa 256 bit trong fragment của QR, cộng bước duyệt trên PC | Không gửi bí mật lên mạng | Không đáng kể | Không dùng lại |
| Mã hóa web | HTTP hoặc chứng chỉ tự ký (`cert.rs`) | AEAD ở tầng ứng dụng, tùy chọn thêm TLS bằng chứng chỉ của người dùng | Nội dung không lộ khi nghe lén | Tốn CPU của Safari | Không dùng lại |
| Upload | Một XHR cho cả file (`upload.html`) | Khối 4 MiB, tiếp tục được, kiểm SHA-256 | Mỗi khối được xác thực | Thêm một vòng mỗi khối | Viết độc lập |
| Download | Link trình duyệt (`download.html`) | HTTPS: link trình duyệt có Range. HTTP: giải mã trong Web Worker | HTTP không lộ nội dung | HTTP bị giới hạn bởi RAM Safari | Ý tưởng cho HTTPS |
| Ghi đĩa | Channel có giới hạn, bộ đệm 512 KiB (`save.rs`) | Ghi từng khối, file tạm tự xóa, đổi tên không ghi đè | Không để lại file dở mang tên thật | Bộ nhớ có giới hạn | Ý tưởng, viết độc lập |
| Giới hạn kết nối | 64 tổng, 8 mỗi IP (`connection_limit.rs`) | 48 tổng, 16 mỗi IP | Chống cạn socket | Không đáng kể | Ý tưởng |
| Tìm thiết bị | Multicast và quét HTTP | Không có. Chỉ dùng QR | Không quét mạng | Không có lưu lượng nền | Loại bỏ |
| WebRTC, signaling | Có | Không | Không hạ tầng ngoài | Không áp dụng | Loại bỏ |
