# Build Pastel natively on Windows (no Visual Studio needed: Rust's GNU toolchain is self-contained).
# Usage (PowerShell, from the repo root):  .\build\build-windows.ps1
$ErrorActionPreference = "Stop"

# Native tools (rustup, cargo) print progress on stderr. Windows PowerShell 5.1 turns that into
# terminating errors under "Stop", so run them with "Continue" and check the exit code instead.
function Invoke-Native([string]$exe, [string[]]$arguments) {
    $ErrorActionPreference = "Continue"
    & $exe @arguments 2>&1 | ForEach-Object { "$_" }
    if ($LASTEXITCODE -ne 0) { throw "$exe $($arguments -join ' ') failed with exit code $LASTEXITCODE" }
}

$cargo = "$env:USERPROFILE\.cargo\bin\cargo.exe"
if (!(Test-Path $cargo)) {
    Invoke-WebRequest https://win.rustup.rs/x86_64 -OutFile "$env:TEMP\rustup-init.exe" -UseBasicParsing
    Invoke-Native "$env:TEMP\rustup-init.exe" @("-y", "--default-host", "x86_64-pc-windows-gnu", "--profile", "minimal")
}
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
# Idempotent: also repairs an interrupted first install (rustup present but no default toolchain).
Invoke-Native rustup @("default", "stable-x86_64-pc-windows-gnu")
if (!(Test-Path pdfium\bin\pdfium.dll)) { & .\build\fetch-pdfium.ps1 }
Invoke-Native cargo @("build", "--release")
Copy-Item pdfium\bin\pdfium.dll target\release\ -Force
Write-Host "Built target\release\pastel.exe"
