# AGENTS.md

App khay Windows viết bằng Rust (`windows-sys`). Tính năng và các bất biến khi triển khai: xem `README.md`.

## Build và test
```powershell
cargo fmt --check
cargo clippy --release --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
```
- Nếu rustup chưa có toolchain mặc định: `$env:RUSTUP_TOOLCHAIN = 'stable'`.
- Không đặt `RUSTFLAGS` khi build bản phát hành: nó ghi đè cấu hình gia cố trong `.cargo/config.toml`.
- Một số test ghi khóa tạm dưới `HKCU\Software\NetworkDownloadTray.Tests` (tự xóa) và đọc giá trị Run thật. Test không được ghi vào settings, giá trị Run hay log thật của app.

## Review giao diện
1. **Mỗi chế độ hiển thị phải có cảnh test:** tối, sáng, High Contrast, bố cục đầy đủ và thu gọn, bật và tắt diagnostics, không có adapter.
   - Hiện có: hình học đầy đủ/thu gọn, có và không có khung (`layout.rs`).
   - Chưa có: đường vẽ tối (`skin.rs`), High Contrast, tắt diagnostics.
2. **Kiểm ở nhiều bề rộng,** gồm cỡ hẹp và trung gian.
   - Hiện có: `controls_stay_visible_and_apart_at_every_size` quét rộng 600–2560, cao 410–1440, DPI 96/120/144/168/192.
3. **Kiểm bằng hình học;** có control trong cây giao diện chưa có nghĩa là nhìn thấy được.
   - Hiện có: test quét ở trên và `fixed_texts_fit_their_controls` (chữ cố định đo bằng font thật).
   - Ngoại lệ đã biết: ở 175% và bề rộng tối thiểu, dòng hướng dẫn cao hơn ô 1 px.
   - Chưa có: tiêu đề cột, cột nằm trong vùng nhìn thấy khi cửa sổ hẹp, mô tả adapter, đường dẫn exe.
4. **Dữ liệu thử phải có trường hợp xấu:** tên và mô tả rất dài, Unicode, hàng trăm adapter, số lớn, mọi ngôn ngữ giao diện (hiện chỉ có tiếng Anh).
   - Hiện có: số lớn trong test đo chữ; mô tả dài trong tooltip khay.
   - Chưa có: cửa sổ với tên dài hoặc hàng trăm dòng.
5. **Thay đổi giao diện phải render ra ảnh và mở xem** trước khi báo xong.
   - Chưa có công cụ render trong repo; phải chạy app và xem trên máy.
6. **Báo cáo review ghi rõ cảnh, kích thước, DPI và chế độ chưa kiểm.**
