# Mã hóa trong Safari qua HTTP: khả thi tới đâu

Đối tượng: Safari iOS 18+ mở `http://<IP LAN>`. Đây không phải secure context.

| API | Trong HTTP LAN | Cách xử lý |
|---|---|---|
| `crypto.getRandomValues` | Có | Tạo nonce |
| `crypto.subtle` | Không | Dùng `@noble/ciphers` và `@noble/hashes`, thuần JavaScript, đóng gói sẵn |
| Web Worker | Có | Mã hóa ngoài luồng giao diện, tối đa hai file cùng lúc |
| Service Worker, OPFS, File System Access | Không | Không ghi thẳng ra đĩa khi giải mã được, nên phải giữ trong Blob |
| `navigator.share`, `navigator.clipboard` | Không | Link tải về; chọn văn bản để sao chép tay |
| Wake Lock | Không | Hướng dẫn giữ màn hình sáng |

## Lựa chọn

- XChaCha20-Poly1305, nonce ngẫu nhiên 24 byte, HKDF-SHA256 để tách khóa theo chiều. Không tự chế thuật toán.
- Mỗi khối là một thông điệp AEAD độc lập. Đường dẫn (lượt, file, số khối) nằm trong associated data nên không thể tráo khối. Không dùng secretstream vì nó buộc phát lại từ đầu sau khi Safari tải lại trang.
- Không dùng WASM: nhanh hơn không nhiều trong phép đo thử, nhưng buộc CSP phải thêm `wasm-unsafe-eval`.

## Đo thử bằng Node trên máy phát triển, không phải iPhone

| Phép đo | MB/s |
|---|---|
| noble XChaCha20-Poly1305 | khoảng 70 |
| noble SHA-256 | 45–55 |
| libsodium WASM AEAD | 80–112 |
| hash-wasm SHA-256 | khoảng 75 |

Mã hóa và băm chạy nối tiếp nên một file sẽ chậm hơn từng số riêng lẻ. **Tốc độ thật trên iPhone: REQUIRES REAL IPHONE.**

## Giới hạn không vượt qua được

1. Trang và JavaScript đi qua HTTP. Kẻ tấn công **chủ động** đứng giữa có thể thay JavaScript và lấy khóa. Mã hóa chỉ chống nghe lén thụ động. Vì thế ứng dụng không hiển thị là "an toàn hoàn toàn".
2. File tải về phải nằm trong bộ nhớ hoặc vùng Blob của Safari. Mặc định chặn trên 512 MiB, cảnh báo trên 100 MB. Ngưỡng thật: REQUIRES REAL IPHONE.
3. iOS có thể tạm dừng hoặc tải lại trang khi khóa màn hình. Upload tiếp tục được sau khi chọn lại đúng file. Download trong chế độ nhanh phải tải lại từ đầu.

**Kết luận:** khả thi cho ảnh, tài liệu và video vừa phải trong mạng riêng tin cậy. File lớn hoặc dữ liệu nhạy cảm nên dùng chế độ HTTPS với chứng chỉ iPhone đã tin cậy.
