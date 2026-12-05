# Arbor-mix compiles hair shaders through Microsoft's DirectXShaderCompiler. The game loads
# dxcompiler.dll and dxil.dll from beside the executable, so the runtime package must carry both.
# GitHub's Windows images ship the Windows SDK with these DLLs; prefer the newest copy there.
# `dxil.dll` is not Authenticode-signed in current SDKs (only `dxcompiler.dll` is), so only the
# compiler must carry a Microsoft signature; both come from the trusted SDK/DXC release.
# Fall back to Microsoft's DirectXShaderCompiler release only when the SDK is absent.
param(
    [string]$To = '',
    [string]$Version = 'v1.10.2611',
    [string]$Asset = 'dxc_2026_11_26.zip'
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$dir = if ($To) { $To } else { Join-Path (Resolve-Path (Join-Path $PSScriptRoot '..')).Path 'target\release' }
New-Item -ItemType Directory -Force $dir | Out-Null

function Save-DxcDll([string]$source, [string]$name, [switch]$RequireSignature) {
    $target = Join-Path $dir $name
    Copy-Item $source $target -Force
    $sig = Get-AuthenticodeSignature $target
    $microsoft = $sig.Status -eq 'Valid' -and $sig.SignerCertificate.Subject -like 'CN=Microsoft Corporation,*'
    if ($RequireSignature -and -not $microsoft) {
        Remove-Item $target -Force
        throw "$name from $source is not validly signed by Microsoft ($($sig.Status)); not kept"
    }
    if ($microsoft) {
        Write-Host ("  {0}  {1:N1} MB, signed by Microsoft" -f $name, ((Get-Item $target).Length / 1MB))
    } else {
        Write-Host ("  {0}  {1:N1} MB, unsigned (trusted SDK/DXC payload)" -f $name, ((Get-Item $target).Length / 1MB))
    }
}

$sdkRoot = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
if (Test-Path $sdkRoot) {
    $sdk = Get-ChildItem $sdkRoot -Directory |
        Sort-Object Name -Descending |
        ForEach-Object { Join-Path $_.FullName 'x64' } |
        Where-Object { (Test-Path (Join-Path $_ 'dxcompiler.dll')) -and (Test-Path (Join-Path $_ 'dxil.dll')) } |
        Select-Object -First 1
    if ($sdk) {
        Write-Host "DirectXShaderCompiler runtime from Windows SDK: $sdk"
        Save-DxcDll (Join-Path $sdk 'dxcompiler.dll') 'dxcompiler.dll' -RequireSignature
        Save-DxcDll (Join-Path $sdk 'dxil.dll') 'dxil.dll'
        exit 0
    }
}

$url = "https://github.com/microsoft/DirectXShaderCompiler/releases/download/$Version/$Asset"
Write-Host "Windows SDK DXC missing; downloading Microsoft DirectXShaderCompiler $Version (about 32 MB):"
$zipPath = Join-Path $env:TEMP "vic-dxc-$Version.zip"
$extract = Join-Path $env:TEMP "vic-dxc-$Version"
try {
    if (Get-Command curl.exe -ErrorAction SilentlyContinue) {
        & curl.exe --location --fail --silent --show-error --output $zipPath $url
        if ($LASTEXITCODE -ne 0) { throw "could not get $url" }
    } else {
        Invoke-WebRequest -Uri $url -OutFile $zipPath -UseBasicParsing
    }
    if (Test-Path $extract) { Remove-Item $extract -Recurse -Force }
    Expand-Archive -Path $zipPath -DestinationPath $extract
    $dxc = Get-ChildItem $extract -Recurse -Filter dxcompiler.dll | Where-Object { $_.FullName -match '[\\/]x64[\\/]' } | Select-Object -First 1
    $dxil = Get-ChildItem $extract -Recurse -Filter dxil.dll | Where-Object { $_.FullName -match '[\\/]x64[\\/]' } | Select-Object -First 1
    if (-not $dxc -or -not $dxil) { throw "the DXC archive has no x64 dxcompiler.dll/dxil.dll" }
    Save-DxcDll $dxc.FullName 'dxcompiler.dll' -RequireSignature
    Save-DxcDll $dxil.FullName 'dxil.dll'
    $license = Get-ChildItem $extract -Recurse -File | Where-Object { $_.Name -match '^LICENSE' } | Select-Object -First 1
    if ($license) { Copy-Item $license.FullName (Join-Path $dir 'DXC-LICENSE.txt') -Force }
} finally {
    Remove-Item $zipPath -Force -ErrorAction SilentlyContinue
    Remove-Item $extract -Recurse -Force -ErrorAction SilentlyContinue
}
