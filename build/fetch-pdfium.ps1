# Downloads the prebuilt PDFium into .\pdfium\ and verifies its checksum (see fetch-pdfium.sh for bumping).
$ErrorActionPreference = "Stop"
$ver = 8179
$sha = "836a77c9053f624839c66010cddea7b675628a36b8831d2330178bb169d241b6"
$root = Split-Path -Parent $PSScriptRoot
$dir = Join-Path $root "pdfium"
if (Test-Path $dir) { Remove-Item -Recurse -Force $dir }
New-Item -ItemType Directory $dir | Out-Null
$tgz = Join-Path $env:TEMP "pdfium.tgz"
Invoke-WebRequest "https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F$ver/pdfium-win-x64.tgz" -OutFile $tgz -UseBasicParsing
if ((Get-FileHash $tgz -Algorithm SHA256).Hash -ne $sha) { throw "pdfium-win-x64.tgz checksum mismatch" }
tar -xzf $tgz -C $dir
Write-Host "PDFium $ver -> $dir\bin"
