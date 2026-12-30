# Packet Link 0.2.0 — Giao diện sáng và tối

Packet Link 0.2.0 bổ sung giao diện sáng cho ứng dụng Windows và trang web mở từ iPhone. Giao diện sáng dùng nền trắng và xám nhạt, điểm nhấn xanh dương và đổ bóng nhẹ. Giao diện tối giữ bảng màu hiện có.

## Điểm mới

- Dùng nút mặt trời hoặc mặt trăng ở góc trên bên phải để đổi giao diện ngay trên màn hình đang mở. Quá trình gửi và nhận tệp tiếp tục khi đổi theme.
- Trên Windows, lựa chọn được lưu sau khi đóng ứng dụng. Có thể chọn **Theo hệ thống** trong Cài đặt để tự động đổi theo Windows.
- Trên web iPhone, trình duyệt lưu lựa chọn theo địa chỉ và cổng của Packet Link. Khi chuyển về màu hiện tại của iPhone, trang web tiếp tục theo giao diện hệ thống.
- Mã QR kết nối giữ nét đen, nền trắng và lề bốn ô trong cả hai chế độ.

## Tải và chạy

Tải `PacketLink.exe` cho Windows, rồi mở trực tiếp. Đây là bản portable thử nghiệm, dùng WebView2 Runtime có sẵn trên máy. EXE chưa ký số nên Windows có thể hiển thị cảnh báo SmartScreen. Đối chiếu SHA-256 trong `SHA256SUMS.txt` trước khi chạy.

SHA-256 của `PacketLink.exe`

```text
46ac03fc8d1328fe0ab01cc57e39cd151d1ef876f12be0363c8eb54213b353d7
```

## Kiểm thử

Đã kiểm tra giao diện, chuyển theme khi đang gửi tệp 100 MB qua loopback, lưu theme khi tải lại web iPhone và hiển thị QR ở cả hai chế độ. Bộ Playwright trên Edge và WebKit có 35 ca đạt, 7 ca Windows được bỏ qua trên WebKit theo cấu hình. Bản portable 0.2.0 đã qua smoke test trên Windows. Việc quét QR bằng iPhone thật và thử trên mạng LAN thật vẫn đang chờ.
