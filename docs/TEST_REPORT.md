# Báo cáo kiểm thử

2026-12-30, Windows 11 Home, i7-12700H, 16 GB. Toàn bộ test tự động chạy trên loopback; không mở cổng LAN nào, đúng yêu cầu không nghe trên mạng công ty khi test.

| Nhóm | Kết quả | Ghi chú |
|---|---|---|
| Rust: đơn vị | PASS 25/25 | LAN policy, crypto, tên file, ghi đĩa, ZIP, chứng chỉ |
| Rust: luồng qua socket thật | PASS 18/18 | Gồm chuỗi nghiệm thu 24 bước, phát lại, phân quyền, giới hạn, đổi mạng |
| Rust: HTTPS | PASS 5/5 | Range, cookie, tải bị kẹt, log không lộ bí mật |
| TypeScript: mã hóa | PASS 3/3 | |
| E2E iPhone bằng WebKit và Edge | PASS 26/26 | Hai chiều, ZIP, văn bản, tải lại trang rồi tiếp tục 120 MB, 5 kích thước, sáng/tối, vi/en |
| E2E giao diện PC trên Edge, IPC giả lập | PASS 5/5 | |
| fmt, clippy, tsc, eslint | PASS | |
| cargo audit, cargo deny, npm audit | PASS | Chi tiết trong SECURITY_REVIEW |
| Smoke test EXE bản phát hành | PASS 9/9 | Mở, mọi trang, CSP, IPC bị chặn, một instance, không mở cổng, thoát sạch |
| Cài, chạy, gỡ bằng bộ cài (im lặng, thư mục thử) | PASS | Không để lại thư mục, shortcut hay mục gỡ cài đặt |
| Mã Packet Link không gọi ra ngoài | PASS | |
| Toàn bộ tiến trình không gọi ra ngoài | **FAIL** | WebView2 mở một kết nối tới Microsoft, xem SECURITY.md |
| Bấm Bắt đầu chia sẻ trong EXE, listener LAN thật | **NOT TESTED** | Cố ý không mở trên mạng công ty |
| Truyền qua Wi-Fi hoặc Ethernet thật | **NOT TESTED** | |
| Hộp thoại, kéo thả, khay, Gửi tới, tự khởi động, dán ảnh trong EXE | **NOT TESTED** | Đã biên dịch, chưa bấm tay |
| Rút cáp, ngủ, VPN, Hyper-V, máy domain | **NOT TESTED** | Logic có test với dữ liệu giả |
| Windows 10, máy không có WebView2, ổ FAT32 thật | **NOT TESTED** | |
| Safari trên iPhone | **REQUIRES REAL IPHONE** | `IPHONE_TEST_CHECKLIST.md` |

WebKit của Playwright trên Windows gần giống nhưng **không phải** Safari iOS.

## Số đo

| Phép đo | Kết quả |
|---|---|
| iPhone → PC giả lập, loopback, 1 GiB | 145 MiB/s |
| PC → iPhone giả lập, loopback, 1 GiB | 177 MiB/s |
| Như trên, 2 GiB | 130 và 106 MiB/s |
| RAM riêng cao nhất của tiến trình benchmark, 2 GiB, khối 1 MiB (lấy mẫu 0,2 giây) | 10 MB |
| Nghỉ, `PacketLink.exe` | 6 MB, CPU 0,00% |
| Nghỉ, WebView2 | 172 MB, CPU 0,02% |

Tổng RAM nghỉ khoảng 178 MB, **vượt** mục tiêu tham khảo 150 MB; gần như toàn bộ là WebView2. Tốc độ trên đo với client Rust, nên không cho biết tốc độ Safari hay Wi-Fi. JavaScript trên iPhone nhiều khả năng là điểm nghẽn.
