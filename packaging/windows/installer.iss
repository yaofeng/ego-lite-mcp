; Inno Setup script for the per-user Windows installer of EgoLite MCP.
; Build with scripts\build-windows-installer.ps1 (requires ISCC.exe, Inno Setup 6).
#ifndef AppVersion
  #define AppVersion "0.5.3"
#endif

#define AppName "EgoLite MCP"
#define AppPublisher "EgoLite MCP"
#define AppExeName "EgoLiteMCP.exe"

[Setup]
; Stable AppId so a newer installer upgrades the same installation.
AppId={{8C3E6A6D-5B8F-4B3A-9C1D-7E2B4F6A9D10}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
UninstallDisplayIcon={app}\{#AppExeName}
UninstallDisplayName={#AppName}
OutputDir=..\..\dist
OutputBaseFilename=EgoLiteMCP-Setup-{#AppVersion}-windows-amd64
SetupIconFile=..\..\packaging\icons\EgoLiteMCP.ico
Compression=lzma2/ultra64
SolidCompression=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
WizardStyle=modern
DisableProgramGroupPage=yes
AllowNoIcons=yes
ShowLanguageDialog=no
CloseApplications=yes
RestartApplications=no
ChangesEnvironment=no
UsePreviousAppDir=yes
VersionInfoVersion={#AppVersion}.0
VersionInfoCompany={#AppPublisher}
VersionInfoDescription=EgoLite MCP Desktop Control Panel Setup
VersionInfoProductName={#AppName}
VersionInfoProductVersion={#AppVersion}
VersionInfoTextVersion={#AppVersion}

[Languages]
Name: "chinesesimp"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"

[Tasks]
Name: "desktopicon"; Description: "创建桌面快捷方式"; GroupDescription: "附加任务："; Flags: unchecked

[Files]
Source: "..\..\build\windows\EgoLiteMCP\EgoLiteMCP.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\build\windows\EgoLiteMCP\egomcp.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\build\windows\EgoLiteMCP\README.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\build\windows\EgoLiteMCP\build-info.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}\{#AppName}"; Filename: "{app}\{#AppExeName}"; WorkingDir: "{app}"; IconFilename: "{app}\{#AppExeName}"
Name: "{autoprograms}\{#AppName}\卸载 {#AppName}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; WorkingDir: "{app}"; IconFilename: "{app}\{#AppExeName}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExeName}"; Description: "运行 {#AppName}"; WorkingDir: "{app}"; Flags: nowait postinstall skipifsilent
Filename: "{app}\README.txt"; Description: "查看 README（首次使用前请阅读）"; Flags: shellexec nowait postinstall skipifsilent unchecked

[UninstallDelete]
Type: dirifempty; Name: "{app}"
Type: dirifempty; Name: "{autoprograms}\{#AppName}"
