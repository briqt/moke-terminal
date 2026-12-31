; Copyright (C) 2026 郑州墨客智能科技有限公司
; SPDX-License-Identifier: GPL-3.0-or-later

; The normal install owns the shortcuts and uninstaller. An update extracts only
; the application payload. Do not touch the running copy until its window agrees.
[Code]
const
  Registration = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{#Identity}_is1';
  Inventory = 'moke.files';
  Running = '{#Identity}.running';
  BinaryName = '{#Binary}';
  Signaled = 0;
  TimedOut = 258;

type
  TMove = record
    Source, Destination: String;
  end;
  // Setup is a 32-bit process on both supported architectures.
  TStartup = record
    cb: Cardinal;
    Rest: array[0..15] of Cardinal;
  end;
  TChild = record
    ProcessHandle, ThreadHandle, ProcessId, ThreadId: Cardinal;
  end;
var
  Moves: array of TMove;
  Root, Stage, Backup, Ticket: String;
  Installed, Incoming: TStringList;
  Prepared, Consent, Ready: Cardinal;
  OwnStage, KeepStage: Boolean;
  FolderSelectionReady: Boolean;

function OpenEvent(Access: Cardinal; Inherit: Boolean; Name: String): Cardinal;
  external 'OpenEventW@kernel32.dll stdcall';
function SignalEvent(Event: Cardinal): Boolean;
  external 'SetEvent@kernel32.dll stdcall';
function WaitHandle(Handle, Timeout: Cardinal): Cardinal;
  external 'WaitForSingleObject@kernel32.dll stdcall';
function ReleaseHandle(Handle: Cardinal): Boolean;
  external 'CloseHandle@kernel32.dll stdcall';
function StartProcess(Path, Arguments: String; ProcessAttrs, ThreadAttrs: Cardinal;
  Inherit: Boolean; Flags, Env: Cardinal; WorkingDir: String;
  var Startup: TStartup; var Child: TChild): Boolean;
  external 'CreateProcessW@kernel32.dll stdcall';
function Attributes(Path: String): Cardinal;
  external 'GetFileAttributesW@kernel32.dll stdcall';

#ifdef InterruptTests
// This code exists only in a separate test installer. End this process without
// running cleanup handlers, leaving exactly the files present at this point.
procedure ExitForTest(Code: Cardinal);
  external 'ExitProcess@kernel32.dll stdcall';

procedure Interrupt(Point: String);
begin
  if ExpandConstant('{param:interrupt|}') = Point then ExitForTest(73);
end;
#endif

function Updating: Boolean;
var I: Integer;
begin
  Result := False;
  if IsUninstaller then exit;
  for I := 1 to ParamCount do
    if CompareText(ParamStr(I), '/update') = 0 then begin
      Result := True;
      exit;
    end;
end;

// A normal install can also target an existing folder. Never delete folders
// called new or old there unless this installation created a staging marker.
function RepairStage: Boolean;
begin
  Result := not Updating and FileExists(ExpandConstant('{app}\update.pending'));
end;

function ApplicationMutex(Param: String): String;
begin
  if Updating then Result := '' else Result := Running;
end;

function Payload(Param: String): String;
begin
  Result := ExpandConstant('{app}');
  if Updating then Result := Result + '\new';
end;

function EventName(Suffix: String): String;
begin
  Result := '{#Identity}.update.' + Ticket + '.' + Suffix;
end;

function InitializeSetup: Boolean;
var I: Integer;
begin
  Result := not Updating;
  if Result then exit;
  if not WizardSilent then exit;
  Ticket := ExpandConstant('{param:ticket|}');
  if Length(Ticket) <> 32 then exit;
  for I := 1 to Length(Ticket) do
    if Pos(Ticket[I], '0123456789abcdef') = 0 then exit;
  Prepared := OpenEvent(2, False, EventName('prepared'));
  Consent := OpenEvent($100000, False, EventName('consent'));
  Ready := OpenEvent($100000, False, EventName('ready'));
  Result := (Prepared <> 0) and (Consent <> 0) and (Ready <> 0);
end;

// Only relative paths below the install root may occur in an inventory. Never
// walk through a junction when removing files from a previous installation.
function ReadInventory(Base: String; Names: TStringList): Boolean;
var Lines: TArrayOfString; I: Integer; Name, Part: String;
begin
  Result := False;
  Names.Clear;
  if not LoadStringsFromFile(Base + Inventory, Lines) then exit;
  for I := 0 to GetArrayLength(Lines) - 1 do begin
    Name := Lines[I];
    if (Name = '') or (Pos(':', Name) <> 0) or (Pos('/', Name) <> 0) or
       (Pos('\\', '\' + Name + '\') <> 0) or (Pos('..', '\' + Name + '\') <> 0) or
       (Pos('\.\', '\' + Name + '\') <> 0) or (Pos('.\', Name + '\') <> 0) or
       (Pos(' \', Name + '\') <> 0) then exit;
    Part := Name;
    while Part <> '' do begin
      if FileOrDirExists(Base + Part) and ((Attributes(Base + Part) and $400) <> 0) then exit;
      Part := ExtractFileDir(Part);
    end;
    Names.Add(Name);
  end;
  Result := (Names.IndexOf(BinaryName) >= 0) and (Names.IndexOf(Inventory) >= 0);
end;

procedure TrimFolders(Base, Name: String);
var Folder: String;
begin
  Folder := ExtractFileDir(Name);
  while Folder <> '' do begin
    if not RemoveDir(Base + Folder) then break;
    Folder := ExtractFileDir(Folder);
  end;
end;

procedure RemoveRetired(Base: String; Before, After: TStringList);
var I: Integer; Name: String;
begin
  for I := 0 to Before.Count - 1 do begin
    Name := Before[I];
    if After.IndexOf(Name) < 0 then begin
      if FileExists(Base + Name) and not DeleteFile(Base + Name) then
        RaiseException('Cannot remove ' + Base + Name);
      TrimFolders(Base, Name);
    end;
  end;
end;

// Include a final path component so the backslash of a drive root
// cannot escape the closing quote in the process command line.
function VerbKey(Location: String): String;
begin
  Result := 'Software\Classes\' + Location + '\shell\{#Identity}';
end;

function VerbCommand(Argument: String): String;
begin
  Result := '"' + ExpandConstant('{app}\{#Binary}') + '" "' + Argument + '\."';
end;

function OwnsVerb(Location, Argument: String): Boolean;
var Current: String;
begin
  Result := RegQueryStringValue(HKCU, VerbKey(Location) + '\command', '', Current) and
            (CompareText(Current, VerbCommand(Argument)) = 0);
end;

procedure FolderVerb(Location, Argument: String; Enable: Boolean);
var Key, ApplicationPath: String;
begin
  Key := VerbKey(Location);
  ApplicationPath := ExpandConstant('{app}\{#Binary}');
  if Enable then begin
    if RegKeyExists(HKCU, Key + '\command') and not OwnsVerb(Location, Argument) then exit;
    if not RegWriteStringValue(HKCU, Key, '', CustomMessage('OpenDirectory')) or
       not RegWriteStringValue(HKCU, Key, 'Icon', '"' + ApplicationPath + '"') or
       not RegWriteStringValue(HKCU, Key, 'MultiSelectModel', 'Single') or
       not RegWriteStringValue(HKCU, Key + '\command', '', VerbCommand(Argument)) then
      RaiseException('Unable to register the folder menu.');
  end else if OwnsVerb(Location, Argument) then
    RegDeleteKeyIncludingSubkeys(HKCU, Key);
end;

procedure FolderMenu(Enable: Boolean);
begin
  FolderVerb('Directory', '%1', Enable);
  FolderVerb('Directory\Background', '%V', Enable);
  FolderVerb('Drive', '%1', Enable);
  FolderVerb('DesktopBackground', '%V', Enable);
end;

// The task list now includes the previous installation's choices. Only
// override this task, and only on the first visit, including silent setup.
procedure CurPageChanged(CurPageID: Integer);
var I: Integer; Option: String;
begin
  if (CurPageID <> wpSelectTasks) or FolderSelectionReady or Updating then exit;
  FolderSelectionReady := True;
  for I := 1 to ParamCount do begin
    Option := Uppercase(ParamStr(I));
    if (Pos('/TASKS=', Option) = 1) or
       ((Pos('/MERGETASKS=', Option) = 1) and (Pos('DIRECTORYMENU', Option) > 0)) then exit;
  end;
  if not RegKeyExists(HKCU, Registration) and
     not RegKeyExists(HKCU, VerbKey('Directory')) and
     not RegKeyExists(HKCU, VerbKey('Directory\Background')) and
     not RegKeyExists(HKCU, VerbKey('Drive')) and
     not RegKeyExists(HKCU, VerbKey('DesktopBackground')) then exit;
  if OwnsVerb('Directory', '%1') and OwnsVerb('Directory\Background', '%V') and
     OwnsVerb('Drive', '%1') and OwnsVerb('DesktopBackground', '%V') then
    WizardSelectTasks('directorymenu')
  else WizardSelectTasks('!directorymenu');
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
var Before, Empty: TStringList; Base: String;
begin
  if Step <> usUninstall then exit;
  FolderMenu(False);
  Base := AddBackslash(ExpandConstant('{app}'));
  Before := TStringList.Create;
  Empty := TStringList.Create;
  try
    if ReadInventory(Base, Before) then RemoveRetired(Base, Before, Empty);
  finally
    Empty.Free;
    Before.Free;
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var Location, Name: String; I: Integer; HasList: Boolean;
begin
  Result := 'Cannot prepare the installation.';
  Root := AddBackslash(ExpandConstant('{app}'));
  Stage := Root + 'new\';
  Backup := Root + 'old\';
  Installed := TStringList.Create;
  Incoming := TStringList.Create;
  HasList := FileExists(Root + Inventory);
  if HasList and not ReadInventory(Root, Installed) then exit;
  ExtractTemporaryFile(Inventory);
  if not ReadInventory(AddBackslash(ExpandConstant('{tmp}')), Incoming) then exit;
  // The first install and an upgrade from a version without an inventory use
  // the normal installer. An update must know which old files it may move.
  if HasList then
    for I := 0 to Incoming.Count - 1 do begin
      Name := Incoming[I];
      if FileOrDirExists(Root + Name) and (Installed.IndexOf(Name) < 0) then exit;
    end;
  if not Updating then begin
    Result := '';
    exit;
  end;
  if not HasList then exit;
  if not RegQueryStringValue(HKCU, Registration, 'InstallLocation', Location) then exit;
  if CompareText(AddBackslash(Location), Root) <> 0 then exit;
  if not FileExists(Root + BinaryName) then exit;
  if (Attributes(RemoveBackslashUnlessRoot(Root)) and $400) <> 0 then exit;
  // A staged copy without a backup has never reached the swap. SetupMutex
  // excludes another installer while we reclaim it.
  if FileOrDirExists(Root + 'old') then exit;
  if FileOrDirExists(Root + 'new') then begin
    if not FileExists(Root + 'update.pending') or not DirExists(Root + 'new') or
      ((Attributes(Root + 'new') and $400) <> 0) then exit;
    if not DelTree(Root + 'new', True, True, True) then exit;
  end;
  if not SaveStringToFile(Root + 'update.pending', '{#AppVersion}' + #13#10 + Ticket, False) then exit;
  OwnStage := CreateDir(Root + 'new');
  if not OwnStage then exit;
  Result := '';
end;

function MoveEntry(Source, Destination: String): Boolean;
var I: Integer;
begin
  Result := False;
  if not DirExists(ExtractFileDir(Destination)) and
    not ForceDirectories(ExtractFileDir(Destination)) then exit;
  for I := 0 to 30 do begin
    Result := RenameFile(Source, Destination);
    if Result then exit;
    if I < 30 then Sleep(100);
  end;
end;

function RecordMove(Source, Destination: String): Boolean;
var N: Integer;
begin
  N := GetArrayLength(Moves);
  SetArrayLength(Moves, N + 1);
  Moves[N].Source := Source;
  Moves[N].Destination := Destination;
  Result := MoveEntry(Source, Destination);
  if not Result then SetArrayLength(Moves, N);
end;

function Exchange: Boolean;
var Name: String; I: Integer;
begin
  Result := False;
  if not FileExists(Stage + BinaryName) or not CreateDir(Root + 'old') then exit;
  // Move files individually. An application directory can also hold files
  // that neither installation owns. The launch point moves first and returns last.
  if not RecordMove(Root + BinaryName, Backup + BinaryName) then exit;
#ifdef InterruptTests
  Interrupt('backup');
#endif
  for I := 0 to Installed.Count - 1 do begin
    Name := Installed[I];
    if (CompareText(Name, BinaryName) <> 0) and FileExists(Root + Name) then begin
      if not RecordMove(Root + Name, Backup + Name) then exit;
      TrimFolders(Root, Name);
    end;
  end;
  for I := 0 to Incoming.Count - 1 do begin
    Name := Incoming[I];
    if (CompareText(Name, BinaryName) <> 0) and
      not RecordMove(Stage + Name, Root + Name) then exit;
  end;
  Result := RecordMove(Stage + BinaryName, Root + BinaryName);
#ifdef InterruptTests
  if Result then Interrupt('exchanged');
#endif
end;

function Revert: Boolean;
var I: Integer;
begin
  Result := False;
  if CheckForMutexes(Running) then exit;
  for I := GetArrayLength(Moves) - 1 downto 0 do begin
    if not MoveEntry(Moves[I].Destination, Moves[I].Source) then exit;
    // Once the launch point is out of the way, check again before moving
    // any library. A process that started during the rename keeps this copy.
    if (Moves[I].Destination = Root + BinaryName) and CheckForMutexes(Running) then begin
      MoveEntry(Moves[I].Source, Moves[I].Destination);
      exit;
    end;
    if Pos(Backup, Moves[I].Source) = 1 then
      TrimFolders(Backup, Copy(Moves[I].Source, Length(Backup) + 1, Length(Moves[I].Source)))
    else TrimFolders(Root, Copy(Moves[I].Destination, Length(Root) + 1, Length(Moves[I].Destination)));
#ifdef InterruptTests
    Interrupt('rollback');
#endif
  end;
  Result := True;
end;

// A shortcut can win the race to open the new version. A redirected child
// exiting is not a failure while the other instance is starting.
function LaunchNew: Boolean;
var Child: TChild; Startup: TStartup; I: Integer; Active: Boolean;
begin
  Result := False;
  Child.ProcessHandle := 0;
  Startup.cb := 68;
  Active := StartProcess(Root + BinaryName, '"' + Root + BinaryName + '" --update-ready=' + Ticket,
    0, 0, False, 0, 0, Root, Startup, Child);
  if Active then ReleaseHandle(Child.ThreadHandle);
  try
    for I := 1 to 600 do begin
      if WaitHandle(Ready, 100) = Signaled then begin
        Result := True;
        exit;
      end;
      if Active then Active := WaitHandle(Child.ProcessHandle, 0) <> Signaled;
      if not Active and not CheckForMutexes(Running) then begin
        Result := WaitHandle(Ready, 0) = Signaled;
        exit;
      end;
    end;
    // Never undo a slow start. The next ready window can finish registration.
    KeepStage := True;
  finally
    if Child.ProcessHandle <> 0 then ReleaseHandle(Child.ProcessHandle);
  end;
end;

procedure RestartPrevious(FailedVersion: Boolean);
var Code: Integer;
begin
  if FailedVersion then SaveStringToFile(Root + 'update.failed', '{#AppVersion}', False);
  Exec(Root + BinaryName, '--update-failed={#AppVersion}', Root, SW_SHOWNORMAL, ewNoWait, Code);
end;

procedure FinishUpdate;
var I: Integer; Swapped, Started: Boolean;
begin
  if not SignalEvent(Prepared) or (WaitHandle(Consent, 15000) <> Signaled) then exit;
  for I := 1 to 150 do begin
    if not CheckForMutexes(Running) then break;
    Sleep(100);
  end;
  if CheckForMutexes(Running) then begin
    RestartPrevious(False);
    exit;
  end;
  Swapped := False;
#ifdef InterruptTests
  Interrupt('consent');
#endif
  Started := False;
  try
    Swapped := Exchange;
    if Swapped then begin
#ifdef InterruptTests
      if ExpandConstant('{param:interrupt|}') = 'shortcut' then begin
        if not Exec(Root + BinaryName, '', Root, SW_SHOWNORMAL, ewNoWait, I) or
          (WaitHandle(Ready, 45000) <> Signaled) then ExitForTest(74);
      end;
#endif
      Started := LaunchNew;
    end;
  finally
    if Started then begin
      KeepStage := not RegWriteStringValue(HKCU, Registration, 'DisplayVersion', '{#AppVersion}');
#ifdef InterruptTests
      Interrupt('registered');
#endif
      if not KeepStage then DelTree(Root + 'old', True, True, True);
      DeleteFile(Root + 'update.failed');
    end else if KeepStage or CheckForMutexes(Running) then begin
      KeepStage := True;
      Log('A window is starting. Leaving the active installation in place.');
    end else if Revert then begin
      DelTree(Root + 'old', True, True, True);
      RestartPrevious(Swapped);
    end else begin
      KeepStage := True;
      RaiseException('Unable to restore all entries. Keeping both directories for repair.');
    end;
  end;
end;

procedure CurStepChanged(Step: TSetupStep);
begin
  if Step <> ssPostInstall then exit;
  if Updating then FinishUpdate else begin
    FolderMenu(WizardIsTaskSelected('directorymenu'));
    RemoveRetired(Root, Installed, Incoming);
  end;
end;

procedure DeinitializeSetup;
begin
  if Installed <> nil then Installed.Free;
  if Incoming <> nil then Incoming.Free;
  if Prepared <> 0 then ReleaseHandle(Prepared);
  if Consent <> 0 then ReleaseHandle(Consent);
  if Ready <> 0 then ReleaseHandle(Ready);
  if OwnStage and not KeepStage and not DirExists(Root + 'old') then begin
    DelTree(Root + 'new', True, True, True);
    if not DirExists(Root + 'new') then DeleteFile(Root + 'update.pending');
  end;
end;
