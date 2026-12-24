; 小纸条 安装程序脚本（Inno Setup）
;
; 一般通过 scripts\package.cmd 调用：
;   ISCC.exe /DAppVersion=1.2.3 installer\xiaozhitiao.iss
; 也可以不带 /DAppVersion，直接编译（版本号默认为 0.1.0）。

#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif

#define AppName "小纸条"
#define AppPublisher "xarzhi"
#define AppExeName "xiaozhitiao.exe"
#define AppURL "https://github.com/xarzhi/LittleNotes"
#define AppIdValue "{{B3E7C2A4-6D1F-4F7B-9C35-2A8E5D9041F6}"

[Setup]
AppId={#AppIdValue}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppURL}
AppSupportURL={#AppURL}
AppUpdatesURL={#AppURL}
VersionInfoVersion={#AppVersion}
VersionInfoProductVersion={#AppVersion}
VersionInfoProductName={#AppName}
VersionInfoCompany={#AppPublisher}
VersionInfoDescription={#AppName} 安装程序
VersionInfoOriginalFileName=LittleNotes-Setup-{#AppVersion}.exe
DefaultDirName={autopf}\小纸条
DefaultGroupName=小纸条
DisableProgramGroupPage=yes
; 按当前用户安装到 %LOCALAPPDATA%\Programs\小纸条，无需管理员权限
PrivilegesRequired=lowest
OutputDir=..\dist
OutputBaseFilename=LittleNotes-Setup-{#AppVersion}
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\{#AppExeName}
UninstallDisplayName={#AppName}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes
RestartApplications=no
ShowLanguageDialog=no

[Languages]
Name: "chinesesimplified"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "创建桌面快捷方式"; GroupDescription: "附加任务："; Flags: checkedonce

[Files]
Source: "..\target\release\{#AppExeName}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExeName}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExeName}"; Description: "立即运行 {#AppName}"; Flags: nowait postinstall skipifsilent
