# Security review

Ngày 2026-12-30. Gồm: tự rà soát, một lượt đọc độc lập bằng agent khác không được cho biết kết luận trước, test tấn công trên loopback và kiểm tra dependency. **Chưa có** pentest bởi con người hay bên thứ ba, chưa thử trên mạng thật.

## Lỗi tìm thấy và đã sửa

Lượt đọc độc lập không thấy lỗi vượt xác thực, path traversal, ghi đè, phát lại hay CSRF.

| # | Lỗi | Mức | Sửa | Test |
|---|---|---|---|---|
| 1 | Mất gói trả lời cuối: PC báo xong nhưng iPhone mất file hoặc văn bản | Trung bình | Hỏi lại nhận cùng câu trả lời; văn bản giữ tới hết phiên | `a_lost_answer_never_loses_the_file_or_text` |
| 2 | Tải HTTPS dài hơn 30 phút bị cắt | Trung bình | Byte đã gửi tính là hoạt động | `native_downloads_count_as_activity_and_stalled_ones_end` |
| 3 | Máy lạ trong LAN chiếm hết kết nối, kể cả sau khi ghép | Trung bình | Hạn chót cho body, hạn chờ ghi 30 giây, đóng socket của máy khác khi ghép, WebSocket tính vào giới hạn | `pairing_drops_the_sockets_of_everybody_else` |
| 4 | File rỗng PC → iPhone luôn lỗi | Thấp–trung bình | So với SHA-256 rỗng | như #1 |
| 5 | Tải HTTPS bị tạm dừng giữ suất và khóa file nguồn | Thấp–trung bình | Đóng kết nối sau 30 giây, Safari tiếp tục bằng Range | như #2 |
| 6 | Đề nghị đang bay khi ngắt kết nối còn sót lại | Thấp | Kiểm tra lại phiên khi thêm | Chỉ đọc mã |
| 7 | Khe hở khi kiểm tra lại mạng | Thấp | Bộ đếm: chỉ đánh dấu sạch sau khi kiểm tra xong | `network_change_stops_everything`; riêng khe hở chỉ đọc mã |
| 8 | Đường dẫn SMB bị chạm tới trước khi từ chối | Thấp | Kiểm tra trước mọi truy cập, gồm ổ mạng đã gán chữ cái | `a_failed_send_keeps_the_queue_and_remote_paths_are_refused` |
| 9 | iPhone làm phình lịch sử | Thấp | Chỉ ghi lượt đã chấp nhận, tối đa 20 tên | như #8 |
| 10 | Mất hàng đợi nếu phiên kết thúc lúc gửi | Thấp | Trả lại hàng đợi | như #8 (nhánh file lỗi) |
| 11 | Thiếu loại file nguy hiểm | Thấp | Thêm HTML, SVG, MHT, `appref-ms`, macro Office | Test tên file |
| 12 | ZIP đã hủy sống lại | Thấp | Chỉ cập nhật khi còn đang tạo | `a_cancelled_zip_stays_cancelled` |

Trước đó, lúc viết: đổi tên không ghi đè từng không nhận ra trùng tên; endpoint đọc từng dùng kích thước khối mới thay vì của lượt đang chạy. Đã sửa và có test.

## Dependency

| Kiểm tra | Kết quả |
|---|---|
| `cargo audit` | Không có lỗ hổng. 3 cảnh báo "unmaintained" (`zbus_names`, `zvariant`, `zvariant_derive`) chỉ dùng cho Linux, không nằm trong bản Windows |
| `cargo deny` (đích Windows) | advisories, bans, licenses, sources đều đạt |
| `npm audit` | 0 lỗ hổng. Cài với `--ignore-scripts` |

## Hạn chế còn lại

1. Kết nối nhanh không chống được kẻ đứng giữa chủ động (xem `THREAT_MODEL.md`).
2. WebView2 của Microsoft tự mở một kết nối tới Microsoft (xem `SECURITY.md`). Tiêu chí "không request ra ngoài" chỉ đạt với mã Packet Link và trang iPhone, **không đạt** với runtime này.
3. EXE và bộ cài chưa ký số.
4. Máy lạ trong LAN vẫn có thể gây khó kết nối tạm thời trước khi ghép.
5. Nếu mất điện giữa lúc nhận, một file `.packetlink-*.part` ẩn có thể còn lại; xóa tay được.
6. Trên ổ FAT/exFAT không gắn được dấu "từ Internet".
7. Khóa phiên nằm trong `sessionStorage` của tab Safari để chịu được tải lại trang; bị xóa khi ngắt.
