[Setup]
AppId=cy.hexor.ra2-rs.playtest
AppName=ra2-rs Playtest
AppVersion={#ReleaseVersion}
DefaultDirName={localappdata}\Programs\ra2-rs-playtest
DefaultGroupName=ra2-rs Playtest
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

[Icons]
Name: "{group}\ra2-rs Playtest"; Filename: "{app}\ra2-rs.exe"; WorkingDir: "{app}"

[Run]
Filename: "{app}\ra2-rs.exe"; Description: "Launch ra2-rs Playtest"; Flags: nowait postinstall skipifsilent
