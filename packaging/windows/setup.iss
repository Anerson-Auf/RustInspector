#ifndef Version
  #error Version required
#endif
#ifndef Binary
  #error Binary required
#endif

[Setup]
AppId={{D487439B-712D-483A-A62B-AD509E3955FD}
AppName=RustInspector
AppVersion={#Version}
AppVerName=RustInspector
AppPublisher=Anerson-Auf
AppUpdatesURL=https://github.com/Anerson-Auf/RustInspector/releases
VersionInfoVersion={#Version}.0
DefaultDirName={localappdata}\Programs\RustInspector
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
DisableProgramGroupPage=yes
WizardStyle=modern
Compression=zip/3
OutputDir=..\..\target\installer
OutputBaseFilename=RustInspector-{#Version}-windows-x64-setup
SetupIconFile=..\..\assets\inspector.ico
UninstallDisplayIcon={app}\RustInspector.exe
CloseApplications=yes
RestartApplications=no
LanguageDetectionMethod=uilanguage

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Binary}"; DestDir: "{app}"; DestName: "RustInspector.exe"; Flags: ignoreversion
Source: "update-key.der"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\RustInspector"; Filename: "{app}\RustInspector.exe"
Name: "{autodesktop}\RustInspector"; Filename: "{app}\RustInspector.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\RustInspector.exe"; Description: "{cm:LaunchProgram,RustInspector}"; Flags: postinstall nowait skipifsilent