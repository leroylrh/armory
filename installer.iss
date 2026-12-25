; 藏器（Armory）Inno Setup 安装脚本
; 编译：ISCC.exe installer.iss   （需先执行 cargo build --release）

#define MyAppName "藏器"
#define MyAppVersion "1.18.2"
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
VersionInfoVersion=1.18.2.0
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