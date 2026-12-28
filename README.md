# NetworkDownloadTray-rs

Bản viết lại bằng Rust (`windows-sys`, không runtime) của `NetworkDownloadTray` (WPF/.NET): hiện **tốc độ tải xuống (Mbps)**
dưới dạng chữ số pixel trong khay hệ thống, lấy mẫu mỗi giây. Chỉ chạy trên Windows.

## Tính năng
- Icon khay (`Shell_NotifyIconW`) hiện tối đa 4 ký tự, kẹp ở 9999; `...` là đang đo, `-` là không có adapter. Tooltip và cửa sổ hiện giá trị đầy đủ; dòng thứ hai của tooltip là mô tả (Description) của adapter được tính (hoặc `N included adapters`, `No included adapter`, `Network statistics unavailable`), cắt cho vừa 127 đơn vị UTF-16.
- Màu chữ số theo theme của taskbar: vàng `#FFD237` trên nền tối (mặc định), hổ phách đậm `#7A5200` khi `HKCU\...\Themes\Personalize\SystemUsesLightTheme` là DWORD 1 (chỉ đọc). Đọc lại khi có `WM_SETTINGCHANGE`, `WM_THEMECHANGED`, `TaskbarCreated`, không đọc trong tick 1 s; đổi theme thì dựng lại icon ngay, kể cả khi đang tạm dừng lấy mẫu. Chưa xử lý riêng High Contrast.
- Cửa sổ chẩn đoán (Win32 thuần): badge LIVE/NO ADAPTER/OFFLINE/STARTING, tốc độ lớn, danh sách adapter 9 cột (thứ tự hiển thị: Included, Name, Mode, Type, Status, Description, Reason, Received bytes, Adapter ID), lọc All/Included/Excluded, sắp xếp theo cột (có mũi tên trên header), Refresh, Copy selected. Badge, tốc độ, dòng mô tả adapter và số adapter được tính đổi ngay trong tick; khi không có adapter được tính, cửa sổ ghi cách Include lại (đang lọc Included thì danh sách trống, nên hướng dẫn là chọn All adapters trước).
- Cột Name, Description, Reason giãn để lấp bề rộng danh sách. Cột bạn tự kéo giữ độ rộng đó (quy đổi theo DPI); Ctrl + dấu cộng trên bàn phím số tự co mọi cột theo nội dung và các độ rộng đó cũng được giữ. Bộ lọc, cột sắp xếp và độ rộng đã kéo được giữ khi ẩn rồi mở lại cửa sổ trong cùng một lần chạy (không ghi vào `settings.json`).
- Kích thước mở đầu tính theo DPI của cửa sổ và nằm trong vùng làm việc (không bị taskbar che). Màn hình thấp (ví dụ 1080p ở 175–200%) thì bố cục thu gọn (ẩn phụ đề, chú thích; khối tốc độ nhỏ lại) để danh sách không co mất.
- Theme cửa sổ theo Windows (`AppsUseLightTheme`, chỉ đọc): chế độ tối dùng bảng màu gần app .NET, đổi theme thì cập nhật ngay; chế độ sáng và High Contrast dùng giao diện gốc với màu hệ thống. Ở chế độ tối, menu chuột phải, menu khay và hộp thoại lỗi cũng tối; viền 1 px của danh sách lọc đang xổ do Windows vẽ. Windows không có API chính thức cho menu tối nên app gọi hai hàm không công bố của `uxtheme.dll` (ordinal 135, 136), chỉ trên build 18362 (Windows 10 1903) trở lên, khi ở chế độ tối và thêm một lần để trả menu về sáng nếu trước đó đã dùng chế độ tối; bản Windows nào không có thì menu giữ màu sáng.
- Bàn phím: mở cửa sổ thì focus ở danh sách (khi tắt diagnostics thì ở ô "Start with Windows"); Alt+Tab đi rồi về giữ nguyên control đang focus. Phím tắt: Alt+F (bộ lọc), Alt+R (Refresh), Alt+C (Copy selected), Alt+A (danh sách), Alt+W (Start with Windows), Alt+M (Start minimized), Alt+D (diagnostics), Alt+T (Minimize to Tray), Alt+X (Exit). Bộ lọc và danh sách có tên cho trình đọc màn hình; làm mới danh sách không đọc lại dòng đang chọn.
- Chuột phải trên một dòng (hoặc Shift+F10 / phím Menu, menu mở tại dòng đang chọn): Include / Exclude / Automatic. Lựa chọn lưu vào `settings.json` và có hiệu lực ngay (một tick "Measuring", không có đỉnh giả).
- Menu khay: Open (mặc định) và Exit; nhấp đúp hoặc Enter/Space trên icon (bàn phím) mở cửa sổ. Menu hiện tại vị trí neo do shell cung cấp (`NOTIFYICON_VERSION_4`), nên mở bằng bàn phím thì menu nằm cạnh icon chứ không theo con trỏ chuột. Nút X và Esc ẩn cửa sổ về khay (cửa sổ bị hủy hẳn để trả bộ nhớ; nếu icon khay chưa đăng ký được thì cửa sổ vẫn mở và hiện thông báo "Tray is unavailable"); nếu danh sách lọc đang xổ thì Esc đóng nó trước. Chạy lần hai thì mở cửa sổ của instance đang chạy.
- Khóa/ngắt phiên thì dừng lấy mẫu; mở khóa thì chạy lại và đo lại từ đầu. Ngủ/dậy chỉ đặt lại mốc đo, không dừng timer.
- Ngay khi khởi động app lấy mẫu đầu tiên rồi mới mở cửa sổ, nên cửa sổ hiện "Measuring..." thay vì "OFFLINE" khi chưa đo.
- Lỗi (settings hỏng hoặc không đọc/ghi được, khay từ chối icon, đọc thống kê mạng, tự khởi động) được ghi vào `%LocalAppData%\NetworkDownloadTray\app.log` (dòng có nhãn `[rust]`, dùng chung file với app .NET; mỗi loại lỗi tối đa một dòng mỗi 5 s; quá 256 KB thì đổi thành `app.log.previous`). Dòng trạng thái cuối cửa sổ báo khay đã sẵn sàng hay còn đang chờ (cập nhật theo tick khi trạng thái đổi) và báo khi settings hỏng hoặc không đọc được.
- Icon được dựng lại khi kích thước icon khay đổi (`WM_DISPLAYCHANGE`, `WM_DPICHANGED`, `WM_SETTINGCHANGE`) và khi Explorer khởi động lại (`TaskbarCreated`).
- Cờ ẩn `--log <file>`: mỗi tick ghi một dòng (thời gian, số adapter, Mbps, chữ hiển thị).

