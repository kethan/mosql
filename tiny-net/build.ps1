# build.ps1 — Windows twin of build.sh (run on the Windows box).
# Builds: 1) pure Zig demo exe  2) tiny_net_win.o + scriptc app via ffi\win.json.
# Requires: zig 0.17.1+ on PATH, scriptc on PATH.
$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot

New-Item -ItemType Directory -Force -Path dist | Out-Null

# --- 1) C-ABI object (Windows target) ---------------------------------------
zig build-obj src/tiny_net.zig -target x86_64-windows-gnu -O ReleaseSmall -fstrip -femit-bin=dist/tiny_net_win.o

# --- 2) pure Zig demo exe ---------------------------------------------------
zig build-exe src/main.zig -target x86_64-windows-gnu -O ReleaseSmall -fstrip -femit-bin=dist/tiny-net.exe

# --- 3) scriptc TypeScript binary + FFI manifest ----------------------------
scriptc coverage examples/app.ts --ffi ffi/win.json
scriptc build examples/app.ts --ffi ffi/win.json -o dist/tiny-net-app.exe

# --- 4) sizes ---------------------------------------------------------------
$pure = (Get-Item dist/tiny-net.exe).Length
$app  = (Get-Item dist/tiny-net-app.exe).Length
$obj  = (Get-Item dist/tiny_net_win.o).Length
Write-Host ""
Write-Host "=== tiny_net sizes ==="
Write-Host ("pure Zig binary:      {0} bytes ({1:N1} KB)" -f $pure, ($pure/1KB))
Write-Host ("scriptc + FFI binary: {0} bytes ({1:N1} KB)" -f $app, ($app/1KB))
Write-Host ("zig C-ABI object:     {0} bytes" -f $obj)
