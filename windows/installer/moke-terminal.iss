; Copyright (C) 2026 briqt
; SPDX-License-Identifier: GPL-3.0-or-later
;
; ISCC /DAppVersion=<version> /DPayloadDir=<absolute path> moke-terminal.iss
; Place Files/Languages/ChineseSimplified.isl from jrsoftware/issrc at
; 6ef32198ef1f7b7b375cd4b6b90896c2a58eb4c2 next to this script.

#define Product "Moke Terminal"
#define Identity "com.mokelabs.terminal"
#define Binary "MokeTerminal.exe"
#define Manifest "SHA256SUMS"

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
AppPublisher=briqt
AppPublisherURL=https://github.com/briqt/moke-terminal
VersionInfoVersion={#GetVersionNumbersString(PayloadDir + "\" + Binary)}
VersionInfoTextVersion={#AppVersion}
VersionInfoProductTextVersion={#AppVersion}
VersionInfoProductName={#Product}
OutputBaseFilename=moke-terminal-v{#AppVersion}-windows-x64-setup
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19041
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\{#Product}
DisableDirPage=yes
DisableProgramGroupPage=yes
UninstallDisplayIcon={app}\{#Binary}
SetupMutex={#Identity}.setup
AppMutex={#Identity}.running
CloseApplications=no
RestartApplications=no
WizardStyle=modern
Compression=lzma2/normal
LZMANumBlockThreads=1
SolidCompression=yes

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "zh"; MessagesFile: "ChineseSimplified.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Icons]
Name: "{userprograms}\{#Product}"; Filename: "{app}\{#Binary}"; AppUserModelID: "{#Identity}"
Name: "{userdesktop}\{#Product}"; Filename: "{app}\{#Binary}"; AppUserModelID: "{#Identity}"; Tasks: desktopicon

[Files]
Source: "{#PayloadDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs; AfterInstall: RememberFile

[Code]
// Keep the old manifest only if it matches the previous installer. Its lines
// contain a SHA-256 digest, two spaces and a path relative to the program.
var
  Previous: TStringList;
  Installed: TStringList;

procedure RegisterPreviousData(PreviousDataKey: Integer);
begin
  SetPreviousData(PreviousDataKey, 'ManifestHash', '{#GetSHA256OfFile(PayloadDir + "\" + Manifest)}');
end;

procedure RememberFile;
begin
  Installed.Add(ExpandConstant(CurrentFileName));
end;

procedure RemoveObsoleteFiles;
var
  I: Integer;
  Root, Name, Path, Folder: String;
begin
  Root := AddBackslash(ExpandConstant('{app}'));
  if (Installed.Count = 0) or (Installed.IndexOf(Root + '{#Binary}') < 0) then
    Exit;
  for I := 0 to Previous.Count - 1 do begin
    Name := Copy(Previous[I], 67, MaxInt);
    StringChangeEx(Name, '/', '\', True);
    if (Name = '') or (Pos('..', Name) > 0) or (Pos(':', Name) > 0) then
      Continue;
    Path := Root + Name;
    if (Installed.IndexOf(Path) < 0) and FileExists(Path) and
       (CompareText(GetSHA256OfFile(Path), Copy(Previous[I], 1, 64)) = 0) then begin
      if DeleteFile(Path) then begin
        Folder := ExtractFileDir(Path);
        while (Length(Folder) > Length(Root)) and RemoveDir(Folder) do
          Folder := ExtractFileDir(Folder);
      end;
    end;
  end;
end;

procedure CurStepChanged(Step: TSetupStep);
var
  Manifest: AnsiString;
begin
  if Step = ssInstall then begin
    Installed := TStringList.Create;
    Previous := TStringList.Create;
    if LoadStringFromFile(ExpandConstant('{app}\{#Manifest}'), Manifest) and
       (CompareText(GetSHA256OfString(Manifest), GetPreviousData('ManifestHash', '')) = 0) then
      Previous.Text := UTF8Decode(Manifest);
  end else if Step = ssPostInstall then begin
    RemoveObsoleteFiles;
    Previous.Free;
    Installed.Free;
  end;
end;
