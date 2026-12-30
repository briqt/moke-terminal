; Copyright (C) 2026 briqt
; SPDX-License-Identifier: GPL-3.0-or-later

; The normal install owns the shortcuts and uninstaller. An update extracts only
; the application payload. Do not touch the running copy until its window agrees.
[Code]
const
  Registration = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{#Identity}_is1';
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
  Root, Stage, Backup, Ticket, Previous: String;
  Prepared, Consent, Ready: Cardinal;
  OwnStage: Boolean;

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

function PrepareToInstall(var NeedsRestart: Boolean): String;
var Location: String;
begin
  Result := '';
  if not Updating then exit;
  Root := AddBackslash(ExpandConstant('{app}'));
  Stage := Root + 'new\';
  Backup := Root + 'old\';
  Result := 'Cannot prepare the update.';
  if not RegQueryStringValue(HKCU, Registration, 'InstallLocation', Location) then exit;
  if CompareText(AddBackslash(Location), Root) <> 0 then exit;
  if not RegQueryStringValue(HKCU, Registration, 'DisplayVersion', Previous) then exit;
  if not FileExists(Root + BinaryName) then exit;
  if (Attributes(RemoveBackslashUnlessRoot(Root)) and $400) <> 0 then exit;
  if DirExists(Root + 'new') or DirExists(Root + 'old') then exit;
  OwnStage := CreateDir(Root + 'new');
  if not OwnStage then exit;
  if not SaveStringToFile(Root + 'update.pending', '{#AppVersion}', False) then exit;
  Result := '';
end;

function MoveEntry(Source, Destination: String): Boolean;
var I: Integer;
begin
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

function ExchangeEntry(Name: String): Boolean;
begin
  Result := False;
  if (DirExists(Root + Name) or FileExists(Root + Name)) and
    not RecordMove(Root + Name, Backup + Name) then exit;
  Result := RecordMove(Stage + Name, Root + Name);
end;

function Exchange: Boolean;
var Find: TFindRec; Names: TStringList; I: Integer;
begin
  Result := False;
  if not FileExists(Stage + BinaryName) or not CreateDir(Root + 'old') then exit;
  Names := TStringList.Create;
  try
    if not FindFirst(Stage + '*', Find) then exit;
    try
      repeat
        if (Find.Name <> '.') and (Find.Name <> '..') and
          (CompareText(Find.Name, BinaryName) <> 0) then Names.Add(Find.Name);
      until not FindNext(Find);
    finally
      FindClose(Find);
    end;
    // Remove the launch point first and restore it last, in either direction.
    if not RecordMove(Root + BinaryName, Backup + BinaryName) then exit;
#ifdef InterruptTests
    Interrupt('backup');
#endif
    for I := 0 to Names.Count - 1 do if not ExchangeEntry(Names[I]) then exit;
    Result := RecordMove(Stage + BinaryName, Root + BinaryName);
#ifdef InterruptTests
    if Result then Interrupt('exchanged');
#endif
  finally
    Names.Free;
  end;
end;

function Revert: Boolean;
var I: Integer;
begin
  Result := False;
  for I := GetArrayLength(Moves) - 1 downto 0 do begin
    if not MoveEntry(Moves[I].Destination, Moves[I].Source) then exit;
#ifdef InterruptTests
    Interrupt('rollback');
#endif
  end;
  Result := True;
end;

function LaunchNew: Boolean;
var Child: TChild; Startup: TStartup; I: Integer;
begin
  Result := False;
  Startup.cb := 68;
  if not StartProcess(Root + BinaryName, '"' + Root + BinaryName + '" --update-ready=' + Ticket,
    0, 0, False, 0, 0, Root, Startup, Child) then exit;
  ReleaseHandle(Child.ThreadHandle);
  try
    for I := 1 to 600 do begin
      if WaitHandle(Ready, 0) = Signaled then break;
      if WaitHandle(Child.ProcessHandle, 100) <> TimedOut then begin
        Result := WaitHandle(Ready, 0) = Signaled;
        exit;
      end;
    end;
    // A slow window is not evidence of a crash. Never replace a running copy.
    Result := True;
  finally
    ReleaseHandle(Child.ProcessHandle);
  end;
end;

procedure RestartPrevious(FailedVersion: Boolean);
var Code: Integer;
begin
  if FailedVersion then SaveStringToFile(Root + 'update.failed', '{#AppVersion}', False);
  Exec(Root + BinaryName, '--update-failed', Root, SW_SHOWNORMAL, ewNoWait, Code);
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
    if Swapped and RegWriteStringValue(HKCU, Registration, 'DisplayVersion', '{#AppVersion}') then begin
#ifdef InterruptTests
      Interrupt('registered');
#endif
      Started := LaunchNew;
    end;
  finally
    if Started then begin
      DelTree(Root + 'old', True, True, True);
      DeleteFile(Root + 'update.failed');
    end else if Revert then begin
      RegWriteStringValue(HKCU, Registration, 'DisplayVersion', Previous);
      RemoveDir(Root + 'old');
      RestartPrevious(Swapped);
    end else
      Log('Unable to restore all entries. Keeping both directories for repair.');
  end;
end;

procedure CurStepChanged(Step: TSetupStep);
begin
  if (Step = ssPostInstall) and Updating then FinishUpdate;
end;

procedure DeinitializeSetup;
begin
  if Prepared <> 0 then ReleaseHandle(Prepared);
  if Consent <> 0 then ReleaseHandle(Consent);
  if Ready <> 0 then ReleaseHandle(Ready);
  if OwnStage and not DirExists(Root + 'old') then begin
    DelTree(Root + 'new', True, True, True);
    if not DirExists(Root + 'new') then DeleteFile(Root + 'update.pending');
  end;
end;
