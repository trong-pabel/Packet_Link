# API nội bộ trong LAN

Dành cho trang đi kèm, không phải API công khai. Trước mọi route, server kiểm tra: bộ điều hợp còn hợp lệ, peer nằm trực tiếp trên cùng LAN, `Host` khớp chính xác, và `Origin` khớp chính xác với mọi request không phải GET/HEAD và với WebSocket. Không có CORS.

"Niêm phong" nghĩa là body được mã hóa và xác thực bằng khóa của giai đoạn đó. Khóa sai, phát lại hoặc hết phiên đều bị từ chối.

| Endpoint | Ai | Quyền | Trạng thái cần có |
|---|---|---|---|
| `GET /`, `/app.js`, `/worker.js`, `/app.css`, `/icon.*` | Máy trong cùng LAN | Không, chỉ là giao diện | Đang chia sẻ |
| `POST /api/v1/pair/exchange` | Người đã quét QR | Khóa QR | QR còn hạn, chưa dùng |
| `POST /api/v1/pair/status` | Như trên | Khóa QR và mã request | Đang chờ duyệt |
| `POST /api/v1/pair/claim` | Như trên | Khóa QR và mã request | PC đã duyệt, đúng một lần |
| `POST /api/v1/rpc` | iPhone đã ghép | Khóa phiên | Có phiên |
| `POST /api/v1/transfers/{id}/files/{file}/chunks/{n}` | iPhone | Khóa phiên | PC đã chấp nhận; `n` là khối kế tiếp |
| `POST /api/v1/transfers/{id}/files/{file}/read/{n}` | iPhone | Khóa phiên | iPhone đã chấp nhận lượt do PC gửi |
| `GET, HEAD /api/v1/transfers/{id}/files/{file}/download` | iPhone | Cookie phiên, **chỉ HTTPS** | Như trên, hỗ trợ một Range |
| `GET /api/v1/ws` | iPhone | Thông điệp đầu niêm phong bằng khóa phiên | Có phiên |

## Lệnh RPC (`op`)

| Lệnh | Tác dụng |
|---|---|
| `offer`, `offer_text` | Đề nghị gửi. Chưa truyền nội dung |
| `put_text`, `complete`, `offset`, `restart` | Gửi văn bản; hoàn tất, hỏi vị trí, làm lại một file |
| `accept`, `reject`, `get_text`, `received`, `zip` | Trả lời và nhận lượt từ PC |
| `cancel`, `cancel_file`, `pause`, `disconnect` | Điều khiển |

Giới hạn: 20 GiB mỗi file, 50 GiB và 500 file mỗi lô, 5 đề nghị chờ, metadata 1 MiB, văn bản 64 KiB, 48 kết nối (16 mỗi IP).

Mã lỗi: `{"error": "<mã>"}`; danh sách có dịch nằm trong `ui/src/shared/i18n.ts` với tiền tố `e_`.

## Lệnh IPC của cửa sổ PC

Danh sách đóng trong `src-tauri/build.rs` và `src-tauri/capabilities/main.json`. Chỉ cửa sổ `main` với trang đi kèm được gọi. Giao diện không truyền được đường dẫn: file, thư mục và chứng chỉ chỉ đến từ hộp thoại Windows, kéo thả hoặc Gửi tới.
