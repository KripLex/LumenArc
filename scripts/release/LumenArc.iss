; Compiled by installer.ps1 from a dedicated staging directory.
#define Product "晨昏线 · LumenArc"
#define Homepage "https://github.com/KripLex/LumenArc"
#define Program "LumenArc.exe"
#define Mutexes "Local\Solume.Host.false,Local\Solume.UI.false,Local\Solume.RefreshWorker.false,Local\Solume.BrightnessWorker.false"
#define RunKey "Software\Microsoft\Windows\CurrentVersion\Run"

[Setup]
Uninstallable=not IsUpdateStage
CreateUninstallRegKey=not IsUpdateStage
AppId=KripLex.LumenArc
AppName={#Product}
AppVersion={#AppVersion}
AppPublisher=KripLex
AppPublisherURL={#Homepage}
AppSupportURL={#Homepage}/issues
AppUpdatesURL={#Homepage}/releases/latest
VersionInfoCompany=KripLex
VersionInfoDescription={#Product} Setup
VersionInfoProductName={#Product}
VersionInfoVersion={#AppVersion}.0
VersionInfoProductTextVersion={#AppVersion}
DefaultDirName={localappdata}\Programs\LumenArc
PrivilegesRequired=lowest
SetupArchitecture=x64
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.22000
DisableProgramGroupPage=yes
DisableDirPage=auto
DisableWelcomePage=no
WizardStyle=modern dynamic
SetupIconFile=LumenArc.ico
UninstallDisplayIcon={app}\{#Program}
AppMutex={#Mutexes}
CloseApplications=no
RestartApplications=no
Compression=lzma2/max
SolidCompression=yes
OutputBaseFilename=LumenArc-{#AppVersion}-Setup-x64
SignedUninstaller=no

[Languages]
Name: "zhCN"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"
Name: "en"; MessagesFile: "compiler:Default.isl"

[Messages]
zhCN.WelcomeLabel2=将为当前用户安装 [name/ver]。%n%n安装后可从开始菜单打开晨昏线，设置颜色、显示、电源与外设计划。升级会保留已有计划和设备备份。%n%n如果正在使用便携版，请先从托盘退出。安装后请使用开始菜单中的版本。
zhCN.SetupAppRunningError=晨昏线仍在运行。请先完成或撤销屏幕试用，再从托盘菜单选择“退出程序”，然后点击“确定”重试。
zhCN.UninstallAppRunningError=晨昏线尚未退出。请处理未保存的更改，等待设备操作结束。如有其他版本在运行，请从托盘退出后重试。
zhCN.ConfirmUninstall=确定退出并卸载 %1 吗？%n%n卸载将保留设置、记录和设备备份。若要恢复启用计划前的系统设置，请先取消卸载并在应用内恢复原值。
en.SetupAppRunningError=Finish any display trial and exit LumenArc from the system tray before retrying.
en.UninstallAppRunningError=Resolve any unsaved changes and finish pending device operations. Exit any other running copy from the tray before retrying.
en.ConfirmUninstall=Close and uninstall %1? Settings, history and device backups will be kept. To restore original system settings first, cancel and use the restore options in LumenArc.

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "{#Program}"; DestDir: "{app}"; Flags: ignoreversion
Source: "LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "NOTICE"; DestDir: "{app}"; Flags: ignoreversion
Source: "LICENSE-LUCIDE"; DestDir: "{app}"; Flags: ignoreversion
Source: "LumenArc-source.zip"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\{#Product}"; Filename: "{app}\{#Program}"; WorkingDir: "{app}"; Check: not IsUpdateStage
Name: "{userdesktop}\{#Product}"; Filename: "{app}\{#Program}"; WorkingDir: "{app}"; Tasks: desktopicon; Check: not IsUpdateStage

[Run]
Filename: "{app}\{#Program}"; Description: "{cm:LaunchProgram,{#Product}}"; Flags: nowait postinstall skipifsilent; Check: not IsUpdateStage

[Code]
function IsUpdateStage: Boolean;
begin
  Result := ExpandConstant('{param:LUMENARCSTAGE|0}') = '1';
end;

// Runs after confirmation, before Inno checks AppMutex. Keep that check as
// the final veto when a draft, a device worker or a different copy remains.
procedure RequestAppExit;
var
  ExitCode, Attempt: Integer;
  ProgramPath: String;
begin
  if not CheckForMutexes('{#Mutexes}') then Exit;
  ProgramPath := ExpandConstant('{app}\{#Program}');
  if not FileExists(ProgramPath) then Exit;
  if not Exec(ProgramPath, '--quit-for-uninstall', ExpandConstant('{app}'),
      SW_HIDE, ewWaitUntilTerminated, ExitCode) then Exit;
  if ExitCode <> 0 then Exit;
  for Attempt := 1 to 200 do begin
    if not CheckForMutexes('{#Mutexes}') then Exit;
    Sleep(100);
  end;
end;

// Only remove the exact command registered by this installation.
// A portable copy may now own the user's login preference.
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Command, Expected: String;
begin
  if CurUninstallStep = usAppMutexCheck then RequestAppExit;
  if CurUninstallStep = usPostUninstall then begin
    Expected := '"' + ExpandConstant('{app}\{#Program}') + '" --background';
    if RegQueryStringValue(HKCU, '{#RunKey}', 'LumenArc', Command) then
      if CompareText(Command, Expected) = 0 then
        if not RegDeleteValue(HKCU, '{#RunKey}', 'LumenArc') then
          Log('Could not remove LumenArc login entry');
  end;
end;
