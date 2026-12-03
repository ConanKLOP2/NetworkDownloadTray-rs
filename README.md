# NetworkDownloadTray-rs

Bản viết lại bằng Rust (`windows-sys`, không runtime) của `NetworkDownloadTray` (WPF/.NET): hiện **tốc độ tải xuống (Mbps)**
dưới dạng chữ số pixel trong khay hệ thống, lấy mẫu mỗi giây. Chỉ chạy trên Windows.

## Tính năng
- Icon khay (`Shell_NotifyIconW`) hiện tối đa 4 ký tự, kẹp ở 9999; `...` là đang đo, `-` là không có adapter. Tooltip và cửa sổ hiện giá trị đầy đủ.
- Cửa sổ chẩn đoán (Win32 thuần): badge LIVE/OFFLINE/STARTING, tốc độ lớn, danh sách adapter 9 cột (Included, Name, Mode, Type, Status, Description, Received bytes, Reason, Adapter ID), lọc All/Included/Excluded, sắp xếp theo cột, Refresh, Copy selected.
- Chuột phải trên một dòng: Include / Exclude / Automatic. Lựa chọn lưu vào `settings.json` và có hiệu lực ngay (một tick "Measuring", không có đỉnh giả).
- Menu khay: Open (mặc định) và Exit; nhấp đúp mở cửa sổ. Nút X và Esc ẩn cửa sổ về khay (cửa sổ bị hủy hẳn để trả bộ nhớ). Chạy lần hai thì mở cửa sổ của instance đang chạy.
- Khóa/ngắt phiên thì dừng lấy mẫu; mở khóa thì chạy lại và đo lại từ đầu. Ngủ/dậy chỉ đặt lại mốc đo, không dừng timer.
- Icon được dựng lại khi kích thước icon khay đổi (`WM_DISPLAYCHANGE`, `WM_DPICHANGED`, `WM_SETTINGCHANGE`) và khi Explorer khởi động lại (`TaskbarCreated`).
- Cờ ẩn `--log <file>`: mỗi tick ghi một dòng (thời gian, số adapter, Mbps, chữ hiển thị).

## Cài đặt
- File: `%AppData%\NetworkDownloadTray\settings.json`, cùng định dạng với app .NET (đọc/ghi qua lại được):
  `AdapterOverrides` (`{ "{GUID}": true|false }`), `AutoStartWithWindows`, `StartMinimizedToTray`, `ShowDiagnostics` (mặc định `true`).
