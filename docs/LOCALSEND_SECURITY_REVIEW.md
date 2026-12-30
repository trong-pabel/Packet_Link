# Đánh giá bảo mật LocalSend

Ngày xem: 2026-12-30. Phạm vi: đọc từ xa qua GitHub API và raw file. Không clone, không chạy, không cài, không tải bản nhị phân. Không gửi mã Packet Link ra ngoài.

Đây là đánh giá có giới hạn, **không** phải kết luận rằng LocalSend an toàn tuyệt đối hoặc không an toàn.

## Nguồn

| Mục | Giá trị | Mức xác minh |
|---|---|---|
| Repository | `localsend/localsend`, không phải fork, không archived, nhánh `main` | Verified (GitHub API) |
| Bản phát hành | v1.19.1, 2026-12-12 | Verified |
| Commit đã đọc | `e81861cbb444a423a86262b2731c917ba7ed2eaf`, GitHub báo chữ ký hợp lệ | Verified |
| Giấy phép | Apache-2.0 | Verified |
| Submodule | Một: Flutter SDK | Verified |

## Advisory đã công bố

Tất cả đã được sửa trước hoặc trong v1.19.1. Cột cuối là cách Packet Link tránh cùng loại lỗi.

| Advisory | Lỗi | Mức | Sửa ở | Packet Link |
|---|---|---|---|---|
| GHSA-f7jp-p6j4-3522, CVE-2025-27142 | Path traversal khi nhận file, dẫn tới RCE | High | 1.17.0 | Tên từ điện thoại chỉ còn một thành phần đã làm sạch; đích được mở và khóa bằng handle; không bao giờ ghi đè |
| GHSA-7f73-vp29-vq5m, CVE-2025-49129 | DLL hijacking trên Windows | Medium | 1.16.0 | Không nạp DLL theo tên tương đối trong mã ứng dụng. Bộ cài NSIS vẫn là rủi ro chung nếu chạy từ thư mục có DLL lạ |
| GHSA-424h-5f6m-x63f, CVE-2025-54792 | MitM qua UDP discovery | Critical | 1.18.0 | Không có discovery; khóa đi qua mã QR |
| GHSA-34v6-52hh-x4r4, CVE-2026-25154 | Stored XSS qua tên file ở Web Share | Medium | 1.18.0 | React text node, ESLint cấm `innerHTML`, CSP không có `unsafe-inline`; có E2E |
| GHSA-g8j5-p8c8-3chp, CVE-2026-155347 | Chèn lệnh qua tên file ở "Show in folder" (Linux) | High | 1.19.0 | Chỉ mở thư mục nhận bằng `explorer.exe` với đường dẫn tuyệt đối, không qua shell, không dùng tên file |
| GHSA-53x4-9v7p-v8cg, CVE-2026-155344 | Escape injection vào terminal của CLI | Medium | 1.19.0 | Không có CLI |
| GHSA-hxmj-fjxh-v795, CVE-2026-155380 | Web share làm mất xác thực peer | High | 1.19.0 | Một đường xác thực cho cả hai chiều, không có chế độ bỏ qua |
| GHSA-w25f-p33v-mqf4, CVE-2026-155381 | Tin `X-Forwarded-For` | Medium | 1.19.1 | Chỉ dùng địa chỉ peer của socket |
| GHSA-8873-jx33-49rq, CVE-2026-155345 | JSON body không giới hạn | Medium | 1.19.1 | Đếm byte thật, tối đa 1 MiB metadata và một khối dữ liệu |
| GHSA-g5c4-q232-hhq8, CVE-2026-155346 | Danh tính TLS của thiết bị yêu thích | Medium | 1.19.1 | Không có thiết bị tin cậy lâu dài |

## Nhận xét về luồng web

| Quan sát ở commit trên | Phân loại |
|---|---|
| Server nghe trên wildcard IPv4 và IPv6 | Reviewed statically. Potential risk nếu máy có nhiều mạng |
| Phiên web gắn với IP client; `sessionId`, `token`, PIN nằm trong query string | Reviewed statically. Potential risk: query có thể lọt vào log hoặc history |
| PIN tùy chọn, 3 lần thử mỗi IP | Reviewed statically |
| Trang tải về dựng HTML bằng `innerHTML` có hàm escape | Reviewed statically. Đúng hiện tại nhưng dễ hỏng khi sửa, và từng có CVE cùng loại |
| Chứng chỉ tự ký RSA-2048, không SAN, nên Safari cảnh báo | Reviewed statically |
| Giới hạn 64 kết nối, 8 mỗi IP; JSON 64 KiB và 64 MiB | Reviewed statically |
| Repository có WebRTC và signaling server, in-app purchase | Reviewed statically, không áp dụng |
| DLL MSVC đi kèm trong thư mục đóng gói; script PowerShell/bash đóng gói | Requires further review. Chưa đối chiếu hash |
| `cli/build.rs` chỉ gắn thông tin phiên bản | Reviewed statically |
| Phần lớn mã Dart, script cargokit, chi tiết CI, toàn bộ `Cargo.lock`, bản nhị phân đã phát hành | **Not reviewed** |

## Tái sử dụng

Không chép mã, không dùng thương hiệu, không thêm LocalSend làm dependency. Chỉ học ý tưởng kiến trúc và các lỗi đã công bố.
