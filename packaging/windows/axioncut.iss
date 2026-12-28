; AxionCut Studio — Windows Setup Wizard (Inno Setup 6)
; Supports per-user installation (no admin rights required) OR all-users installation.

#ifndef MyAppVersion
  #define MyAppVersion "0.1.0"
#endif
#ifndef StagingDir
  #define StagingDir "..\..\dist\AxionCut-win64"
#endif
#ifndef OutputDir
  #define OutputDir "..\..\dist"
#endif

[Setup]
AppId={{3C9E2A71-6D14-4F8B-A2E5-94C80F31B627}
AppName=AxionCut Studio
AppVersion={#MyAppVersion}
AppVerName=AxionCut Studio {#MyAppVersion}
AppPublisher=BitDynamo (bitdynamo.com)
AppPublisherURL=https://bitdynamo.com
AppSupportURL=https://github.com/bitdynamo-website/axioncut/issues
AppUpdatesURL=https://github.com/bitdynamo-website/axioncut/releases
DefaultDirName={autopf}\AxionCut Studio
DefaultGroupName=AxionCut Studio
AllowNoIcons=yes
LicenseFile=..\LICENSE.txt
InfoAfterFile=..\THIRD_PARTY_LICENSES.txt
OutputDir={#OutputDir}
OutputBaseFilename=AxionCut-Setup-{#MyAppVersion}-win64
SetupIconFile={#StagingDir}\axioncut.ico
UninstallDisplayIcon={app}\axioncut.ico
UninstallDisplayName=AxionCut Studio {#MyAppVersion}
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
Name: "{group}\AxionCut Studio"; Filename: "{app}\axioncut.exe"; Parameters: "launch"; WorkingDir: "{app}"; IconFilename: "{app}\axioncut.ico"; Comment: "AxionCut Studio Pro GPU Video Editor starten"
Name: "{group}\AxionCut Studio (Terminal-Diagnose)"; Filename: "{app}\AxionCut Studio.cmd"; WorkingDir: "{app}"; IconFilename: "{app}\axioncut.ico"
Name: "{group}\{cm:UninstallProgram,AxionCut Studio}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\AxionCut Studio"; Filename: "{app}\axioncut.exe"; Parameters: "launch"; WorkingDir: "{app}"; IconFilename: "{app}\axioncut.ico"; Tasks: desktopicon

[Run]
Filename: "{app}\axioncut.exe"; Parameters: "launch"; Description: "AxionCut Studio jetzt starten"; Flags: nowait postinstall skipifsilent
