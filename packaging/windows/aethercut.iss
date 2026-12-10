; AetherCut Studio — Windows Setup Wizard (Inno Setup 6)
; Supports per-user installation (no admin rights required) OR all-users installation.

#ifndef MyAppVersion
  #define MyAppVersion "0.1.0"
#endif
#ifndef StagingDir
  #define StagingDir "..\..\dist\AetherCut-win64"
#endif
#ifndef OutputDir
  #define OutputDir "..\..\dist"
#endif

[Setup]
AppId={{8F64D6B9-2C3B-4A1E-9A55-7D22C6A5B801}
AppName=AetherCut Studio
AppVersion={#MyAppVersion}
AppVerName=AetherCut Studio {#MyAppVersion}
AppPublisher=AetherCut Studio
DefaultDirName={autopf}\AetherCut Studio
DefaultGroupName=AetherCut Studio
AllowNoIcons=yes
LicenseFile=..\LICENSE.txt
InfoAfterFile=..\THIRD_PARTY_LICENSES.txt
OutputDir={#OutputDir}
OutputBaseFilename=AetherCut-Setup-{#MyAppVersion}-win64
SetupIconFile={#StagingDir}\aethercut.ico
UninstallDisplayIcon={app}\aethercut.ico
UninstallDisplayName=AetherCut Studio {#MyAppVersion}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
CloseApplications=yes

[Languages]
Name: "german"; MessagesFile: "compiler:Languages\German.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "{#StagingDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\AetherCut Studio"; Filename: "{app}\aethercut.exe"; Parameters: "launch"; WorkingDir: "{app}"; IconFilename: "{app}\aethercut.ico"; Comment: "AetherCut Studio Pro GPU Video Editor starten"
Name: "{group}\AetherCut Studio (Terminal-Diagnose)"; Filename: "{app}\AetherCut Studio.cmd"; WorkingDir: "{app}"; IconFilename: "{app}\aethercut.ico"
Name: "{group}\{cm:UninstallProgram,AetherCut Studio}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\AetherCut Studio"; Filename: "{app}\aethercut.exe"; Parameters: "launch"; WorkingDir: "{app}"; IconFilename: "{app}\aethercut.ico"; Tasks: desktopicon

[Run]
Filename: "{app}\aethercut.exe"; Parameters: "launch"; Description: "AetherCut Studio jetzt starten"; Flags: nowait postinstall skipifsilent
