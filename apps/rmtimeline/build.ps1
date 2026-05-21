# Build the rmtimeline rm-appload package.
#
# Produces apps/rmtimeline/output/ containing the three files that ship to the
# device at /home/root/xovi/exthome/appload/rmtimeline/:
#   manifest.json
#   icon.png
#   resources.rcc
#
# Requires PySide6 (for the bundled Qt rcc.exe) in the project venv.

$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$output = Join-Path $here "output"
$rcc = "d:\Github\RMTimeline\.venv\Lib\site-packages\PySide6\rcc.exe"

if (-not (Test-Path $rcc)) {
    Write-Error "rcc.exe not found at $rcc - pip install pyside6-essentials in the venv first"
}

# Recreate output dir
if (Test-Path $output) { Remove-Item -Recurse -Force $output }
New-Item -ItemType Directory -Force -Path $output | Out-Null

Copy-Item (Join-Path $here "manifest.json") $output
Copy-Item (Join-Path $here "icon.png")       $output

Push-Location $here
try {
    & $rcc --binary -o (Join-Path $output "resources.rcc") "application.qrc"
} finally {
    Pop-Location
}

if (-not (Test-Path (Join-Path $output "resources.rcc"))) {
    Write-Error "rcc did not produce resources.rcc"
}

Write-Output "=== Build complete ==="
Get-ChildItem $output | Format-Table Name, Length
