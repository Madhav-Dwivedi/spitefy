; Inno Setup script for spitefy (Windows x64, per-user install)
; Built in CI via:
;   iscc /DMyAppVersion=0.5.0 /DMyAppTag=v0.5.0 /DDistDir=..\..\dist\spitefy-v0.5.0-windows-x64 /DOutputDir=..\..\dist packaging\windows\spitefy.iss

#ifndef MyAppVersion
  #define MyAppVersion "0.5.0"
#endif
#ifndef MyAppTag
  #define MyAppTag "v0.5.0"
#endif
#ifndef DistDir
  #define DistDir "..\..\dist\spitefy-v0.5.0-windows-x64"
#endif
#ifndef OutputDir
  #define OutputDir "..\..\dist"
#endif

[Setup]
AppId={{B48E2E61-4C7A-4F92-9E15-2D7A1E8F3C09}
AppName=spitefy
AppVersion={#MyAppVersion}
AppVerName=spitefy {#MyAppTag}
AppPublisher=Madhav Dwivedi
AppPublisherURL=https://github.com/Madhav-Dwivedi/spitefy
AppSupportURL=https://github.com/Madhav-Dwivedi/spitefy/issues
AppUpdatesURL=https://github.com/Madhav-Dwivedi/spitefy/releases
; Per-user install under %LOCALAPPDATA%\Programs\spitefy so no UAC prompt is required
; and spitefy's built-in in-app updater can swap binaries without admin elevation.
PrivilegesRequired=lowest
DefaultDirName={autopf}\spitefy
DefaultGroupName=spitefy
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
LicenseFile=..\..\LICENSE
SetupIconFile=..\..\crates\spite-app\assets\spitefy.ico
UninstallDisplayIcon={app}\spitefy.exe
UninstallDisplayName=spitefy
OutputDir={#OutputDir}
OutputBaseFilename=spitefy-{#MyAppTag}-windows-x64-setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=force
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"
Name: "spotifyuri"; Description: "Register spitefy for spotify: links in Windows Default Apps"; GroupDescription: "System Integration:"; Flags: unchecked

[Files]
Source: "{#DistDir}\spitefy.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#DistDir}\spite-cli.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#DistDir}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#DistDir}\THIRD_PARTY_NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#DistDir}\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\spitefy"; Filename: "{app}\spitefy.exe"; AppUserModelID: Spitefy.Desktop
Name: "{autodesktop}\spitefy"; Filename: "{app}\spitefy.exe"; AppUserModelID: Spitefy.Desktop; Tasks: desktopicon

[Registry]
; Register a private ProgID. Windows owns the user's choice of default app.
Root: HKCU; Subkey: "Software\Classes\spitefy.Spotify"; ValueType: string; ValueName: ""; ValueData: "URL:spitefy Spotify Protocol"; Flags: uninsdeletekey; Tasks: spotifyuri
Root: HKCU; Subkey: "Software\Classes\spitefy.Spotify"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""; Tasks: spotifyuri
Root: HKCU; Subkey: "Software\Classes\spitefy.Spotify\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\spitefy.exe"",0"; Tasks: spotifyuri
Root: HKCU; Subkey: "Software\Classes\spitefy.Spotify\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\spitefy.exe"" ""%1"""; Tasks: spotifyuri
Root: HKCU; Subkey: "Software\spitefy\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "spitefy music player"; Flags: uninsdeletekey; Tasks: spotifyuri
Root: HKCU; Subkey: "Software\spitefy\Capabilities\URLAssociations"; ValueType: string; ValueName: "spotify"; ValueData: "spitefy.Spotify"; Tasks: spotifyuri
Root: HKCU; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "spitefy"; ValueData: "Software\spitefy\Capabilities"; Flags: uninsdeletevalue; Tasks: spotifyuri

[UninstallDelete]
Type: files; Name: "{app}\spitefy.exe.old"
Type: files; Name: "{app}\spite-cli.exe.old"

[Run]
Filename: "{app}\spitefy.exe"; Description: "{cm:LaunchProgram,spitefy}"; Flags: nowait postinstall skipifsilent
