[Setup]
AppId={{6F1B7C1E-6D0B-4C55-9C43-9B7E1C1A7F21}
AppName=Toolbox
AppVersion={#Version}
DefaultDirName={localappdata}\Programs\Toolbox
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=Toolbox-Setup
SetupIconFile=..\assets\toolbox.ico
UninstallDisplayIcon={app}\toolbox.ico
CloseApplications=force
RestartApplications=no

[Files]
Source: "..\target\release\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs; Excludes: "\build,\deps,\examples,\incremental,\.fingerprint,*.d,*.pdb,.cargo-lock"
Source: "..\assets\toolbox.ico"; DestDir: "{app}"

[Icons]
Name: "{userprograms}\Toolbox"; Filename: "{app}\toolbox.exe"; IconFilename: "{app}\toolbox.ico"

[Registry]
; Autostart-Eintrag (legt die App selbst an) beim Deinstallieren entfernen.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueName: "Toolbox"; ValueType: none; Flags: uninsdeletevalue dontcreatekey

[Run]
Filename: "{app}\toolbox.exe"; Description: "Toolbox starten"; Flags: nowait postinstall skipifsilent
; Nach einem Auto-Update wieder starten.
Filename: "{app}\toolbox.exe"; Parameters: "{param:relaunchargs|}"; Flags: nowait; Check: WizardSilent
