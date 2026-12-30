# Build trên Windows

Cần: Rust stable (MSVC), Visual Studio Build Tools (C++ và Windows SDK), Node 24+, `cargo install tauri-cli --locked`. Không cần quyền quản trị.

```powershell
powershell -ExecutionPolicy Bypass -File scripts\build.ps1
```

`-ExecutionPolicy Bypass` chỉ áp dụng cho tiến trình đó. Script cài gói npm với `--ignore-scripts`, chạy kiểm tra và test, build, rồi chép kết quả vào `dist\` cùng `SHA256SUMS.txt`. Lần đầu, Tauri CLI tải NSIS từ GitHub của dự án Tauri và kiểm tra hash.

- Thư mục build nằm ở `D:/BuildCache/PacketLink/target`, khai báo trong `.cargo/config.toml`. Máy khác thì sửa hoặc xóa dòng đó.
- Giao diện phải được build **trước** Rust vì trang cho iPhone được nhúng bằng `include_bytes!`.

| Việc | Lệnh |
|---|---|
| Test Rust | `cargo test --workspace` |
| Test giao diện | `npm test` |
| E2E (WebKit và Edge, chỉ loopback) | `npx playwright install webkit`, `cargo build --release -p packetlink-core --examples`, `npm run e2e` |
| Lint | `npm run lint`, `cargo clippy --workspace --all-targets -- -D warnings` |
| Dependency | `cargo audit`, `cargo deny --all-features check`, `npm audit` |
| Benchmark | `cargo run --release -p packetlink-core --example bench -- 1024` |

E2E tìm host tại `D:/BuildCache/PacketLink/target/release/examples/e2e_host.exe`; đổi bằng biến `PACKETLINK_E2E_HOST`.

Bản build **chưa ký số**. Windows có thể hiện cảnh báo SmartScreen. Không tắt SmartScreen; hãy đối chiếu SHA-256 và theo quy định của công ty.
