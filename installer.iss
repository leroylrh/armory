; 藏器（Armory）Inno Setup 安装脚本
; 编译：ISCC.exe installer.iss   （需先执行 cargo build --release）

#define MyAppName "藏器"
#define MyAppVersion "1.18.5"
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
OutputBaseFilename=藏器-Setup-{#MyAppVersion}
SetupIconFile=assets\icon.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
UninstallDisplayName={#MyAppName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
CloseApplications=yes
VersionInfoVersion=1.18.5.0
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

[UninstallDelete]
Type: filesandordirs; Name: "{app}"

[Code]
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

procedure InitializeWizard();
var
  Prev: String;
begin
  // 命令行显式指定 /DIR= 时尊重命令行
  if ExpandConstant('{param:DIR|}') <> '' then
    exit;
  Prev := ReadPrevInnoDir(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{8E2F6B3A-3F1C-4D1B-9A57-5B0B8B7A6C11}_is1');
  if Prev = '' then
    Prev := ReadPrevInnoDir(HKLM, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{8E2F6B3A-3F1C-4D1B-9A57-5B0B8B7A6C11}_is1');
  if (Prev <> '') and DirExists(Prev) then
    WizardForm.DirEdit.Text := Prev;
end;