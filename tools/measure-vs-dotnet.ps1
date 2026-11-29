# Đo song song bản Rust và một bản .NET: working set, private bytes, thread, handle, CPU (ms/s).
# Dùng: .\measure-vs-dotnet.ps1 -RustExe .\target\release\ndt-rust-tray.exe -DotnetExe <đường dẫn NetworkDownloadTray.exe>
# Lưu ý: bản .NET phải dùng mutex/settings riêng nếu đã có một bản đang chạy (mutex Local\NetworkDownloadTray).
param(
  [Parameter(Mandatory)] [string] $RustExe,
  [Parameter(Mandatory)] [string] $DotnetExe
)
$procs = [ordered]@{
  'dotnet' = Start-Process $DotnetExe -PassThru
  'rust'   = Start-Process $RustExe -PassThru
}
function Snap($p) {
  $p.Refresh()
  [pscustomobject]@{ WS = [math]::Round($p.WorkingSet64 / 1MB, 1); Private = [math]::Round($p.PrivateMemorySize64 / 1MB, 1);
    Threads = $p.Threads.Count; Handles = $p.HandleCount; Cpu = $p.TotalProcessorTime.TotalMilliseconds }
}
try {
  Start-Sleep 20
  $a = @{}; foreach ($k in $procs.Keys) { $a[$k] = Snap $procs[$k] }
  $t0 = Get-Date
  Start-Sleep 40
  $b = @{}; foreach ($k in $procs.Keys) { $b[$k] = Snap $procs[$k] }
  Start-Sleep 80
  $c = @{}; foreach ($k in $procs.Keys) { $c[$k] = Snap $procs[$k] }
  $w = ((Get-Date) - $t0).TotalSeconds
  foreach ($k in $procs.Keys) {
    '{0,-8} @20s WS {1,6} Priv {2,6} | @60s WS {3,6} Priv {4,6} | @140s WS {5,6} Priv {6,6} Thr {7,3} Hnd {8,4} | CPU {9:F2} ms/s over {10:F0}s' -f $k,
      $a[$k].WS, $a[$k].Private, $b[$k].WS, $b[$k].Private, $c[$k].WS, $c[$k].Private, $c[$k].Threads, $c[$k].Handles,
      (($c[$k].Cpu - $a[$k].Cpu) / $w), $w
  }
} finally {
  foreach ($p in $procs.Values) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
}
