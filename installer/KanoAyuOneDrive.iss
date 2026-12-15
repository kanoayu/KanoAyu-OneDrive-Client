; KanoAyu OneDrive Client - Dual Architecture Inno Setup Script (x64 / x86)
#define MyAppName "KanoAyu OneDrive Client"
#define MyAppVersion "1.0.0"
#define MyAppPublisher "KanoAyu Tools"
#define MyAppExeName "KanoAyuOneDrive.exe"

[Setup]
AppId={{8D4A92C1-4B6E-47F2-9A1D-7F3E5C8B21A0}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName=かのあゆTools
AllowNoIcons=yes
LicenseFile=..\LICENSE
InfoBeforeFile=..\Readme.txt
OutputDir=..\dist
OutputBaseFilename=KanoAyuOneDriveSetup
SetupIconFile=..\assets\icons\app_main.ico
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x86 x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
UninstallDisplayIcon={app}\{#MyAppExeName}

[Languages]
Name: "japanese"; MessagesFile: "compiler:Languages\Japanese.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "shellassoc"; Description: "ファイルオンデマンド (.odstub) および右クリックメニューをエクスプローラーへ登録する (推奨)"; GroupDescription: "OS連携設定:"
Name: "autostart"; Description: "OS起動時にタスクトレイへ自動常駐する"; GroupDescription: "OS連携設定:"; Flags: unchecked

[Files]
Source: "..\target\x86_64-pc-windows-msvc\release\{#MyAppExeName}"; DestDir: "{app}"; Check: Is64BitInstallMode; Flags: ignoreversion
Source: "..\target\i686-pc-windows-msvc\release\{#MyAppExeName}"; DestDir: "{app}"; Check: not Is64BitInstallMode; Flags: ignoreversion
Source: "..\Readme.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\THIRD_PARTY_NOTICES.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\scripts\uninstall_and_reset.bat"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\docs\*"; DestDir: "{app}\docs"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{userprograms}\かのあゆTools\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"
Name: "{userprograms}\かのあゆTools\{#MyAppName} Readme"; Filename: "{app}\Readme.txt"
Name: "{userprograms}\かのあゆTools\{#MyAppName} アンインストール・設定リセット"; Filename: "{app}\uninstall_and_reset.bat"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "KanoAyuOneDrive"; ValueData: """{app}\{#MyAppExeName}"" --background"; Tasks: autostart; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\.odstub"; ValueType: string; ValueName: ""; ValueData: "KanoAyu.OneDriveStub"; Tasks: shellassoc; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\KanoAyu.OneDriveStub"; ValueType: string; ValueName: ""; ValueData: "KanoAyu OneDrive オンラインファイル (.odstub)"; Tasks: shellassoc; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\KanoAyu.OneDriveStub\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\{#MyAppExeName}"",5"; Tasks: shellassoc; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\KanoAyu.OneDriveStub\shell\open"; ValueType: string; ValueName: ""; ValueData: "ダウンロードして開く (OneDrive)"; Tasks: shellassoc; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\KanoAyu.OneDriveStub\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#MyAppExeName}"" --open-stub ""%1"""; Tasks: shellassoc; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\KanoAyu.OneDriveStub\shell\pin"; ValueType: string; ValueName: ""; ValueData: "このデバイス上に常に保持する (OneDrive)"; Tasks: shellassoc; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\KanoAyu.OneDriveStub\shell\pin\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#MyAppExeName}"" --pin ""%1"""; Tasks: shellassoc; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\*\shell\KanoAyuOneDriveDehydrate"; ValueType: string; ValueName: ""; ValueData: "空き領域を増やす (OneDrive オンラインのみにする)"; Tasks: shellassoc; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\*\shell\KanoAyuOneDriveDehydrate\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#MyAppExeName}"" --dehydrate ""%1"""; Tasks: shellassoc; Flags: uninsdeletekey

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{app}\{#MyAppExeName}"; Parameters: "--unregister-shell"; Flags: runhidden; RunOnceId: "UnregKanoAyuOneDriveShell"
