# HANDOFF

2026-12-30. Mọi phase đã xong tới mức tự động được. Đọc theo thứ tự: `ARCHITECTURE_V2.md`, `TEST_REPORT.md`, `SECURITY_REVIEW.md`, `BUILD.md`.

## Việc tiếp theo

1. Kiểm tra trên iPhone thật và mạng LAN thật theo `IPHONE_TEST_CHECKLIST.md`. Đây là lần đầu listener thật được bật.
2. Bấm tay trong EXE: hộp thoại file, kéo thả, dán ảnh, khay, Gửi tới, tự khởi động.
3. Chỉnh `quick_download_max_mib` theo ngưỡng Safari đo được.
4. Kết nối của WebView2 tới Microsoft: chưa tìm được cách tắt chính thức. Đã thử `--host-resolver-rules`, `--disable-background-networking`, InPrivate. Đừng thêm cờ ẩn mà không đo lại bằng `e2e/smoke.mjs`.
5. Ký số nếu phát hành.

## Light Mode

- Mã đã viết xong cho Windows và iPhone. Bảng màu của cả hai chế độ ở `ui/src/shared/base.css`; `ThemeButton` và `useTheme` (đổi theo hệ thống ngay khi đang mở) ở `ui/src/shared/ui.tsx`.
- Windows lưu bằng `Settings.theme`. iPhone lưu khóa `theme` trong `localStorage` (chỉ là lựa chọn màu, không phải bí mật), theo từng địa chỉ IP:cổng. Bấm về đúng màu máy đang dùng thì trở lại theo hệ thống.
- Đã sửa lỗi lint trong `useTheme`. Typecheck, lint, 3 unit test và build giao diện Windows/iPhone đều đạt.
- E2E trên Edge và WebKit: 35 đạt, 7 ca desktop bỏ qua trên WebKit theo cấu hình. Đã kiểm tra lưu theme trên web iPhone, QR trong hai chế độ và đổi theme khi đang gửi tệp 100 MB qua loopback.
- Bản portable 0.2.0 được build bằng `npm.cmd run build` rồi `cargo.exe tauri build --no-bundle -- --locked --offline` trong `src-tauri`. EXE và `SHA256SUMS.txt` nằm ở `dist/portable-v0.2.0/`. SHA-256 cũng được ghi trong `RELEASE_NOTES_0.2.0.md` để đối chiếu khi phát hành.
- Smoke test trên EXE 0.2.0 đạt khi chạy lại bằng quyền người dùng desktop. Việc đổi sáng/tối và giữ theme qua lần đóng/mở đã được xác nhận trên EXE thử nghiệm trước khi nâng phiên bản. Không thay đổi ExecutionPolicy.
- Chưa kiểm tra màu thanh tiêu đề cửa sổ khi chọn khác với Windows.

## Lưu ý khi sửa

- Giao diện phải build trước Rust (`npm run build`), vì trang iPhone được nhúng vào EXE.
- `crypto.rs` và `ui/src/shared/crypto.ts` phải đổi cùng nhau.
- Thêm lệnh IPC thì sửa ba nơi: `main.rs`, `build.rs`, `capabilities/main.json`.
- Chuỗi mã lỗi cần khóa `e_<mã>` trong `ui/src/shared/i18n.ts`.
- E2E dùng host bản **release**; bản debug mã hóa quá chậm và gây timeout.
- Test không được mở listener trên địa chỉ LAN.
- Là Git repository. Light Mode nằm ở nhánh `feature/light-mode`.
- Có thể xóa để lấy lại chỗ: `D:\BuildCache\PacketLink` (cache build, công cụ audit, trình duyệt test).
