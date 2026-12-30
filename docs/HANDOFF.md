# HANDOFF

2026-12-30. Mọi phase đã xong tới mức tự động được. Đọc theo thứ tự: `ARCHITECTURE_V2.md`, `TEST_REPORT.md`, `SECURITY_REVIEW.md`, `BUILD.md`.

## Việc tiếp theo

1. Kiểm tra trên iPhone thật và mạng LAN thật theo `IPHONE_TEST_CHECKLIST.md`. Đây là lần đầu listener thật được bật.
2. Bấm tay trong EXE: hộp thoại file, kéo thả, dán ảnh, khay, Gửi tới, tự khởi động.
3. Chỉnh `quick_download_max_mib` theo ngưỡng Safari đo được.
4. Kết nối của WebView2 tới Microsoft: chưa tìm được cách tắt chính thức. Đã thử `--host-resolver-rules`, `--disable-background-networking`, InPrivate. Đừng thêm cờ ẩn mà không đo lại bằng `e2e/smoke.mjs`.
5. Ký số nếu phát hành.

## Lưu ý khi sửa

- Giao diện phải build trước Rust (`npm run build`), vì trang iPhone được nhúng vào EXE.
- `crypto.rs` và `ui/src/shared/crypto.ts` phải đổi cùng nhau.
- Thêm lệnh IPC thì sửa ba nơi: `main.rs`, `build.rs`, `capabilities/main.json`.
- Chuỗi mã lỗi cần khóa `e_<mã>` trong `ui/src/shared/i18n.ts`.
- E2E dùng host bản **release**; bản debug mã hóa quá chậm và gây timeout.
- Test không được mở listener trên địa chỉ LAN.
- Không phải Git repository; chưa commit gì.
- Có thể xóa để lấy lại chỗ: `D:\BuildCache\PacketLink` (cache build, công cụ audit, trình duyệt test).
