; TLPack v1.0.0 — Inno Setup 6 Per-User Windows Installer Script
; Installs cleanly to %LocalAppData%\Programs\TLPack without requiring Admin (UAC),
; matching modern Windows desktop apps (VS Code, Discord).

#ifndef AppVersion
  #define AppVersion "1.1.0"
#endif

#ifndef BinaryPath
  #define BinaryPath "..\target\release\win-overlay.exe"
#endif

#define AppName "TLPack"
#define AppExeName "TLPack.exe"
#define AppPublisher "Amrizal Adhetiya Zahreza"
#define AppURL "https://github.com/amrizaladhetiya/TLPack"

[Setup]
AppId={{7E8B6C4A-9D12-4F31-A2B7-51C0E8D4F109}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppURL}
AppSupportURL={#AppURL}/issues
AppUpdatesURL={#AppURL}/releases
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
; Per-user install -> installs to %LocalAppData%\Programs\TLPack with ZERO UAC prompt.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
LicenseFile=..\LICENSE
OutputDir=..\dist
OutputBaseFilename=TLPack-Setup-v{#AppVersion}
SetupIconFile=tlpack.ico
UninstallDisplayIcon={app}\{#AppExeName}
UninstallDisplayName={#AppName} {#AppVersion}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
AppMutex=Local\TLPack_WinOverlay_SingleInstance

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Buat shortcut di Desktop (Create a desktop shortcut)"; GroupDescription: "Opsi Tambahan:"; Flags: checkedonce
Name: "startup"; Description: "Jalankan otomatis saat Windows menyala (Run at Windows startup)"; GroupDescription: "Opsi Tambahan:"; Flags: unchecked

[Files]
Source: "{#BinaryPath}"; DestDir: "{app}"; DestName: "{#AppExeName}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\config.example.json"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExeName}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; Tasks: desktopicon

[Registry]
; Optional Startup entry matching TLPack's internal Dashboard/Tray toggle.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "TLPack"; ValueData: """{app}\{#AppExeName}"" --background"; Flags: uninsdeletevalue; Tasks: startup
; Ensure any startup entry toggled later from inside TLPack is also cleaned up on uninstall.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "TLPack"; Flags: uninsdeletevalue

[Run]
Filename: "{app}\{#AppExeName}"; Description: "Jalankan {#AppName} sekarang (Launch {#AppName})"; Flags: nowait postinstall skipifsilent
; Auto-relaunch TLPack cleanly after a silent in-app update (/SILENT).
Filename: "{app}\{#AppExeName}"; Flags: nowait postinstall skipifnotsilent
