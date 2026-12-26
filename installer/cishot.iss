#define MyAppName "Cishot"
#define MyAppVersion "0.2.5"
#define MyAppPublisher "Rodiala"
#define MyAppExeName "cishot.exe"

[Setup]
AppId={{8F4C2A91-6D3B-4E12-9A7F-3C5E1B8D4F20}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
DefaultDirName={autopf}\{#MyAppName}
UsePreviousAppDir=no
DefaultGroupName={#MyAppName}
AllowNoIcons=yes
OutputDir=..\dist
OutputBaseFilename=Cishot-Setup-{#MyAppVersion}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
PrivilegesRequired=lowest
CloseApplications=yes
SetupIconFile=..\assets\cishot.ico
UninstallDisplayIcon={app}\cishot.ico

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[InstallDelete]
Type: files; Name: "{app}\cishoot.exe"
Type: files; Name: "{app}\cishoot.ico"
Type: files; Name: "{autodesktop}\Cishoot.lnk"
Type: files; Name: "{autoprograms}\Cishoot\Cishoot.lnk"
Type: files; Name: "{autoprograms}\Cishoot\Uninstall Cishoot.lnk"
Type: dirifempty; Name: "{autoprograms}\Cishoot"

[Files]
Source: "..\target\release\{#MyAppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\assets\cishot.ico"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\cishot.ico"
Name: "{group}\Uninstall {#MyAppName}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\cishot.ico"; Tasks: desktopicon

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent
Filename: "{app}\{#MyAppExeName}"; Flags: nowait skipifnotsilent; Check: ShouldLaunchAfterUpdate

[Code]
function ShouldLaunchAfterUpdate: Boolean;
begin
  Result := ExpandConstant('{param:LAUNCH|0}') = '1';
end;

function TaskExists(const TaskName: string): Boolean;
var
  ResultCode: Integer;
begin
  Result := Exec(ExpandConstant('{sys}\schtasks.exe'), '/Query /TN "' + TaskName + '"', '', SW_HIDE, ewWaitUntilTerminated, ResultCode) and (ResultCode = 0);
end;

function KillImageNeedsElevation(const ImageName: string): Boolean;
var
  ResultCode: Integer;
begin
  // taskkill exits 0 (killed), 128 (not found), or non-zero (e.g. 1 Access Denied for elevated app)
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM ' + ImageName, '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Result := (ResultCode <> 0) and (ResultCode <> 128);
end;

procedure StopRunningAppsAndLegacyTask;
var
  ResultCode: Integer;
  NeedElev: Boolean;
begin
  NeedElev := KillImageNeedsElevation('cishoot.exe');
  if KillImageNeedsElevation('cishot.exe') then
    NeedElev := True;

  RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', 'Cishoot');
  if TaskExists('Cishoot') then
  begin
    Exec(ExpandConstant('{sys}\schtasks.exe'), '/Delete /TN Cishoot /F', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
    if ResultCode <> 0 then
      NeedElev := True;
  end;

  if NeedElev then
  begin
    // One UAC prompt to stop elevated instances and delete the legacy Highest-privilege task.
    ShellExec(
      'runas',
      ExpandConstant('{cmd}'),
      '/C taskkill /F /IM cishoot.exe >nul 2>&1 & taskkill /F /IM cishot.exe >nul 2>&1 & schtasks /Delete /TN Cishoot /F >nul 2>&1',
      '',
      SW_HIDE,
      ewWaitUntilTerminated,
      ResultCode
    );
  end;

  Sleep(300);
end;

procedure CleanupLegacyAppDir(const DirPath: string);
var
  Base: string;
begin
  Base := AddBackslash(DirPath);
  if (CompareText(RemoveBackslashUnlessRoot(DirPath), RemoveBackslashUnlessRoot(ExpandConstant('{app}'))) <> 0) and
     DirExists(DirPath) and
     (FileExists(Base + 'cishoot.exe') or FileExists(Base + 'cishot.exe')) then
  begin
    DeleteFile(Base + 'cishoot.exe');
    DeleteFile(Base + 'cishoot.ico');
    DeleteFile(Base + 'cishot.exe');
    DeleteFile(Base + 'cishot.ico');
    DeleteFile(Base + 'unins000.exe');
    DeleteFile(Base + 'unins000.dat');
    RemoveDir(DirPath);
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  StopRunningAppsAndLegacyTask;
  Result := '';
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssInstall) or (CurStep = ssPostInstall) then
  begin
    CleanupLegacyAppDir(ExpandConstant('{localappdata}\Programs\Cishoot'));
    CleanupLegacyAppDir(ExpandConstant('{autopf}\Cishoot'));
  end;
end;