## Cài đặt
- File: `%AppData%\NetworkDownloadTray\settings.json`, cùng định dạng với app .NET (đọc/ghi qua lại được):
  `AdapterOverrides` (`{ "{GUID}": true|false }`), `AutoStartWithWindows`, `StartMinimizedToTray`, `ShowDiagnostics` (mặc định `true`).
- File hỏng được sao sang `settings.json.corrupt` rồi dùng mặc định; nếu không sao lưu được thì không ghi đè file đó cho đến lần mở sau. Ghi qua file tạm rồi đổi tên.
- Tự khởi động cùng Windows: giá trị `NetworkDownloadTray` trong `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, nội dung là đường dẫn exe có dấu nháy (không có tham số). Bật từ ô "Start with Windows" trong cửa sổ.
- **Chạy song song với app .NET:** hai app dùng chung `settings.json` và cùng một giá trị Run `NetworkDownloadTray`, nên chỉ một bản được đăng ký khởi động cùng Windows. Ô "Start with Windows" chỉ được tích khi giá trị Run trỏ đúng exe đang chạy; nếu trỏ bản khác thì cửa sổ ghi `Registered for another copy`, và tích vào ô sẽ thay đăng ký đó bằng bản này.
- Thu nhỏ khi khởi động: ô "Start minimized to tray".

## Cách đọc số liệu
- `GetIfTable2` (offset `MIB_IF_ROW2` cố định) rồi lọc adapter như `AdapterFilter` của .NET: phải Up, loại interface Ethernet/Wi-Fi, bỏ adapter ảo/filter theo từ khóa, trừ khi người dùng ép Include/Exclude.
- Đường nhanh: chỉ hỏi các adapter được tính bằng `GetIfEntry2` (theo Luid, kiểm lại GUID), đọc cả bảng mỗi 5 s, khi có thay đổi interface IP (`NotifyIpInterfaceChange`, callback chỉ tăng một biến atomic), khi đổi override/đặt lại mốc, khi có bất thường (lỗi, không còn Up, bộ đếm đi lùi, lệch GUID) hoặc khi số adapter được tính không nằm trong khoảng 1 đến 8 (0 hoặc hơn 8 thì mỗi tick đọc cả bảng).
- Mỗi tick ở đường nhanh không cấp phát heap (có test đếm cấp phát).

## Build và test
```powershell
$env:RUSTUP_TOOLCHAIN = 'stable'   # cần khi rustup chưa đặt toolchain mặc định
cargo fmt --check
cargo clippy --release --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
```
Profile release: `opt-level = "z"`, LTO, `panic = "abort"`, `strip`. Kết quả một file, không cần cài Visual C++ Redistributable (~284 KB; chỉ dùng UCRT có sẵn trong Windows 10/11).

Gia cố exe (`.cargo/config.toml`, `build.rs`; `tests/hardening.rs` kiểm lại trên file exe): vcruntime liên kết tĩnh, Control Flow Guard, CET, import tĩnh chỉ nạp từ System32 (`/DEPENDENTLOADFLAG:0x800`), `wtsapi32`, `dwmapi` và `uxtheme` nạp trễ sau `SetDefaultDllDirectories` để DLL đặt cạnh exe (kể cả `SspiCli`) không được nạp. Biến môi trường `RUSTFLAGS` ghi đè rustflags trong config, nên đừng đặt nó khi build bản phát hành.
CI (`.github/workflows/ci.yml`) chạy fmt, clippy, test và build trên `windows-latest`; thay đổi chỉ gồm file `*.md`, `LICENSE`, `.gitignore` hoặc `tools/` thì job build được bỏ qua.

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

Bản đầy đủ hiện tại (cửa sổ, settings, đường nhanh; 2026-12-02, khởi động thu nhỏ, 2 lần đo 140 s, cửa sổ chưa từng mở, **trước khi có trim working set một lần**, số mới ở mục dưới): working set ~11 MB, private bytes ~2 MB, 5–6 thread, 174–180 handle, file ~228 KB (trước khi gia cố exe). CPU đo lại ngày 2026-12-03 bằng `QueryProcessCycleTime` (quy đổi theo xung danh định) trên bản đã cài: trung bình khoảng 0,44 ms/s qua ~23 giờ chạy, một cửa sổ 60 s là 0,6 ms/s; số 0,13–0,26 ms/s ghi trước đây quá thấp vì `TotalProcessorTime` bị lượng tử hóa. So bản trước và sau khi gia cố (chạy song song, 3 cửa sổ 60 s): CPU như nhau (khoảng 1,1 ms/s cả hai lúc mới khởi động trên máy đang bận), private bytes ~1,9–2,0 MB, working set 11,1 → 11,5 MB. Lần đo 2026-12-02 không so lại với .NET được (có một bản .NET khác đang giữ mutex nên bản .NET đo không chạy đúng), nên cột .NET ở trên vẫn là số cũ.

`tools/measure-vs-dotnet.ps1 -RustExe <exe Rust> -DotnetExe <exe .NET>` là script đo đã dùng (bản .NET cần mutex/settings riêng nếu đã có một bản đang chạy).

## Ghi chú triển khai (bất biến lấy từ AGENTS.md của app .NET)
- **ID adapter** là chuỗi `{GUID}` viết hoa có ngoặc (`NetworkInterface.Id` bên .NET), là khóa lưu của override. So khớp hàng native bằng GUID đã parse, không so chuỗi.
- **Bố cục native:** `MIB_IF_TABLE2` hàng bắt đầu ở offset 8, bước 1352; `MIB_IF_ROW2`: Luid @0, InterfaceGuid @12, Alias @28, Description @542, Type @1128, OperStatus @1156, InOctets @1208. Luôn `FreeMibTable`.
- **Nội dung icon:** tối đa 4 ký tự, kẹp 9999; ở 16 px thì 1–2 chữ số dùng glyph 5×7, 3 chữ số 4×7, 4 chữ số 3×7, luôn cách nhau ít nhất 1 px; ở 20/24 px có bố cục riêng với nét đều (bảng `LAYOUTS` trong `render.rs`), các cỡ khác phóng theo hệ số nguyên rồi căn giữa. Byte của icon được kiểm bằng golden hash dùng chung với .NET; `...` đang đo, `-` không có. Không Gbps, không upload.
- **Sở hữu icon:** chỉ hủy `HICON` cũ sau khi shell đã nhận icon mới; lỗi `NIM_MODIFY`/`NIM_ADD` thì thử lại ở tick sau, không ghi nhớ như đã hiển thị.
- **Lấy mẫu:** chu kỳ 1 s. Khóa/ngắt phiên dừng timer, mở khóa chạy lại và đặt lại mốc. **Ngủ chỉ đặt lại mốc, không bao giờ dừng timer** (không chắc nhận được thông báo dậy tự động). Sau mọi lần đặt lại/đổi override không được có đỉnh tốc độ, một tick "Measuring" là bình thường. Đọc mẫu chạy đồng bộ trên luồng UI nên không có kết quả dở dang cần bỏ.
- **Đường nhanh:** adapter không được tính hoặc adapter mới Up có thể chậm tới 5 s. Adapter mới vào tập "nóng" chỉ xuất hiện trong lần đọc cả bảng, nên counter của nó luôn bắt đầu bằng một mốc mới (không lấy counter cũ làm mốc).
- **Luồng:** mọi đối tượng UI chỉ chạm trên luồng cửa sổ. Không giữ `&mut` tới state toàn cục qua lệnh có thể vào lại wndproc (`TrackPopupMenu`, `DialogBox`, `SendMessage`, `CreateWindow`, `ShowWindow`...). Callback `NotifyIpInterfaceChange` chỉ được tăng biến atomic.
- **Vòng đời:** X và Esc ẩn về khay, Exit mới thoát. Cửa sổ chính có thể chưa tồn tại (khởi động thu nhỏ); mọi chỗ gọi đi qua `window::show()`.
- **Trim working set một lần:** `SetProcessWorkingSetSize(-1, -1)` chỉ chạy ngay sau khi cửa sổ bị hủy do người dùng ẩn về khay (X, Esc, nút thu nhỏ về khay) và một lần trước vòng lặp thông điệp khi khởi động thu nhỏ; không chạy ở Exit, ở `show()` hay từ tick. Chỉ giảm working set (private bytes không đổi), các trang cần cho tick sẽ nạp lại. Đo trên một máy (2026-12-28): khởi động ở khay, working set sau 8 s từ 11,5–12,2 MB xuống 1,1–1,2 MB (3 lần mỗi bản); ẩn cửa sổ về khay, sau 65 s còn 3,1 MB so với 15,6 MB (1 cặp đo sạch); private bytes không đổi, CPU không tệ hơn (xem D3 trong `docs/DECISIONS.md`).
- **Không đổi** nếu chưa có số đo mới: chu kỳ 1 s, và việc không trim/gọi GC từ tick 1 s (trim một lần ở trên không thuộc tick).

Giấy phép: All Rights Reserved (xem `LICENSE`), giống repo .NET.
