# Build the rmtimeline rm-appload package (frontend + backend).
#
# Produces apps/rmtimeline/output/ containing:
#   manifest.json
#   icon.png
#   resources.rcc
#   backend/entry            (aarch64-linux-gnu Rust binary)
#
# Cross-compile uses Zig (zig.exe on PATH from `winget install zig.zig`) as the
# linker via tools/zigcc-aarch64-linux-gnu.cmd referenced by .cargo/config.toml.

$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$root = (Resolve-Path (Join-Path $here "..\..")).Path
$output = Join-Path $here "output"
$rcc = Join-Path $root ".venv\Lib\site-packages\PySide6\rcc.exe"
$cargo = "C:\Users\RPG\.cargo\bin\cargo.exe"

# Refresh PATH so zig (used by the cross-compile linker wrapper) is reachable
# from cargo's spawned linker subprocess. winget installs zig.zig and updates
# the persistent user PATH but doesn't touch the current shell session.
$env:Path = [System.Environment]::GetEnvironmentVariable("Path","Machine") + ";" + [System.Environment]::GetEnvironmentVariable("Path","User")
if (-not (Get-Command zig -ErrorAction SilentlyContinue)) {
    Write-Error "zig not found on PATH -- install with 'winget install zig.zig'"
}

if (-not (Test-Path $rcc))   { Write-Error "rcc.exe not found at $rcc" }
if (-not (Test-Path $cargo)) { Write-Error "cargo.exe not found at $cargo" }

# Recreate output dir
if (Test-Path $output) { Remove-Item -Recurse -Force $output }
New-Item -ItemType Directory -Force -Path (Join-Path $output "backend") | Out-Null

Copy-Item (Join-Path $here "manifest.json") $output
Copy-Item (Join-Path $here "icon.png")       $output

# Frontend: compile QML resources
Push-Location $here
try {
    & $rcc --binary -o (Join-Path $output "resources.rcc") "application.qrc"
} finally {
    Pop-Location
}
if (-not (Test-Path (Join-Path $output "resources.rcc"))) {
    Write-Error "rcc did not produce resources.rcc"
}

# Backend: cross-compile to aarch64-unknown-linux-gnu
# Cargo writes progress to stderr even on success; relax $ErrorActionPreference
# around the call and check $LASTEXITCODE explicitly so we don't false-trip.
Push-Location $root
try {
    $prev = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    & $cargo build --release --target aarch64-unknown-linux-gnu -p rmtimeline-backend 2>&1 | Write-Host
    $cargoExit = $LASTEXITCODE
    $ErrorActionPreference = $prev
    if ($cargoExit -ne 0) { throw "cargo cross-compile failed (exit $cargoExit)" }
    $backendBin = Join-Path $root "target\aarch64-unknown-linux-gnu\release\rmtimeline-backend"
    Copy-Item $backendBin (Join-Path $output "backend\entry")
} finally {
    Pop-Location
}

Write-Output ""
Write-Output "=== Build complete ==="
Get-ChildItem $output -Recurse | Select-Object FullName, Length |
    ForEach-Object { $_.FullName = $_.FullName.Substring($output.Length+1); $_ } |
    Format-Table FullName, Length
