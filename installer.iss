; 藏器（Armory）Inno Setup 安装脚本
; 编译：ISCC.exe installer.iss   （需先执行 cargo build --release）

#define MyAppName "藏器"
#define MyAppVersion "1.21.30"
#define MyAppPublisher "JEDI-LEROY"
#define MyAppExeName "software-hub.exe"

[Setup]
AppId={{8E2F6B3A-3F1C-4D1B-9A57-5B0B8B7A6C11}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
DefaultDirName={autopf}\Armory
DefaultGroupName={#MyAppName}
; 始终显示「选择目标位置」页（包括覆盖升级时），让用户自选安装目录
DisableDirPage=no
; 升级时默认沿用上次的安装目录（UsePreviousAppDir 默认即 yes，这里显式写清）
UsePreviousAppDir=yes
UsePreviousGroup=yes
UsePreviousTasks=yes
DisableWelcomePage=no
DisableReadyPage=no
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir=dist
OutputBaseFilename=Armory-Setup-{#MyAppVersion}
SetupIconFile=assets\icon.ico
; 安装向导品牌图（tools\make_wizard_images.py 生成）：左侧大图（欢迎/完成页）+ 右上角小图，按 DPI 各出一份（Inno 6.6+ 图像区尺寸）
; 不设置时 Inno 会显示默认的「纸箱+光盘」占位图
WizardImageFile=assets\wizard\wizard_image_100.png,assets\wizard\wizard_image_125.png,assets\wizard\wizard_image_150.png,assets\wizard\wizard_image_175.png,assets\wizard\wizard_image_200.png
WizardSmallImageFile=assets\wizard\wizard_small_100.png,assets\wizard\wizard_small_125.png,assets\wizard\wizard_small_150.png,assets\wizard\wizard_small_175.png,assets\wizard\wizard_small_200.png
UninstallDisplayIcon={app}\{#MyAppExeName}
UninstallDisplayName={#MyAppName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
CloseApplications=yes
RestartApplications=no
VersionInfoVersion=1.21.30.0
VersionInfoProductName={#MyAppName}
VersionInfoDescription={#MyAppName} - 本地软件环境清单与一键安装/更新

[Languages]
#if FileExists(AddBackslash(SourcePath) + "assets\ChineseSimplified.isl")
Name: "chs"; MessagesFile: "assets\ChineseSimplified.isl"
#elif FileExists(AddBackslash(CompilerPath) + "Languages\ChineseSimplified.isl")
Name: "chs"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"
#else
Name: "en"; MessagesFile: "compiler:Default.isl"
#endif

[Tasks]
Name: "desktopicon"; Description: "创建桌面快捷方式"; GroupDescription: "附加任务："; Flags: checkedonce
Name: "startup"; Description: "开机自启动（登录 Windows 时自动启动 {#MyAppName}）"; GroupDescription: "附加任务："; Flags: unchecked

[Files]
Source: "target\release\software-hub.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"
Name: "{group}\卸载 {#MyAppName}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon
Name: "{userstartup}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: startup

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "立即打开 {#MyAppName}"; Flags: nowait postinstall skipifsilent

[Registry]
; 安装目录标记：供其他家族的安装包（MSI）与下次安装识别现有安装位置
Root: HKCU; Subkey: "Software\Armory"; ValueType: string; ValueName: "InstallDir"; ValueData: "{app}"; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Armory"; ValueType: string; ValueName: "Version"; ValueData: "{#MyAppVersion}"; Flags: uninsdeletevalue

[UninstallDelete]
Type: filesandordirs; Name: "{app}"

[Code]
function ReadStr(Root: Integer; const SubKey, Name: String): String;
var
  V: String;
begin
  if RegQueryStringValue(Root, SubKey, Name, V) then
    Result := V
  else
    Result := '';
end;

// 默认安装目录沿用旧版安装位置：Inno 自身的 UsePreviousAppDir 在提权/非提权切换时
// 可能读不到另一注册表视图里的记录，这里再直接查 HKCU / HKLM 的 Inno 卸载项兜底。
function ReadPrevInnoDir(Root: Integer; const SubKey: String): String;
var
  V: String;
begin
  Result := '';
  if RegQueryStringValue(Root, SubKey, 'Inno Setup: App Path', V) then
    Result := V;
end;

function DirExeVer(const Dir: String; var MS, LS: Cardinal): Boolean;
begin
  Result := (Dir <> '') and GetVersionNumbers(AddBackslash(Dir) + '{#MyAppExeName}', MS, LS);
end;

// 找出旧的 MSI 版藏器（返回 ProductCode {GUID}）：安装前静默卸载，避免两份安装并存
function FindLegacyMsi(Root: Integer): String;
var
  Names: TArrayOfString;
  i: Integer;
  Sub, Name: String;
  WI: Cardinal;
begin
  Result := '';
  if not RegGetSubkeyNames(Root, 'Software\Microsoft\Windows\CurrentVersion\Uninstall', Names) then
    exit;
  for i := 0 to GetArrayLength(Names) - 1 do begin
    Sub := 'Software\Microsoft\Windows\CurrentVersion\Uninstall\' + Names[i];
    if RegQueryDWordValue(Root, Sub, 'WindowsInstaller', WI) and (WI = 1) then begin
      Name := ReadStr(Root, Sub, 'DisplayName');
      if (Name = '藏器') or (Name = '藏器 · Armory') then begin
        Result := Names[i];
        exit;
      end;
    end;
  end;
end;

procedure InitializeWizard();
var
  Prev, Marker, Best: String;
  PrevMS, PrevLS, CurMS, CurLS: Cardinal;
begin
  // 命令行显式指定 /DIR= 时尊重命令行
  if ExpandConstant('{param:DIR|}') <> '' then
    exit;
  Prev := ReadPrevInnoDir(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{8E2F6B3A-3F1C-4D1B-9A57-5B0B8B7A6C11}_is1');
  if (Prev = '') or not DirExists(Prev) then
    Prev := ReadPrevInnoDir(HKLM, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{8E2F6B3A-3F1C-4D1B-9A57-5B0B8B7A6C11}_is1');
  if (Prev <> '') and not DirExists(Prev) then
    Prev := '';
  // MSI 版藏器（1.18.8 起）写入的安装目录标记
  Marker := ReadStr(HKLM, 'Software\Armory', 'InstallDir');
  if (Marker = '') or not DirExists(Marker) then
    Marker := ReadStr(HKCU, 'Software\Armory', 'InstallDir');
  if (Marker <> '') and not DirExists(Marker) then
    Marker := '';
  Best := Prev;
  // 两边都有：优先沿用 exe 版本更新（也就是最近安装）的那份
  if (Marker <> '') and (Prev <> '') and (Marker <> Prev) then begin
    if DirExeVer(Marker, CurMS, CurLS) and DirExeVer(Prev, PrevMS, PrevLS) then begin
      if (CurMS > PrevMS) or ((CurMS = PrevMS) and (CurLS > PrevLS)) then
        Best := Marker;
    end else if Prev = '' then
      Best := Marker;
  end else if Best = '' then
    Best := Marker;
  if Best <> '' then
    WizardForm.DirEdit.Text := Best;
end;

// 安装开始前：先让正在运行的旧版藏器优雅退出 → 兜底强制结束残留实例（含旧 MSI 版/其他目录）
// → 静默卸载旧的 MSI 版藏器，确保是真正的覆盖升级且应用和功能里不留重复条目
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ResultCode, ErrorCode: Integer;
  FlagPath, GUID: String;
begin
  Result := '';
  NeedsRestart := False;
  FlagPath := ExpandConstant('{userappdata}\SoftwareHub\quit_for_update.flag');
  ForceDirectories(ExpandConstant('{userappdata}\SoftwareHub'));
  SaveStringToFile(FlagPath, '1', False);
  Sleep(900);
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM software-hub.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Sleep(250);
  // 清掉退出标记，避免安装完成「立即打开」的新版一启动就自动退出
  DeleteFile(FlagPath);

  GUID := FindLegacyMsi(HKLM);
  if GUID = '' then
    GUID := FindLegacyMsi(HKLM32);
  if GUID = '' then
    GUID := FindLegacyMsi(HKCU);
  if GUID <> '' then begin
    Exec(ExpandConstant('{sys}\msiexec.exe'), '/x ' + GUID + ' /qn /norestart', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
    if ResultCode <> 0 then
      ShellExec('runas', ExpandConstant('{sys}\msiexec.exe'), '/x ' + GUID + ' /qn /norestart', '', SW_HIDE, ewWaitUntilTerminated, ErrorCode);
  end;
end;