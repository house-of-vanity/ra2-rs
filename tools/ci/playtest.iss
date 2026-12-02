[Setup]
AppId=cy.hexor.ra2-rs.playtest
AppName=BobotArena2
AppVersion={#ReleaseVersion}
DefaultDirName={localappdata}\Programs\ra2-rs-playtest
DefaultGroupName=BobotArena2
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputBaseFilename=ra2-rs-{#ReleaseVersion}-windows-x86_64-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
UninstallDisplayIcon={app}\ra2-rs.exe

[Files]
Source: "{#GameDir}\*"; DestDir: "{app}"; Excludes: "Teams\*"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "{#GameDir}\Teams\*"; DestDir: "{app}\Teams"; Flags: onlyifdoesntexist uninsneveruninstall recursesubdirs createallsubdirs

[InstallDelete]
Type: files; Name: "{userprograms}\ra2-rs Playtest\ra2-rs Playtest.lnk"
Type: dirifempty; Name: "{userprograms}\ra2-rs Playtest"

[Icons]
Name: "{group}\BobotArena2"; Filename: "{app}\ra2-rs.exe"; WorkingDir: "{app}"

[Run]
Filename: "{app}\ra2-rs.exe"; Description: "Launch BobotArena2"; Flags: nowait postinstall skipifsilent
