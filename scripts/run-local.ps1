param(
    [Parameter(Mandatory = $true)]
    [ValidateSet("dev", "stable")]
    [string]$Channel
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$stamp = Get-Date -Format "yyyy.M.d.Hmmss"
if ($Channel -eq "dev") {
    $version = "$stamp-dev.local"
    $arguments = @("-dev")
} else {
    $version = $stamp
    $arguments = @()
}

$localDir = Join-Path $root "target\local"
New-Item -ItemType Directory -Force -Path $localDir | Out-Null
$target = Join-Path $localDir "Vic-$Channel-$version.exe"

Write-Host "Building Vic $Channel $version..." -ForegroundColor Cyan
$env:VIC_VERSION = $version
cargo build --locked --release
if ($LASTEXITCODE -ne 0) {
    throw "cargo build failed with exit code $LASTEXITCODE"
}

$built = Join-Path $root "target\release\vic.exe"
Copy-Item -Force $built $target
Write-Host "Starting $target $($arguments -join ' ')" -ForegroundColor Green
if ($arguments.Count -gt 0) {
    Start-Process -FilePath $target -ArgumentList $arguments -WorkingDirectory $root
} else {
    Start-Process -FilePath $target -WorkingDirectory $root
}
Write-Host "Vic $Channel is running (version $version)."
