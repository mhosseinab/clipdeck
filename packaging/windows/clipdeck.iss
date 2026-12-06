; Per-user ClipDeck installer (no administrator rights, no runtime installs).
; Built by .github/workflows/release.yml:
;   ISCC /DAppVersion=X.Y.Z /DSourceDir=... /DIconFile=... /DOutputBase=... clipdeck.iss
#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif

[Setup]
AppId={{6F3C9E2A-0B7D-4C1E-9A55-3D2B8E4F7C10}
AppName=ClipDeck
AppVersion={#AppVersion}
AppPublisher=ClipDeck contributors
AppPublisherURL=https://github.com/mhosseinab/clipdeck
DefaultDirName={localappdata}\Programs\ClipDeck
DefaultGroupName=ClipDeck
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\..\dist
OutputBaseFilename={#OutputBase}
SetupIconFile={#IconFile}
UninstallDisplayIcon={app}\clipdeck.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
LicenseFile=..\..\LICENSE
CloseApplications=yes

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: recursesubdirs ignoreversion

[Icons]
Name: "{userprograms}\ClipDeck"; Filename: "{app}\clipdeck.exe"
Name: "{userdesktop}\ClipDeck"; Filename: "{app}\clipdeck.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\clipdeck.exe"; Description: "Start ClipDeck"; Flags: nowait postinstall skipifsilent

[UninstallRun]
; Stop a running daemon so its files can be removed. History stays in
; %APPDATA%\ClipDeck unless the user deletes it.
Filename: "{app}\clipdeck.exe"; Parameters: "quit"; Flags: runhidden; RunOnceId: "StopClipDeck"
