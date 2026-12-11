#ifndef AppVersion
  #define AppVersion "1.16.0"
#endif
#ifndef LauncherExe
  #error LauncherExe must be set to the Windows release executable
#endif
#ifndef PackageSuffix
  #define PackageSuffix ""
#endif

[Setup]
AppId=Definitive-SMR-Launcher
AppName=Definitive SMR Launcher
AppVersion={#AppVersion}
AppPublisher=ageekhere
AppCopyright=Copyright ageekhere
AppPublisherURL=https://github.com/ageekhere/Definitive-SMR-Launcher
DefaultDirName={localappdata}\Programs\Definitive SMR Launcher
DefaultGroupName=Definitive SMR Launcher
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
SourceDir={#SourcePath}..
OutputDir={#SourcePath}..\releases
OutputBaseFilename=Definitive-SMR-Launcher-Setup-{#AppVersion}-x64{#PackageSuffix}
SetupIconFile=assets\icon.ico
UninstallDisplayIcon={app}\Definitive-SMR-Launcher.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no

[Files]
Source: "{#LauncherExe}"; DestDir: "{app}"; DestName: "Definitive-SMR-Launcher.exe"; Flags: ignoreversion
Source: "assets\runtime\WebView2Loader.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "assets\lang\*"; DestDir: "{app}\assets\lang"; Flags: ignoreversion
Source: "assets\piper\*"; DestDir: "{app}\assets\piper"; Flags: ignoreversion recursesubdirs createallsubdirs

[INI]
Filename: "{app}\installed.ini"; Section: "Installer"; Key: "Version"; String: "{#AppVersion}"; Flags: uninsdeletesection

[Icons]
Name: "{group}\Definitive SMR Launcher"; Filename: "{app}\Definitive-SMR-Launcher.exe"

[Run]
Filename: "{app}\Definitive-SMR-Launcher.exe"; Description: "Open Definitive SMR Launcher"; Flags: nowait postinstall skipifsilent
Filename: "{app}\Definitive-SMR-Launcher.exe"; Flags: nowait skipifnotsilent; Check: IsUpdate

[Code]
function IsUpdate: Boolean;
var
  I: Integer;
begin
  Result := False;
  for I := 1 to ParamCount do
    if CompareText(ParamStr(I), '/UPDATE') = 0 then
      Result := True;
end;

