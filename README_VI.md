# Packet Link

Gửi file, ảnh, video và văn bản hai chiều giữa PC Windows và iPhone trong cùng mạng LAN. iPhone không cần cài gì, không cần tài khoản, không cần Internet.

## Cần có

- Windows 10 hoặc 11 x64, có WebView2 Runtime. Windows 11 có sẵn. Ứng dụng không tự tải WebView2.
- iPhone dùng Safari iOS 18 trở lên, cùng mạng với PC.
- Mạng trên PC đang để **Riêng tư (Private)**.

## Dùng

1. Mở `PacketLink.exe`, bấm **Bắt đầu chia sẻ**.
2. Dùng Camera của iPhone quét mã QR.
3. So mã 6 số ở hai máy. Giống nhau thì bấm **Cho phép** trên PC.
4. Gửi bao nhiêu lượt tùy ý, cả hai chiều, không phải quét lại. Bên nhận bấm **Nhận** cho từng lượt.
5. Xong thì bấm **Dừng chia sẻ**. Cổng đóng lại ngay.

Trên PC có thể kéo thả, dán ảnh bằng Ctrl+V, hoặc bật "Gửi tới" trong Cài đặt. Trên iPhone, giữ Safari mở và màn hình sáng khi đang truyền.

## Khi không kết nối được

| Hiện tượng | Cách xử lý |
|---|---|
| "Không có mạng nào dùng được" | Mở danh sách bộ điều hợp bị từ chối để xem lý do. Nếu đây đúng là mạng riêng của bạn, bạn hoặc IT có thể đổi hồ sơ mạng sang Private trong Cài đặt Windows |
| Safari không mở được trang | Thường do Firewall, hoặc Wi-Fi cách ly thiết bị |
| Windows hỏi về Firewall | Chỉ chọn mạng Riêng tư, và chỉ khi quy định công ty cho phép |
| PC và iPhone cùng Wi-Fi mà không thấy nhau | Wi-Fi khách hoặc công ty thường bật client isolation, hoặc đặt hai máy ở hai VLAN. Ứng dụng không vượt qua giới hạn này; hãy hỏi IT |
| Phiên tự kết thúc | Mạng đổi, PC ngủ, 30 phút không dùng, hoặc đủ 8 giờ |
| File lớn không tải được trên iPhone | Kết nối nhanh giới hạn 512 MiB mỗi file. Dùng HTTPS |

### Rule Firewall hẹp, chỉ khi bạn được phép

Ứng dụng không tự thêm rule. Người có quyền quản trị có thể thêm rule chỉ cho đúng chương trình, cổng, địa chỉ và subnet. Thay các giá trị ví dụ:

```powershell
New-NetFirewallRule -DisplayName "Packet Link (LAN)" -Direction Inbound -Action Allow -Program "C:\Duong\Dan\PacketLink.exe" -Protocol TCP -LocalPort 8686 -LocalAddress 192.168.1.10 -RemoteAddress 192.168.1.0/24 -Profile Private
```

Gỡ rule đó:

```powershell
Remove-NetFirewallRule -DisplayName "Packet Link (LAN)"
```

## Chế độ HTTPS

Cần một chứng chỉ PEM và khóa riêng mà iPhone **đã** tin cậy, ví dụ do IT công ty cấp. Chứng chỉ phải ghi địa chỉ IP của PC, hoặc một tên nội bộ trỏ tới địa chỉ đó. Chọn hai file trong Cài đặt. Packet Link không tạo và không cài chứng chỉ. Giữ khóa riêng ở nơi chỉ bạn đọc được.

## Gỡ

- **Bản cài:** Cài đặt Windows → Ứng dụng → Packet Link → Gỡ cài đặt.
- **Bản portable:** tắt "Gửi tới" và "Khởi động cùng Windows" trong Cài đặt, bấm Thoát, rồi xóa EXE.
- Cấu hình và log nằm ở `%LOCALAPPDATA%\local.packetlink.desktop`, có thể xóa. File đã nhận vẫn được giữ.

Đọc thêm: [Bảo mật](SECURITY.md) và `docs/` trong mã nguồn.
