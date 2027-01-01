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

[InstallDelete]
; MetaTrader's scripts moved into plugins\metatrader. An old one left behind would
; still answer a configuration that names its full path. Drop this once no
; release before the move is installed anywhere.
Type: files; Name: "{app}\bridge\mt5\*.py"
Type: files; Name: "{app}\bridge\mt5\*.mq5"
Type: files; Name: "{app}\bridge\mt5\*.md"
Type: filesandordirs; Name: "{app}\bridge\mt5\__pycache__"
Type: dirifempty; Name: "{app}\bridge\mt5"
Type: dirifempty; Name: "{app}\bridge"
Type: files; Name: "{app}\tools\mt5\export_session.py"
Type: filesandordirs; Name: "{app}\tools\mt5\__pycache__"
Type: dirifempty; Name: "{app}\tools\mt5"
Type: dirifempty; Name: "{app}\tools"

[Icons]
; The app reads quantick.toml and writes config\ and indicators\ in its working directory.
Name: "{userprograms}\Quantick"; Filename: "{app}\quantick-app.exe"; WorkingDir: "{app}"

[UninstallDelete]
; Python's bytecode for the bridge. The user's own files stay.
Type: filesandordirs; Name: "{app}\plugins\metatrader\bridge\__pycache__"
Type: filesandordirs; Name: "{app}\plugins\metatrader\tools\__pycache__"
