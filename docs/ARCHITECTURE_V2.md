# Kiến trúc Packet Link

**Packet Link · Local Network Only · Embedded Local Web Server · Single QR Pairing · Bidirectional File Transfer · No External Infrastructure**

Không WebRTC, STUN, TURN, Cloudflare, tunnel, tài khoản hay máy chủ ngoài. iPhone chỉ cần Safari.

```mermaid
flowchart LR
  subgraph PC["PC Windows"]
    UI["Cửa sổ Tauri (React)"] -- "IPC, danh sách lệnh cố định" --> APP["App: phiên, hàng đợi, lượt truyền"]
    APP --> STORE["Đĩa: file tạm, SHA-256, đổi tên không ghi đè"]
    LAN["Chính sách LAN"] --> SRV["Web server: một IPv4, một cổng"]
    SRV --> APP
  end
  QR["Mã QR: địa chỉ và khóa 256 bit"] -. "Camera" .-> SAFARI
  SAFARI["Safari: trang và Web Worker"] <-- "HTTP hoặc HTTPS trong LAN, nội dung đã niêm phong" --> SRV
```

## Mã nguồn

| Nơi | Vai trò |
|---|---|
| `crates/core/src/lan.rs`, `win.rs` | Quyết định bộ điều hợp và thiết bị nào được phép; mọi lời gọi Win32 |
| `crates/core/src/server.rs` | Listener, kiểm tra từng request, endpoint |
| `crates/core/src/app.rs` | Ghép nối, phiên, đề nghị, lượt truyền, thời hạn |
| `crates/core/src/crypto.rs`, `ui/src/shared/crypto.ts` | Cùng một giao thức ở hai phía |
| `crates/core/src/store.rs`, `names.rs` | Đọc nguồn, ghi đích, ZIP, tên file |
| `src-tauri/` | Cửa sổ, khay, hộp thoại, Gửi tới, tự khởi động, log |
| `ui/src/mobile/`, `ui/src/desktop/` | Trang iPhone (nhúng vào EXE) và giao diện PC |

## Một QR, một phiên, nhiều lượt hai chiều

1. Người dùng bấm Bắt đầu chia sẻ. Cổng chỉ mở từ lúc này, trên đúng một địa chỉ IPv4.
2. QR chứa `#pair=<256 bit>`, sống 60 giây, dùng một lần. Phần sau `#` không được trình duyệt gửi lên mạng.
3. Safari chứng minh mình biết khóa bằng một thông điệp niêm phong. PC và iPhone hiện cùng mã 6 số. Người dùng bấm Cho phép.
4. PC trả một khóa phiên mới, ngẫu nhiên, đã niêm phong. Khóa QR hết giá trị.
5. Cả hai bên gửi đề nghị bất kỳ lúc nào; bên nhận phải chấp nhận từng đề nghị.
6. Phiên kết thúc khi ngắt, dừng, 30 phút không hoạt động, 8 giờ, đổi mạng hoặc PC ngủ. Khóa bị hủy, socket bị đóng.

## Mã hóa

- HKDF-SHA256, nhãn `packetlink/1/{pair|session}/{to-pc|to-phone}`: mỗi chiều một khóa.
- XChaCha20-Poly1305, nonce ngẫu nhiên 24 byte ở đầu mỗi thông điệp.
- Associated data: request dùng đường dẫn; phản hồi dùng `re <đường dẫn> <nonce của request>`; WebSocket thêm số thứ tự 64 bit. Không tráo, phát lại hay đổi thứ tự được.
- Server nhớ mọi nonce của phiên để từ chối phát lại.
- Hai chế độ dùng cùng giao thức. HTTPS thêm TLS, cookie `__Host-` và tải trực tiếp có Range. **Không có chế độ gửi nội dung ở dạng thường.**
- Không có forward secrecy đối với người đã chụp được QR **và** ghi lại lưu lượng lúc ghép nối.

## Đường đi của file

- **iPhone → PC:** khối 4 MiB (chỉnh 1–16), đúng thứ tự, ghi vào file tạm mở độc quyền và tự xóa nếu tiến trình chết. Khi SHA-256 khớp mới đổi tên, không bao giờ ghi đè, rồi gắn dấu "từ Internet".
- **PC → iPhone, HTTP:** Worker lấy từng khối, giải mã, băm, gom vào Blob. Khớp SHA-256 mới hiện nút Lưu.
- **PC → iPhone, HTTPS:** link tải của trình duyệt, có Range. Không biết được Safari đã lưu xong hay chưa, nên giao diện chỉ báo "PC đã gửi hết".
- **ZIP:** không nén, tạo trong file tạm tự xóa.
- Tối đa hai thao tác file mỗi chiều. Bộ nhớ không phụ thuộc kích thước file ở phía PC.

## Quyết định có chủ ý

| Quyết định | Lý do |
|---|---|
| Không có tự động nhận | Một lần quét không nên cho quyền ghi vô hạn |
| Không có chế độ HTTP không mã hóa | Tránh hạ cấp |
| Từ chối hồ sơ mạng Public và Domain | Theo yêu cầu chỉ LAN riêng. Máy đã join domain sẽ không chạy được trên mạng domain |
| Từ chối bộ điều hợp ảo | Máy dùng Hyper-V external switch sẽ bị từ chối dù cáp là thật |
| Chỉ một thiết bị | Đơn giản hóa quyền |