- File hỏng được sao sang `settings.json.corrupt` rồi dùng mặc định. Ghi qua file tạm rồi đổi tên.
- Tự khởi động cùng Windows: giá trị `NetworkDownloadTray` trong `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, nội dung là đường dẫn exe có dấu nháy (không có tham số). Bật từ ô "Start with Windows" trong cửa sổ.
- Thu nhỏ khi khởi động: ô "Start minimized to tray".

## Cách đọc số liệu
- `GetIfTable2` (offset `MIB_IF_ROW2` cố định) rồi lọc adapter như `AdapterFilter` của .NET: phải Up, loại interface Ethernet/Wi-Fi, bỏ adapter ảo/filter theo từ khóa, trừ khi người dùng ép Include/Exclude.
- Đường nhanh: chỉ hỏi các adapter được tính bằng `GetIfEntry2` (theo Luid, kiểm lại GUID), đọc cả bảng mỗi 5 s, khi có thay đổi interface IP (`NotifyIpInterfaceChange`, callback chỉ tăng một biến atomic), khi đổi override/đặt lại mốc, khi có bất thường (lỗi, không còn Up, bộ đếm đi lùi, lệch GUID) hoặc khi có hơn 8 adapter được tính.
- Mỗi tick ở đường nhanh không cấp phát heap (có test đếm cấp phát).

## Build và test
```powershell
$env:RUSTUP_TOOLCHAIN = 'stable'   # máy này chưa đặt toolchain mặc định cho rustup
cargo fmt --check
cargo clippy --release --all-targets -- -D warnings
cargo test
cargo build --release
```
Profile release: `opt-level = "z"`, LTO, `panic = "abort"`, `strip`. Kết quả một file, không cần cài Visual C++ Redistributable (~251 KB; chỉ dùng UCRT có sẵn trong Windows 10/11).

Gia cố exe (`.cargo/config.toml`, `build.rs`; `tests/hardening.rs` kiểm lại trên file exe): vcruntime liên kết tĩnh, Control Flow Guard, CET, import tĩnh chỉ nạp từ System32 (`/DEPENDENTLOADFLAG:0x800`), `wtsapi32` nạp trễ sau `SetDefaultDllDirectories` để DLL đặt cạnh exe (kể cả `SspiCli`) không được nạp. Biến môi trường `RUSTFLAGS` ghi đè rustflags trong config, nên đừng đặt nó khi build bản phát hành.
CI (`.github/workflows/ci.yml`) chạy fmt, clippy, test và build trên `windows-latest`.

## Số đo (đo trên bản prototype chỉ có tray, 2026-11-29; chưa đo lại với bản đầy đủ)
Windows 11, 1 adapter được tính, mạng gần như rảnh. Đo song song 140 s; .NET là bản Release của nhánh `perf/round3-window-memory` (khởi động thu nhỏ, đã trim bộ nhớ), chạy từ bản sao có mutex/settings riêng.

| | Rust prototype (opt-z) | .NET Release (tray-only) |
|---|---|---|
| Working set sau 20 s / 140 s | 9,3 / 9,3 MB | 18,8 / 24,4 MB |
| Private bytes sau 20 s / 140 s | 1,6 / 1,5 MB | 19,2 / 16,0 MB |
| Thread / handle | 1 / 133 | 9 / 392 |
| CPU (cửa sổ 120 s) | 0,65 ms/s | 4,04 ms/s |
| Phân phối | 1 file ~140 KB | cần .NET Desktop Runtime (hoặc self-contained ~130–150 MB) |

Lưu ý: CPU bị lượng tử hóa theo tick ~15,6 ms (±0,13 ms/s trên 120 s); bản .NET còn trong giai đoạn JIT/tiering; chưa kiểm tra tải cao.

Bản đầy đủ hiện tại (cửa sổ, settings, đường nhanh; 2026-12-02, khởi động thu nhỏ, 2 lần đo 140 s, cửa sổ chưa từng mở): working set ~11 MB, private bytes ~2 MB, 5–6 thread, 174–180 handle, file ~228 KB (trước khi gia cố exe). CPU đo lại ngày 2026-12-03 bằng `QueryProcessCycleTime` (quy đổi theo xung danh định) trên bản đã cài: trung bình khoảng 0,44 ms/s qua ~23 giờ chạy, một cửa sổ 60 s là 0,6 ms/s; số 0,13–0,26 ms/s ghi trước đây quá thấp vì `TotalProcessorTime` bị lượng tử hóa. So bản trước và sau khi gia cố (chạy song song, 3 cửa sổ 60 s): CPU như nhau (khoảng 1,1 ms/s cả hai lúc mới khởi động trên máy đang bận), private bytes ~1,9–2,0 MB, working set 11,1 → 11,5 MB. Lần đo 2026-12-02 không so lại với .NET được (có một bản .NET khác đang giữ mutex nên bản .NET đo không chạy đúng), nên cột .NET ở trên vẫn là số cũ.

`tools/measure-vs-dotnet.ps1 -RustExe <exe Rust> -DotnetExe <exe .NET>` là script đo đã dùng (bản .NET cần mutex/settings riêng nếu đã có một bản đang chạy).

## Ghi chú triển khai (bất biến lấy từ AGENTS.md của app .NET)
- **ID adapter** là chuỗi `{GUID}` viết hoa có ngoặc (`NetworkInterface.Id` bên .NET), là khóa lưu của override. So khớp hàng native bằng GUID đã parse, không so chuỗi.
- **Bố cục native:** `MIB_IF_TABLE2` hàng bắt đầu ở offset 8, bước 1352; `MIB_IF_ROW2`: Luid @0, InterfaceGuid @12, Alias @28, Description @542, Type @1128, OperStatus @1156, InOctets @1208. Luôn `FreeMibTable`.
- **Nội dung icon:** tối đa 4 ký tự, kẹp 9999; 1–3 chữ số dùng glyph 5×7, 4 chữ số dùng 3×7; `...` đang đo, `-` không có. Không Gbps, không upload.
- **Sở hữu icon:** chỉ hủy `HICON` cũ sau khi shell đã nhận icon mới; lỗi `NIM_MODIFY`/`NIM_ADD` thì thử lại ở tick sau, không ghi nhớ như đã hiển thị.
- **Lấy mẫu:** chu kỳ 1 s. Khóa/ngắt phiên dừng timer, mở khóa chạy lại và đặt lại mốc. **Ngủ chỉ đặt lại mốc, không bao giờ dừng timer** (không chắc nhận được thông báo dậy tự động). Sau mọi lần đặt lại/đổi override không được có đỉnh tốc độ, một tick "Measuring" là bình thường. Đọc mẫu chạy đồng bộ trên luồng UI nên không có kết quả dở dang cần bỏ.
- **Đường nhanh:** adapter không được tính hoặc adapter mới Up có thể chậm tới 5 s. Adapter mới vào tập "nóng" chỉ xuất hiện trong lần đọc cả bảng, nên counter của nó luôn bắt đầu bằng một mốc mới (không lấy counter cũ làm mốc).
- **Luồng:** mọi đối tượng UI chỉ chạm trên luồng cửa sổ. Không giữ `&mut` tới state toàn cục qua lệnh có thể vào lại wndproc (`TrackPopupMenu`, `DialogBox`, `SendMessage`, `CreateWindow`, `ShowWindow`...). Callback `NotifyIpInterfaceChange` chỉ được tăng biến atomic.
- **Vòng đời:** X và Esc ẩn về khay, Exit mới thoát. Cửa sổ chính có thể chưa tồn tại (khởi động thu nhỏ); mọi chỗ gọi đi qua `window::show()`.
- **Không đổi** nếu chưa có số đo mới: chu kỳ 1 s, và việc không trim/gọi GC từ tick 1 s.

Giấy phép: All Rights Reserved (xem `LICENSE`), giống repo .NET.
