# Start the Uniview server on this machine and expose it to the Internet via a Cloudflare Quick Tunnel.
# Run:    powershell -ExecutionPolicy Bypass -File .\start-server.ps1
# Each run, Quick Tunnel generates a NEW address. The script will:
#   - write it to server.json and push it to GitHub (if a repo exists) so installed apps update automatically.
#
# NOTE: the main server currently runs on Cloudflare Workers (folder server-worker, deployed with
# "npx wrangler deploy"). Running this script switches ALL apps to this machine. To go back to Workers:
# set server.json to wss://uniview.uniview-worker.workers.dev and push it to GitHub.

$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
$port = 8098
$utf8 = New-Object System.Text.UTF8Encoding($false)

function Test-PortBusy($p) {
  return [bool](Get-NetTCPConnection -LocalPort $p -State Listen -ErrorAction SilentlyContinue)
}

if (Test-PortBusy $port) {
  Write-Host "Port $port is in use by another program. Close it (or change `$port in the script) and run again." -ForegroundColor Red
  exit 1
}

$env:PORT = "$port"
# Owners of the IDs, kept between runs (tools\ is not committed)
New-Item -ItemType Directory -Force "$root\tools" | Out-Null
$env:UNIVIEW_DATA = "$root\tools\uniview-ids.json"
# Rust server: tools\uniview-server.exe (download from the Releases page) or build it yourself in server-rs
$rustServer = @("$root\tools\uniview-server.exe", "$root\server-rs\target\release\uniview-server.exe") |
  Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $rustServer) {
  Write-Host "uniview-server.exe not found. Download it from the Releases page into the tools folder, or run: cd server-rs; cargo build --release" -ForegroundColor Red
  exit 1
}
Write-Host "Starting signaling server (Rust) on port $port..."
$server = Start-Process $rustServer -ArgumentList "$port" -PassThru -WindowStyle Minimized
for ($i = 0; $i -lt 20 -and -not (Test-PortBusy $port); $i++) { Start-Sleep -Milliseconds 300 }
if (-not (Test-PortBusy $port) -or $server.HasExited) {
  Write-Host "Signaling server failed to start." -ForegroundColor Red
  exit 1
}

$log = Join-Path $env:TEMP ("uniview-tunnel-" + (Get-Date -Format 'yyyyMMdd-HHmmss') + ".log")
Write-Host "Opening Cloudflare Tunnel..."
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
  Write-Host "Could not get the tunnel address, see log: $log" -ForegroundColor Red
  Stop-Process -Id $tunnel.Id, $server.Id -ErrorAction SilentlyContinue
  exit 1
}
$wss = $url -replace '^https://', 'wss://'

# server.json (installed apps read this file from GitHub)
$updated = (Get-Date).ToString('s')
[IO.File]::WriteAllText("$root\server.json", "{`n  `"server`": `"$wss`",`n  `"updated`": `"$updated`"`n}`n", $utf8)

Push-Location $root
try {
  $remote = git remote get-url origin 2>$null
  if ($remote) {
    git add server.json | Out-Null
    git commit -m "Update server address" --quiet 2>$null | Out-Null
    git push --quiet origin HEAD 2>$null
    if ($LASTEXITCODE -eq 0) { Write-Host "Pushed server.json to GitHub." -ForegroundColor Green }
    else { Write-Host "Could not push server.json to GitHub (check your git login)." -ForegroundColor Yellow }
  } else {
    Write-Host "No GitHub repo (git remote origin), so server.json was not pushed." -ForegroundColor Yellow
  }
} finally { Pop-Location }

Write-Host ""
Write-Host "Server is online: $wss" -ForegroundColor Green
Write-Host "Keep this window open. Press Enter to STOP the server and the tunnel."
Read-Host | Out-Null
Stop-Process -Id $tunnel.Id, $server.Id -ErrorAction SilentlyContinue
