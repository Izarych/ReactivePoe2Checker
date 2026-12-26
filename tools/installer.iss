#define Name "Reactive PoE2 Checker"
#define Exe "ReactivePoe2Checker.exe"
#define Repo "https://github.com/Izarych/ReactivePoe2Checker"
#define Mutex "Local\ReactivePoe2Checker"

[Setup]
AppId=Izarych.ReactivePoe2Checker
AppName={#Name}
AppVersion={#Version}
VersionInfoVersion={#Version}.0
VersionInfoProductVersion={#Version}.0
AppPublisher=Izarych
AppPublisherURL={#Repo}
AppUpdatesURL={#Repo}/releases/latest
AppSupportURL={#Repo}/issues
DefaultDirName={localappdata}\Programs\ReactivePoe2Checker
DefaultGroupName={#Name}
PrivilegesRequired=lowest
SetupArchitecture=x64
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
AppMutex={#Mutex}
SetupMutex=Local\ReactivePoe2CheckerSetup
CloseApplications=no
RestartApplications=no
DisableProgramGroupPage=yes
DisableWelcomePage=no
WizardStyle=modern dark
WizardImageFile=..\assets\wizard.png
WizardSmallImageFile=..\assets\mark.png
SetupIconFile=..\assets\mark.ico
UninstallDisplayIcon={app}\{#Exe}
OutputDir=..\dist
OutputBaseFilename=ReactivePoe2Checker-Setup
Compression=lzma2/fast
SolidCompression=yes

[Languages]
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "..\dist\{#Exe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\data\NOTICE.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\market\index.json"; DestDir: "{app}\market"; Flags: ignoreversion
Source: "..\market\*.gz"; DestDir: "{app}\market"; Flags: ignoreversion nocompression

[Icons]
Name: "{userprograms}\{#Name}"; Filename: "{app}\{#Exe}"; WorkingDir: "{app}"
Name: "{userdesktop}\{#Name}"; Filename: "{app}\{#Exe}"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#Exe}"; Description: "{cm:LaunchProgram,{#Name}}"; Flags: nowait postinstall skipifsilent
Filename: "{app}\{#Exe}"; Parameters: "--updated"; Flags: nowait; Check: Updating

[UninstallDelete]
Type: files; Name: "{app}\.reactive-setup.exe"
Type: filesandordirs; Name: "{app}\market\cache"
Type: dirifempty; Name: "{app}\market"

[Code]
function Updating: Boolean;
begin
  Result := WizardSilent and (ExpandConstant('{param:UPDATE|0}') = '1');
end;

function InitializeSetup: Boolean;
var
  I: Integer;
begin
  { The app starts the verified installer before it exits. Give it time to
    release its mutex before Setup checks AppMutex and replaces the EXE. }
  if Updating then
    for I := 1 to 150 do begin
      if not CheckForMutexes('{#Mutex}') then Break;
      Sleep(100);
    end;
  Result := True;
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Command: String;
begin
  if (Step = usPostUninstall) and
    RegQueryStringValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run',
      'ReactivePoe2Checker', Command) and
    (CompareText(RemoveQuotes(Command), ExpandConstant('{app}\{#Exe}')) = 0) then
    RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run',
      'ReactivePoe2Checker');
end;
