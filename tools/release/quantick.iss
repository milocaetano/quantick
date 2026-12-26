; Inno Setup script: a per-user installer over the folder release.yml also zips.
; ISCC /DVersion=<x.y.z> /DPackageDir=<absolute folder> quantick.iss

[Setup]
AppId=Quantick
AppName=Quantick
AppVersion={#Version}
AppPublisher=Quantick
; No administrator rights: everything goes under the user's profile.
PrivilegesRequired=lowest
DefaultDirName={userpf}\Quantick
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
SetupIconFile=..\..\crates\ui-egui\assets\icon.ico
UninstallDisplayIcon={app}\quantick-app.exe
SolidCompression=yes
WizardStyle=modern

[Files]
Source: "{#PackageDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[Icons]
; The app reads quantick.toml and writes config\ and indicators\ in its working directory.
Name: "{userprograms}\Quantick"; Filename: "{app}\quantick-app.exe"; WorkingDir: "{app}"

[UninstallDelete]
; Python's bytecode for the bridge. The user's own files stay.
Type: filesandordirs; Name: "{app}\bridge\mt5\__pycache__"
