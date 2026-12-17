; kuvert Windows installer (Inno Setup 6). Per-user: no admin prompt.
;   iscc /DAppVersion=0.1.0 /DOutputName=kuvert-v0.1.0-windows-x64-setup /O..\..\out kuvert.iss
; scripts/package-windows.ps1 builds the release binary and runs this.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef OutputName
  #define OutputName "kuvert-setup"
#endif

[Setup]
AppId={{6B0E4C1A-5D2F-4E8B-9A57-3C1D2F7E8B90}
AppName=kuvert
AppVersion={#AppVersion}
AppVerName=kuvert {#AppVersion}
AppPublisher=kuvert
VersionInfoVersion={#AppVersion}
VersionInfoProductName=kuvert
VersionInfoDescription=kuvert Setup
DefaultDirName={autopf}\kuvert
DefaultGroupName=kuvert
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=commandline
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputBaseFilename={#OutputName}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
UninstallDisplayIcon={app}\kuvert.exe
UninstallDisplayName=kuvert

[Languages]
Name: "japanese"; MessagesFile: "compiler:Languages\Japanese.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Files]
Source: "..\..\target\release\kuvert.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\..\target\THIRD_PARTY_NOTICES.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\kuvert"; Filename: "{app}\kuvert.exe"

[Run]
Filename: "{app}\kuvert.exe"; Description: "{cm:LaunchProgram,kuvert}"; Flags: nowait postinstall skipifsilent
