# release.ps1 — assemble RMTimeline release artifacts.
#
# Builds the app package, bundles it into a versioned tarball, computes
# sha256, writes SHASUMS256.txt, and prints the `gh release create` command
# you can run to publish. The script does not publish for you — you review
# the artifacts in target/release-artifacts/ and then run gh yourself.
#
# Usage:
#   .\release.ps1 -Version 0.1.0

[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [ValidatePattern('^\d+\.\d+\.\d+(-[A-Za-z0-9.+-]+)?$')]
    [string]$Version
)

$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$appDir = Join-Path $here "apps\rmtimeline"
$buildScript = Join-Path $appDir "build.ps1"
$outputDir = Join-Path $appDir "output"
$releaseDir = Join-Path $here "target\release-artifacts"

# ───── build the app package ────────────────────────────────────────────────

if (-not (Test-Path $buildScript)) {
    throw "build script not found at $buildScript"
}
Write-Output "=== running $buildScript ==="
& $buildScript *> $null
if ($LASTEXITCODE -ne 0) { throw "build.ps1 failed (exit $LASTEXITCODE)" }
foreach ($name in @("manifest.json","icon.png","resources.rcc","backend\entry")) {
    if (-not (Test-Path (Join-Path $outputDir $name))) {
        throw "expected build output missing: $name"
    }
}

# ───── stage tarball contents ───────────────────────────────────────────────

if (Test-Path $releaseDir) { Remove-Item -Recurse -Force $releaseDir }
New-Item -ItemType Directory -Force -Path $releaseDir | Out-Null
$stage = Join-Path $releaseDir "stage"
New-Item -ItemType Directory -Force -Path (Join-Path $stage "rmtimeline\backend") | Out-Null
Copy-Item (Join-Path $outputDir "manifest.json")  (Join-Path $stage "rmtimeline\")
Copy-Item (Join-Path $outputDir "icon.png")       (Join-Path $stage "rmtimeline\")
Copy-Item (Join-Path $outputDir "resources.rcc")  (Join-Path $stage "rmtimeline\")
Copy-Item (Join-Path $outputDir "backend\entry")  (Join-Path $stage "rmtimeline\backend\")

# ───── pack tarball + hash ──────────────────────────────────────────────────

$tarballName = "rmtimeline-$Version-aarch64.tar.gz"
$tarballPath = Join-Path $releaseDir $tarballName

Push-Location $stage
try {
    # Windows 11 ships bsdtar as `tar`; produces a clean POSIX tarball.
    tar -czf $tarballPath rmtimeline
    if ($LASTEXITCODE -ne 0) { throw "tar failed" }
} finally {
    Pop-Location
}
Remove-Item -Recurse -Force $stage

# Also copy install.sh into the release so users can grab the right
# version's installer from a versioned release URL. Strip CR bytes so the
# busybox sh on the rMPP can parse it regardless of how git checked it out.
# Byte-level strip preserves UTF-8 content verbatim — Get-Content -Raw +
# WriteAllText would re-encode through cp1252/UTF-16 and mangle non-ASCII
# (we ate an em-dash that way in the first try at v0.1.0).
$installBytes = [System.IO.File]::ReadAllBytes((Join-Path $here "install.sh"))
$lfBytes = [System.Collections.Generic.List[byte]]::new($installBytes.Length)
foreach ($b in $installBytes) {
    if ($b -ne 13) { $lfBytes.Add($b) }
}
[System.IO.File]::WriteAllBytes((Join-Path $releaseDir "install.sh"), $lfBytes.ToArray())

# Compute sha256 of every artifact (tarball + install.sh).
$shasumLines = @()
foreach ($file in @($tarballName, "install.sh")) {
    $h = (Get-FileHash -Algorithm SHA256 (Join-Path $releaseDir $file)).Hash.ToLower()
    $shasumLines += "${h}  ${file}"
}
$shasumsPath = Join-Path $releaseDir "SHASUMS256.txt"
[System.IO.File]::WriteAllText($shasumsPath, ($shasumLines -join "`n") + "`n")

# ───── report ───────────────────────────────────────────────────────────────

Write-Output ""
Write-Output "=== Release artifacts in $releaseDir ==="
Get-ChildItem $releaseDir -File | Select-Object Name, Length | Format-Table -AutoSize

Write-Output ""
Write-Output "Next steps:"
Write-Output ""
Write-Output "  1. Sanity check the artifacts above."
Write-Output ""
Write-Output "  2. Tag and create the GitHub release (requires the gh CLI installed and authenticated):"
Write-Output ""
Write-Output "       git tag v$Version"
Write-Output "       git push origin v$Version"
Write-Output "       gh release create v$Version ``"
Write-Output "         `"$tarballPath`" ``"
Write-Output "         `"$shasumsPath`" ``"
Write-Output "         `"$(Join-Path $releaseDir 'install.sh')`" ``"
Write-Output "         --title `"v$Version`" --notes-file CHANGELOG.md"
Write-Output ""
Write-Output "  3. Test the published release with:"
Write-Output "       ssh root@10.11.99.1 'wget -qO- https://github.com/georgepauna/RMTimeline/releases/latest/download/install.sh | sh'"
