; Inno Setup 6 script for Pastel-Setup-x64.exe. Run from the repo root after a release build:
;   iscc /DAppVersion=0.2.0 packaging\windows\pastel.iss
; Expects target\release\pastel.exe and pdfium\bin\pdfium.dll (build\fetch-pdfium.ps1).
#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#define Root "..\.."

[Setup]
AppId={{6F5EC0A1-7A51-4E1B-9C3D-EEE8FA0C0DE5}
AppName=Pastel
AppVersion={#AppVersion}
AppVerName=Pastel {#AppVersion}
AppPublisher=Zamiul Rashid
AppPublisherURL=https://zamiul-rashid.github.io/pastel-pdf/
AppSupportURL=https://github.com/Zamiul-rashid/pastel-pdf/issues
AppUpdatesURL=https://github.com/Zamiul-rashid/pastel-pdf/releases
DefaultDirName={autopf}\Pastel
DefaultGroupName=Pastel
DisableProgramGroupPage=yes
LicenseFile={#Root}\LICENSE
; Program Files by default; "Install for me only" (no admin) is offered in a dialog / via /CURRENTUSER.
PrivilegesRequired=admin
PrivilegesRequiredOverridesAllowed=commandline dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
ChangesAssociations=yes
SetupIconFile={#Root}\assets\icon.ico
UninstallDisplayIcon={app}\icon.ico
UninstallDisplayName=Pastel
OutputDir={#Root}\dist
OutputBaseFilename=Pastel-Setup-x64
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "pdfassoc"; Description: "Open PDFs with Pastel"; GroupDescription: "File associations:"; Flags: unchecked

[Files]
Source: "{#Root}\target\release\pastel.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Root}\pdfium\bin\pdfium.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Root}\assets\icon.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Root}\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"
Source: "{#Root}\pdfium\LICENSE"; DestDir: "{app}"; DestName: "PDFium-LICENSE.txt"
Source: "{#Root}\pdfium\licenses\*"; DestDir: "{app}\PDFium-licenses"

[Icons]
Name: "{autoprograms}\Pastel"; Filename: "{app}\pastel.exe"; IconFilename: "{app}\icon.ico"
Name: "{autodesktop}\Pastel"; Filename: "{app}\pastel.exe"; IconFilename: "{app}\icon.ico"; Tasks: desktopicon

[Registry]
; Always register Pastel as a PDF handler so it shows up in "Open with" / Default apps.
Root: HKA; Subkey: "Software\Classes\Pastel.PDF"; ValueType: string; ValueData: "PDF Document"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Pastel.PDF\DefaultIcon"; ValueType: string; ValueData: "{app}\icon.ico"
Root: HKA; Subkey: "Software\Classes\Pastel.PDF\shell\open\command"; ValueType: string; ValueData: """{app}\pastel.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.pdf\OpenWithProgids"; ValueType: string; ValueName: "Pastel.PDF"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Applications\pastel.exe"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "Pastel"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Applications\pastel.exe\SupportedTypes"; ValueType: string; ValueName: ".pdf"; ValueData: ""
; "Open PDFs with Pastel": make it the .pdf default where Windows allows (Windows 10/11 may still
; ask the user once, since it protects the default-app choice).
Root: HKA; Subkey: "Software\Classes\.pdf"; ValueType: string; ValueData: "Pastel.PDF"; Flags: uninsdeletevalue; Tasks: pdfassoc

[Run]
Filename: "{app}\pastel.exe"; Description: "{cm:LaunchProgram,Pastel}"; Flags: nowait postinstall skipifsilent
