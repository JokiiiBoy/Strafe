; STRAFE installer for Windows (Inno Setup 6).
; Built by packaging/build-windows.sh (Linux, via Wine) or the release workflow.
;   iscc /DVersion=0.2.0 /DStage=path\to\staged\files /DOutDir=path\to\dist strafe.iss

#ifndef Version
  #define Version "0.0.0"
#endif
#ifndef Stage
  #define Stage "..\..\dist\stage-windows"
#endif
#ifndef OutDir
  #define OutDir "..\..\dist"
#endif

[Setup]
AppId={{6F1E2B7A-5C3D-4E8F-9A21-57524146455F}
AppName=STRAFE
AppVersion={#Version}
AppVerName=STRAFE {#Version}
AppPublisher=STRAFE
AppComments=Fast multiplayer FPS: bhop, surf, trickshots
DefaultDirName={autopf}\STRAFE
DefaultGroupName=STRAFE
DisableProgramGroupPage=yes
; Per-user install (no admin prompt). The folder stays writable, which the
; dedicated server needs for bans, demos and logs.
PrivilegesRequired=lowest
OutputDir={#OutDir}
OutputBaseFilename=strafe-{#Version}-windows-x64-setup
SetupIconFile=..\strafe.ico
UninstallDisplayIcon={app}\strafe.exe
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
LicenseFile={#Stage}\LICENSE.txt

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "{#Stage}\strafe.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Stage}\*.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Stage}\*.md"; DestDir: "{app}"; Flags: ignoreversion
; Configs and scripts players may edit: don't overwrite their changes on upgrade.
Source: "{#Stage}\deploy\*"; DestDir: "{app}\deploy"; Flags: onlyifdoesntexist recursesubdirs
Source: "{#Stage}\plugins\*"; DestDir: "{app}\plugins"; Flags: onlyifdoesntexist recursesubdirs
Source: "{#Stage}\mods\*"; DestDir: "{app}\mods"; Flags: onlyifdoesntexist recursesubdirs
Source: "{#Stage}\maps\*"; DestDir: "{app}\maps"; Flags: ignoreversion recursesubdirs
Source: "{#Stage}\hud-examples\*"; DestDir: "{app}\hud-examples"; Flags: ignoreversion recursesubdirs

[Icons]
; The launcher installs updates from GitHub, then starts the game.
Name: "{group}\STRAFE"; Filename: "{app}\strafe.exe"; Parameters: "--launcher"; WorkingDir: "{app}"
Name: "{group}\STRAFE Dedicated Server"; Filename: "{app}\strafe.exe"; Parameters: "--server --config ""{app}\deploy\server.cfg"""; WorkingDir: "{app}"
Name: "{group}\Uninstall STRAFE"; Filename: "{uninstallexe}"
Name: "{autodesktop}\STRAFE"; Filename: "{app}\strafe.exe"; Parameters: "--launcher"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\strafe.exe"; Parameters: "--launcher"; Description: "{cm:LaunchProgram,STRAFE}"; WorkingDir: "{app}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; Files the game creates next to itself.
Type: files; Name: "{app}\bans.txt"
Type: files; Name: "{app}\anticheat.log"
Type: filesandordirs; Name: "{app}\demos"
; Left behind by the launcher's updates.
Type: files; Name: "{app}\strafe.exe.old"
Type: filesandordirs; Name: "{app}\.update"
