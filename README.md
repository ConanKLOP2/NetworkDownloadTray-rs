# NetworkDownloadTray-rs (prototype)

Bản thử **chỉ có tray** của `NetworkDownloadTray` (WPF/.NET) viết bằng Rust + `windows-sys`, để so số đo bộ nhớ/CPU/kích thước.
Không phải bản thay thế: không có cửa sổ chẩn đoán, settings, tự khởi động cùng Windows hay override adapter.

## Có gì
- Cửa sổ ẩn + icon khay (`Shell_NotifyIconW`), đăng ký lại khi `TaskbarCreated`, menu chuột phải chỉ có `Exit`, một instance (mutex).
- Mỗi giây `GetIfTable2` (cùng offset `MIB_IF_ROW2` với app .NET), lọc adapter như `AdapterFilter`, tính Mbps như `AdapterCounterTracker`.
- Icon số pixel 5×7 / 3×7 như `TrayIconRenderer`, dựng HICON từ DIB trong bộ nhớ; chỉ dựng lại khi chữ đổi.
- Cờ ẩn `--log <file>`: mỗi tick ghi một dòng (thời gian, số adapter, Mbps, chữ hiển thị).
- Không có fast path `GetIfEntry2` như app .NET: mỗi tick luôn đọc cả bảng.

## Build
```powershell
$env:RUSTUP_TOOLCHAIN = 'stable'   # máy này chưa đặt toolchain mặc định cho rustup
cargo build --release
```
Profile release: `opt-level = "z"`, LTO, `panic = "abort"`, `strip`. Kết quả ~140 KB, một file, không cần runtime.

## Số đo (2026-11-29, Windows 11, 1 adapter được tính, mạng gần như rảnh)
Đo song song 140 s; .NET là bản Release của nhánh `perf/round3-window-memory` (khởi động thu nhỏ, đã trim bộ nhớ), chạy từ bản sao có mutex/settings riêng.

| | Rust (opt-z) | .NET Release (tray-only) |
|---|---|---|
| Working set sau 20 s / 140 s | 9,3 / 9,3 MB | 18,8 / 24,4 MB |
| Private bytes sau 20 s / 140 s | 1,6 / 1,5 MB | 19,2 / 16,0 MB |
| Thread / handle | 1 / 133 | 9 / 392 |
| CPU (cửa sổ 120 s) | 0,65 ms/s | 4,04 ms/s |
| Phân phối | 1 file ~140 KB | cần .NET Desktop Runtime (hoặc self-contained ~130–150 MB) |

Lưu ý khi đọc: CPU bị lượng tử hóa theo tick ~15,6 ms (±0,13 ms/s trên 120 s) và bản .NET còn trong giai đoạn JIT/tiering nên số CPU .NET có thể giảm khi chạy lâu hơn; chưa kiểm tra tải cao; chưa kiểm tra bằng mắt icon, menu `Exit`, `TaskbarCreated`, `DestroyWindow`/`NIM_DELETE`.

`tools/measure-vs-dotnet.ps1 -RustExe <exe Rust> -DotnetExe <exe .NET>` là script đo đã dùng (bản .NET cần mutex/settings riêng nếu đã có một bản đang chạy).

Giấy phép: All Rights Reserved (xem `LICENSE`), giống repo .NET.
