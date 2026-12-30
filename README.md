# Packet Link

Truyền file, ảnh, video và văn bản **hai chiều** giữa PC Windows và iPhone trong cùng mạng LAN. iPhone chỉ cần Safari: không cài app, không tài khoản, không qua máy chủ trung gian.

*Two-way file and text transfer between a Windows PC and an iPhone over the local network. No iPhone app, no account, no cloud. The app is available in Vietnamese and English.*

> **Trạng thái: 0.2.0, bản thử nghiệm.** Test tự động đã qua trên loopback. Chưa có kết quả thử trên iPhone và mạng LAN thật. Bản build chưa ký số. Chưa nên dùng cho dữ liệu nhạy cảm.

## Tính năng

- Quét một mã QR, gửi nhiều lượt cả hai chiều trong cùng phiên.
- Phải bấm **Cho phép** trên PC sau khi so mã 6 số. Bên nhận duyệt từng lượt.
- Nội dung luôn được mã hóa bằng XChaCha20-Poly1305. Không có chế độ gửi không mã hóa.
- Chỉ nghe trên một địa chỉ IPv4 của mạng Riêng tư (Private), tự dừng khi mạng đổi hoặc PC ngủ.
- Chế độ HTTPS tùy chọn, dùng chứng chỉ của chính bạn.
- Mã QR sống 60 giây và dùng một lần. Phiên kéo dài tối đa 8 giờ, hoặc tự ngắt sau 30 phút không dùng.

## Cách dùng

Cần Windows 10/11 x64 có WebView2 Runtime và iPhone chạy iOS 18 trở lên, cùng một mạng.

1. Mở `PacketLink.exe`, bấm **Bắt đầu chia sẻ**.
2. Quét mã QR bằng Camera của iPhone.
3. So mã 6 số trên hai máy, giống nhau thì bấm **Cho phép**.
4. Gửi file từ một trong hai máy, bên kia bấm **Nhận**.

Hướng dẫn đầy đủ và cách xử lý khi không kết nối được: [README_VI.md](README_VI.md).

## Giới hạn cần biết

- **Kết nối nhanh (HTTP)** mã hóa nội dung nhưng không chống được kẻ chủ động đứng giữa trong mạng. Chỉ dùng trên mạng riêng tin cậy, hoặc dùng HTTPS.
- Kết nối nhanh giới hạn 512 MiB cho mỗi file tải về iPhone.
- Mã Packet Link không gọi ra Internet, nhưng WebView2 của Microsoft vẫn tự mở một kết nối tới Microsoft.

Chi tiết: [SECURITY.md](SECURITY.md) và [mô hình đe dọa](docs/THREAT_MODEL.md).

## Build từ mã nguồn

Cần Rust stable (MSVC), Visual Studio Build Tools (C++ và Windows SDK), Node 24+ và `cargo install tauri-cli --locked`.

Trước tiên, sửa hoặc xóa đường dẫn ổ `D:` trong `.cargo/config.toml` nếu máy bạn không có. Sau đó:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\build.ps1
```

EXE và bộ cài nằm trong `dist\`. Lệnh test và lint: [docs/BUILD.md](docs/BUILD.md).

## Cấu trúc

| Thư mục | Nội dung |
|---|---|
| `crates/core` | Lõi Rust: máy chủ LAN, mã hóa, phiên, truyền file |
| `src-tauri` | Ứng dụng Windows (Tauri 2) |
| `ui` | Giao diện React cho PC và trang cho iPhone |
| `e2e` | Test Playwright |
| `docs` | [Kiến trúc](docs/ARCHITECTURE_V2.md), [API](docs/API.md), [rà soát bảo mật](docs/SECURITY_REVIEW.md), [báo cáo test](docs/TEST_REPORT.md) |

## Đóng góp

Tạo nhánh mới, push nhánh đó rồi mở Pull Request vào `main`.
