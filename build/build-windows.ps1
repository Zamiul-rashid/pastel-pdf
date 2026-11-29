# Build Pastel natively on Windows with the MSVC toolchain (same as CI and the release).
# Installs the VS 2022 C++ Build Tools and Rust if missing. Usage (from the repo root):  .\build\build-windows.ps1
$ErrorActionPreference = "Stop"

# Native tools (rustup, cargo) print progress on stderr. Windows PowerShell 5.1 turns that into
# terminating errors under "Stop", so run them with "Continue" and check the exit code instead.
function Invoke-Native([string]$exe, [string[]]$arguments) {
    $ErrorActionPreference = "Continue"
    & $exe @arguments 2>&1 | ForEach-Object { "$_" }
    if ($LASTEXITCODE -ne 0) { throw "$exe $($arguments -join ' ') failed with exit code $LASTEXITCODE" }
}

# The MSVC linker. (The GNU toolchain is not enough: windows-link needs dlltool, which it doesn't ship.)
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$vc = if (Test-Path $vswhere) { & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath }
if (!$vc) {
    Write-Host "Installing Visual Studio 2022 Build Tools (C++), this takes a while..."
    Invoke-WebRequest https://aka.ms/vs/17/release/vs_BuildTools.exe -OutFile "$env:TEMP\vs_BuildTools.exe" -UseBasicParsing
    $p = Start-Process "$env:TEMP\vs_BuildTools.exe" -Wait -PassThru -ArgumentList `
        "--quiet", "--wait", "--norestart", "--nocache", "--add", "Microsoft.VisualStudio.Workload.VCTools", "--includeRecommended"
    if ($p.ExitCode -notin 0, 3010) { throw "Build Tools install failed with exit code $($p.ExitCode)" }
}

$cargo = "$env:USERPROFILE\.cargo\bin\cargo.exe"
if (!(Test-Path $cargo)) {
    Invoke-WebRequest https://win.rustup.rs/x86_64 -OutFile "$env:TEMP\rustup-init.exe" -UseBasicParsing
    Invoke-Native "$env:TEMP\rustup-init.exe" @("-y", "--default-host", "x86_64-pc-windows-msvc", "--profile", "minimal")
}
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
# Idempotent: also repairs an interrupted first install (rustup present but no default toolchain).
Invoke-Native rustup @("default", "stable-x86_64-pc-windows-msvc")
if (!(Test-Path pdfium\bin\pdfium.dll)) { & .\build\fetch-pdfium.ps1 }
Invoke-Native cargo @("build", "--release")
Copy-Item pdfium\bin\pdfium.dll target\release\ -Force
Write-Host "Built target\release\pastel.exe"
