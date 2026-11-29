# Downloads the prebuilt PDFium matching pdfium-render's `pdfium_8125` feature into .\pdfium\
$ErrorActionPreference = "Stop"
$ver = 8125
$root = Split-Path -Parent $PSScriptRoot
$dir = Join-Path $root "pdfium"
if (Test-Path $dir) { Remove-Item -Recurse -Force $dir }
New-Item -ItemType Directory $dir | Out-Null
$tgz = Join-Path $env:TEMP "pdfium.tgz"
Invoke-WebRequest "https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F$ver/pdfium-win-x64.tgz" -OutFile $tgz
tar -xzf $tgz -C $dir
Write-Host "PDFium $ver -> $dir\bin"
