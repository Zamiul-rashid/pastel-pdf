# Build Pastel natively on Windows (no Visual Studio needed: Rust's GNU toolchain is self-contained).
# Usage (PowerShell, from the repo root):  .\build\build-windows.ps1
$ErrorActionPreference = "Stop"
$cargo = "$env:USERPROFILE\.cargo\bin\cargo.exe"
if (!(Test-Path $cargo)) {
    Invoke-WebRequest https://win.rustup.rs/x86_64 -OutFile "$env:TEMP\rustup-init.exe"
    & "$env:TEMP\rustup-init.exe" -y --default-host x86_64-pc-windows-gnu --profile minimal
}
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
# Idempotent: also repairs an interrupted first install (rustup present but no default toolchain).
rustup default stable-x86_64-pc-windows-gnu
if (!(Test-Path pdfium\bin\pdfium.dll)) { & .\build\fetch-pdfium.ps1 }
cargo build --release
Copy-Item pdfium\bin\pdfium.dll target\release\ -Force
Write-Host "Built target\release\pastel.exe"
