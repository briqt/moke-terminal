; Copyright (C) 2026 郑州墨客智能科技有限公司
; SPDX-License-Identifier: GPL-3.0-or-later
;
; ISCC /DAppVersion=<version> /DAppArch=<x64|arm64> /DPayloadDir=<absolute path> moke-terminal.iss
; Place Files/Languages/ChineseSimplified.isl from jrsoftware/issrc at
; 6ef32198ef1f7b7b375cd4b6b90896c2a58eb4c2 next to this script.

#include "package.iss"
#define Product "Moke Terminal"
#define Identity "com.mokelabs.terminal"
#define Binary "MokeTerminal.exe"

#if GetStringFileInfo(PayloadDir + "\" + Binary, "ProductVersion") != AppVersion
  #error AppVersion must match the application product version
#endif

#if LowerCase(GetSHA256OfFile(SourcePath + "ChineseSimplified.isl")) != "e0b0b350e2245f3c5e65586dfe43d574f6e7f06f2261149aba284954b3fc9a8d"
  #error Unexpected Chinese language file
#endif

[Setup]
AppId={#Identity}
AppName={#Product}
AppVersion={#AppVersion}
AppPublisher={#Publisher}
AppPublisherURL={#Repository}
VersionInfoVersion={#GetVersionNumbersString(PayloadDir + "\" + Binary)}
VersionInfoTextVersion={#AppVersion}
VersionInfoProductTextVersion={#AppVersion}
VersionInfoProductName={#Product}
OutputBaseFilename=moke-terminal-v{#AppVersion}-windows-{#AppArch}-setup
#if AppArch == "arm64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#elif AppArch == "x64"
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
#else
  #error Unsupported Windows architecture
#endif
MinVersion=10.0.19041
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\{#Product}
ShowLanguageDialog=no
UsePreviousLanguage=yes
ChangesAssociations=yes
DisableDirPage=yes
DisableProgramGroupPage=yes
SetupIconFile={#PayloadDir}\Moke.ico
UninstallDisplayIcon={app}\{#Binary}
SetupMutex={#Identity}.setup
AppMutex={code:ApplicationMutex}
Uninstallable=not Updating
CreateUninstallRegKey=not Updating
CloseApplications=no
RestartApplications=no
WizardStyle=modern
Compression=lzma2/normal
LZMANumBlockThreads=1
SolidCompression=yes

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "zh"; MessagesFile: "ChineseSimplified.isl"

[LangOptions]
zh.DialogFontName=Microsoft YaHei UI
zh.WelcomeFontName=Microsoft YaHei UI

#if AppArch == "x64"
[Messages]
en.OnlyOnTheseArchitectures=This installer requires %1. On Windows on Arm, use the ARM64 installer.
zh.OnlyOnTheseArchitectures=此安装包适用于 %1。请在 ARM64 设备上使用 ARM64 安装包。
#endif

[CustomMessages]
en.DirectoryMenu=Add “Open in Moke Terminal” to the File Explorer context menu
zh.DirectoryMenu=在文件资源管理器右键菜单中添加「在 Moke Terminal 中打开」
en.OpenDirectory=Open in Moke Terminal
zh.OpenDirectory=在 Moke Terminal 中打开
zh.LaunchProgram=启动 %1

[Tasks]
Name: "directorymenu"; Description: "{cm:DirectoryMenu}"; Check: not Updating
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Icons]
Name: "{userprograms}\{#Product}"; Filename: "{app}\{#Binary}"; IconFilename: "{app}\{#Binary}"; AppUserModelID: "{#Identity}"; Check: not Updating
Name: "{userdesktop}\{#Product}"; Filename: "{app}\{#Binary}"; IconFilename: "{app}\{#Binary}"; AppUserModelID: "{#Identity}"; Check: not Updating; Tasks: desktopicon

[Files]
#ifdef InterruptTests
Source: "{#PayloadDir}\moke.files"; DestDir: "{code:Payload}"; Flags: ignoreversion uninsneveruninstall; AfterInstall: Interrupt('unpacking')
#else
Source: "{#PayloadDir}\moke.files"; DestDir: "{code:Payload}"; Flags: ignoreversion uninsneveruninstall
#endif
Source: "{#PayloadDir}\*"; Excludes: "\moke.files"; DestDir: "{code:Payload}"; Flags: ignoreversion recursesubdirs uninsneveruninstall

[InstallDelete]
Type: filesandordirs; Name: "{app}\new"; Check: RepairStage
Type: filesandordirs; Name: "{app}\old"; Check: RepairStage
Type: files; Name: "{app}\update.pending"; Check: RepairStage
Type: files; Name: "{app}\update.failed"; Check: not Updating

[Run]
Filename: "{app}\{#Binary}"; Description: "{cm:LaunchProgram,{#Product}}"; Flags: postinstall nowait skipifsilent; Check: not Updating

[UninstallDelete]
Type: filesandordirs; Name: "{app}\new"; Check: RepairStage
Type: filesandordirs; Name: "{app}\old"; Check: RepairStage
Type: files; Name: "{app}\update.pending"
Type: files; Name: "{app}\update\moke-terminal-v*-setup.exe"
Type: files; Name: "{app}\update\*.part"
Type: dirifempty; Name: "{app}\update"
Type: files; Name: "{app}\update.failed"

#include "update.iss"
