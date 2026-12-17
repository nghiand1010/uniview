# Bật máy chủ Uniview trên máy này và đưa ra Internet bằng Cloudflare Quick Tunnel.
# Chạy:  powershell -ExecutionPolicy Bypass -File .\start-server.ps1
# Mỗi lần chạy, Quick Tunnel sinh địa chỉ MỚI. Script sẽ:
#   - ghi địa chỉ vào app\config.json (cho bản chạy từ mã nguồn)
#   - ghi vào server.json và đẩy lên GitHub (nếu đã có repo) để các bản app đã cài tự cập nhật.
#
# LƯU Ý: máy chủ chính hiện chạy trên Cloudflare Workers (thư mục server-worker, deploy bằng
# "npx wrangler deploy"). Chạy script này sẽ chuyển TẤT CẢ app sang máy này. Muốn quay lại Workers:
# sửa server.json thành wss://uniview.uniview-worker.workers.dev rồi đẩy lên GitHub.

$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
$port = 8098
$utf8 = New-Object System.Text.UTF8Encoding($false)

function Test-PortBusy($p) {
  return [bool](Get-NetTCPConnection -LocalPort $p -State Listen -ErrorAction SilentlyContinue)
}

if (Test-PortBusy $port) {
  Write-Host "Cổng $port đang bị chương trình khác dùng. Hãy tắt nó (hoặc đổi `$port trong script) rồi chạy lại." -ForegroundColor Red
  exit 1
}

$env:PORT = "$port"
# Ưu tiên server Rust (1 file .exe, không cần Node.js); nếu chưa build thì dùng bản Node.js
$rustServer = @("$root\tools\uniview-server.exe", "$root\server-rs\target\release\uniview-server.exe") |
  Where-Object { Test-Path $_ } | Select-Object -First 1
if ($rustServer) {
  Write-Host "Khởi động signaling server (Rust) ở cổng $port..."
  $server = Start-Process $rustServer -ArgumentList "$port" -PassThru -WindowStyle Minimized
} else {
  Write-Host "Khởi động signaling server (Node.js) ở cổng $port..."
  $server = Start-Process node -ArgumentList "server.js" -WorkingDirectory "$root\server" -PassThru -WindowStyle Minimized
}
for ($i = 0; $i -lt 20 -and -not (Test-PortBusy $port); $i++) { Start-Sleep -Milliseconds 300 }
if (-not (Test-PortBusy $port) -or $server.HasExited) {
  Write-Host "Signaling server không khởi động được." -ForegroundColor Red
  exit 1
}

$log = Join-Path $env:TEMP ("uniview-tunnel-" + (Get-Date -Format 'yyyyMMdd-HHmmss') + ".log")
Write-Host "Mở Cloudflare Tunnel..."
$tunnel = Start-Process "$root\tools\cloudflared.exe" `
  -ArgumentList "tunnel --no-autoupdate --protocol http2 --url http://localhost:$port --logfile `"$log`"" `
  -PassThru -WindowStyle Minimized

$url = $null
for ($i = 0; $i -lt 60 -and -not $url; $i++) {
  Start-Sleep 1
  if (Test-Path $log) {
    $m = Select-String -Path $log -Pattern 'https://[a-z0-9-]+\.trycloudflare\.com' | Select-Object -First 1
    if ($m) { $url = $m.Matches[0].Value }
  }
}
if (-not $url) {
  Write-Host "Không lấy được địa chỉ tunnel, xem log: $log" -ForegroundColor Red
  Stop-Process -Id $tunnel.Id, $server.Id -ErrorAction SilentlyContinue
  exit 1
}
$wss = $url -replace '^https://', 'wss://'

# 1) app\config.json
$cfgPath = "$root\app\config.json"
$cfg = [IO.File]::ReadAllText($cfgPath).TrimStart([char]0xFEFF) | ConvertFrom-Json
$cfg.server = $wss
[IO.File]::WriteAllText($cfgPath, ($cfg | ConvertTo-Json), $utf8)

# 2) server.json (các bản app đã cài đọc file này trên GitHub)
$updated = (Get-Date).ToString('s')
[IO.File]::WriteAllText("$root\server.json", "{`n  `"server`": `"$wss`",`n  `"updated`": `"$updated`"`n}`n", $utf8)

Push-Location $root
try {
  $remote = git remote get-url origin 2>$null
  if ($remote) {
    git add server.json | Out-Null
    git commit -m "Cập nhật địa chỉ máy chủ" --quiet 2>$null | Out-Null
    git push --quiet origin HEAD 2>$null
    if ($LASTEXITCODE -eq 0) { Write-Host "Đã đẩy server.json lên GitHub." -ForegroundColor Green }
    else { Write-Host "Chưa đẩy được server.json lên GitHub (kiểm tra đăng nhập git)." -ForegroundColor Yellow }
  } else {
    Write-Host "Chưa có repo GitHub (git remote origin) nên chưa đẩy server.json." -ForegroundColor Yellow
  }
} finally { Pop-Location }

Write-Host ""
Write-Host "Máy chủ đã online: $wss" -ForegroundColor Green
Write-Host "Giữ cửa sổ này mở. Nhấn Enter để TẮT máy chủ và tunnel."
Read-Host | Out-Null
Stop-Process -Id $tunnel.Id, $server.Id -ErrorAction SilentlyContinue
