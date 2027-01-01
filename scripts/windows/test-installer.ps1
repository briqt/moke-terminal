#requires -Version 5.1
# Copyright (C) 2026 郑州墨客智能科技有限公司
# SPDX-License-Identifier: GPL-3.0-or-later
# Run only on a disposable Windows runner.
param([ValidateSet('x64','arm64')][string]$Arch = 'x64')

$ErrorActionPreference = 'Stop'
# Use the UI Automation assemblies included with Windows PowerShell.
if ($PSVersionTable.PSEdition -eq 'Core') {
    & "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -File $PSCommandPath -Arch $Arch
    exit $LASTEXITCODE
}
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes,System.Windows.Forms
$out = (Resolve-Path "$PSScriptRoot\..\..\build\windows").Path
$Arch = $Arch.ToLowerInvariant()
$installer = @(Get-ChildItem "$out\*-windows-$Arch-setup.exe")
if ($installer.Count -ne 1) { throw 'Expected one installer' }
$version = $installer[0].VersionInfo.ProductVersion.TrimEnd()
$dir = "$env:LOCALAPPDATA\Programs\Moke Terminal"
$menu = Join-Path ([Environment]::GetFolderPath('Programs')) 'Moke Terminal.lnk'
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\com.mokelabs.terminal_is1'
$app = "$dir\MokeTerminal.exe"
$uninstall = "$dir\unins000.exe"

function Test-FolderMenu([bool]$Present) {
    foreach ($location in 'Directory', 'Directory\Background', 'Drive', 'DesktopBackground') {
        $verb = "HKCU:\Software\Classes\$location\shell\com.mokelabs.terminal"
        if ((Test-Path -LiteralPath $verb) -ne $Present) { throw "Unexpected registration for $location" }
        if (!$Present) { continue }
        $argument = if ($location.EndsWith('Background')) { '%V' } else { '%1' }
        $command = (Get-Item -LiteralPath "$verb\command").GetValue('')
        if ($command -cne ('"' + $app + '" "' + $argument + '\."')) { throw "Incorrect directory argument for $location" }
        if ((Get-ItemProperty -LiteralPath $verb).MultiSelectModel -ne 'Single') { throw "Expected a single directory" }
    }
    Write-Host "Checked directory verbs (present: $Present)"
}

function Invoke-Setup($Exe, $Phase) {
    $log = "$out\$Phase.log"
    $argsForSetup = "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /LOG=`"$log`""
    if ($Phase -eq 'install') { $argsForSetup += ' /LANG=zh' }
    if ($Phase -eq 'without-menu') { $argsForSetup += ' /MERGETASKS="!directorymenu"' }
    if ($Phase -eq 'with-menu') { $argsForSetup += ' /MERGETASKS="directorymenu"' }
    if ($Phase -ne 'uninstall') { $argsForSetup += ' /SP-' }
    $process = Start-Process $Exe -PassThru -ArgumentList $argsForSetup
    if (!$process.WaitForExit(90000) -or $process.ExitCode) {
        Get-Content $log -Tail 30 -ErrorAction SilentlyContinue
        throw "Failed to $Phase"
    }
    Write-Host "$Phase completed"
}

function Find-Control($Window, $Id) {
    $condition = [Windows.Automation.PropertyCondition]::new(
        [Windows.Automation.AutomationElement]::AutomationIdProperty, $Id)
    $Window.FindFirst([Windows.Automation.TreeScope]::Descendants, $condition)
}

# UI Automation can expose the terminal through a child window. Posting
# WM_CLOSE to that child destroys the content without asking the app to close.
Add-Type -Namespace Moke -Name TestWindow -MemberDefinition @'
[System.Runtime.InteropServices.DllImport("user32.dll")]
private static extern uint GetWindowThreadProcessId(IntPtr window, out uint owner);
[System.Runtime.InteropServices.DllImport("user32.dll")]
private static extern IntPtr GetAncestor(IntPtr window, uint flags);
[System.Runtime.InteropServices.DllImport("user32.dll", EntryPoint = "PostMessageW")]
private static extern bool PostMessage(IntPtr window, uint message, IntPtr wParam, IntPtr lParam);
public static bool Close(IntPtr window, uint pid) {
    const uint GA_ROOT = 2;
    uint owner;
    if (GetWindowThreadProcessId(window, out owner) == 0 || owner != pid) return false;
    IntPtr root = GetAncestor(window, GA_ROOT);
    return root != IntPtr.Zero && GetWindowThreadProcessId(root, out owner) != 0 && owner == pid &&
           PostMessage(root, 0x0010, IntPtr.Zero, IntPtr.Zero);
}
'@

function Find-TerminalWindow($Process, [switch]$All) {
    $owner = [Windows.Automation.PropertyCondition]::new(
        [Windows.Automation.AutomationElement]::ProcessIdProperty, [int]$Process.Id)
    $desktop = [Windows.Automation.AutomationElement]::RootElement
    foreach ($window in $desktop.FindAll([Windows.Automation.TreeScope]::Children, $owner)) {
        try {
            if (Find-Control $window 'Location') {
                if (!$All) { return $window }
                $window
            }
        } catch [Windows.Automation.ElementNotAvailableException] {
            # A transient window may disappear while enumerating.
        }
    }
}

function Request-WindowClose($Process, $Window) {
    if ($Process.HasExited -or ![Moke.TestWindow]::Close([IntPtr]$Window.Current.NativeWindowHandle, $Process.Id)) {
        throw 'Could not request window closure'
    }
}

function Show-WindowState($Process) {
    try {
        $snapshot = Get-CimInstance Win32_Process -Property Name,ProcessId,ParentProcessId
        $parents = @($Process.Id)
        while ($parents.Count) {
            $children = @($snapshot | Where-Object { $_.ParentProcessId -in $parents })
            foreach ($child in $children) {
                Write-Host "$($child.ParentProcessId) -> $($child.Name) $($child.ProcessId)"
            }
            $snapshot = @($snapshot | Where-Object { $_.ParentProcessId -notin $parents })
            $parents = @($children | ForEach-Object { $_.ProcessId })
        }
    } catch { Write-Warning "Process diagnostics failed: $_" }
    try {
        $window = Find-TerminalWindow $Process
        if (!$window) { throw 'No window exposing the terminal location' }
        $nodes = $window.FindAll([Windows.Automation.TreeScope]::Descendants,
            [Windows.Automation.Condition]::TrueCondition)
        foreach ($node in $nodes) {
            $v = $node.Current
            if ($v.ControlType -in [Windows.Automation.ControlType]::Button,[Windows.Automation.ControlType]::Text) {
                Write-Host "$($v.ControlType.ProgrammaticName) [$($v.AutomationId)] $($v.Name)"
            }
        }
    } catch { Write-Warning "Window diagnostics failed: $_" }
}

function Get-TerminalFocus($Process) {
    if ([Windows.Automation.AutomationElement]::FocusedElement.Current.ProcessId -ne $Process.Id) {
        [void](New-Object -ComObject WScript.Shell).AppActivate($Process.Id)
    }
    return [Windows.Automation.AutomationElement]::FocusedElement
}

function Send-ShellCommand($Process, $Shell, $Command) {
    $focused = Get-TerminalFocus $Process
    if ($focused.Current.ProcessId -eq $Process.Id) {
        Write-Host 'Typing in the active terminal window'
        [Windows.Forms.SendKeys]::SendWait("$Command{ENTER}")
        return
    }

    $owner = if ($focused) { Get-Process -Id $focused.Current.ProcessId -ErrorAction SilentlyContinue }
    if ($Arch -ne 'arm64') {
        throw "Expected the installed terminal to own keyboard focus (focus: $($owner.ProcessName))"
    }
    # The hosted Arm64 desktop may keep focus in another process even after activation.
    # Address only this app's local console and verify the same output and exit.
    Write-Host "Inactive desktop (focus: $($owner.ProcessName)). Targeting the test console."
    Send-ConsoleCommand $Process $Shell $Command
}

function Send-ConsoleCommand($Process, $Shell, $Command) {
    $helper = "$out\ShellInput.exe"
    if (!(Test-Path $helper)) {
        Add-Type -Path "$PSScriptRoot\ShellInput.cs" -OutputAssembly $helper -OutputType WindowsApplication
    }
    $pidFilter = "ProcessId=$($Shell.ProcessId) AND ParentProcessId=$($Process.Id) AND Name='pwsh.exe'"
    if ($Process.HasExited -or !(Get-CimInstance Win32_Process -Filter $pidFilter)) {
        throw 'Test shell exited before input'
    }
    $sender = Start-Process $helper -PassThru -ArgumentList @($Shell.ProcessId, ('"' + $Command + '"'))
    try {
        if (!$sender.WaitForExit(5000)) {
            if (!$sender.HasExited) { $sender.Kill() }
            if (!$sender.WaitForExit(5000)) { throw 'Console input helper did not stop' }
            throw 'Console input timed out'
        }
        if ($sender.ExitCode) { throw "Console input failed: $($sender.ExitCode)" }
    } finally {
        $sender.Dispose()
    }
}

# A restored tab can show the saved directory before its shell has even started.
# Require a new prompt from this shell, observed through the terminal, then put
# the shell back in its original directory for the command and shutdown tests.
function Wait-ShellPrompt($Process, $Timer, [int]$Deadline) {
    $filter = "ParentProcessId=$($Process.Id) AND Name='pwsh.exe'"
    do {
        if ($Process.WaitForExit(100)) { throw 'Exited before the shell started' }
        if ($Timer.Elapsed.TotalSeconds -gt $Deadline) { throw 'No terminal window with a local PowerShell process' }
        $window = Find-TerminalWindow $Process
        if ($window) { $shells = @(Get-CimInstance Win32_Process -Filter $filter) }
    } until ($window -and $shells.Count)
    if ($shells.Count -ne 1) { throw 'Expected one local PowerShell process' }
    $shell = $shells[0]
    Test-FreshPrompt $Process $window $shell $env:USERPROFILE $Timer $Deadline
    return @{ Window = $window; Shell = $shell }
}

function Test-FreshPrompt($Process, $window, $shell, $Directory, $Timer, [int]$Deadline) {
    $leaf = 'moke-' + [guid]::NewGuid().ToString('N')
    $probe = Join-Path $env:USERPROFILE $leaf
    New-Item -ItemType Directory -Path $probe | Out-Null
    try {
        foreach ($target in $probe, $Directory) {
            $command = if ($target -eq $probe) { 'Push-Location -LiteralPath $HOME\' + $leaf } else { 'Pop-Location' }
            Send-ConsoleCommand $Process $shell $command
            do {
                if ($Process.WaitForExit(100)) { throw 'Exited before the shell prompt' }
                $location = Find-Control $window 'Location'
                if ($Timer.Elapsed.TotalSeconds -gt $Deadline) { throw "No prompt in $target" }
            } until ($location -and $location.Current.Name -eq $target)
        }
    } finally {
        # Never delete files in the test directory or mask the original failure.
        try { [IO.Directory]::Delete($probe, $false) } catch { Write-Warning "Could not remove $probe" }
    }
    Write-Host "Verified a fresh shell prompt after $($Timer.ElapsedMilliseconds) ms"
}

function Test-SingleWindow($Process) {
    $copies = @(Get-Process MokeTerminal -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $app })
    $windows = @(Find-TerminalWindow $Process -All)
    if ($copies.Count -ne 1 -or $copies[0].Id -ne $Process.Id -or $windows.Count -ne 1) {
        throw "Expected one running copy and one terminal window, found $($copies.Count) and $($windows.Count)"
    }
    Write-Host "Verified a single terminal window in process $($Process.Id)"
}

function Test-OpenDirectory {
    # The update checks left one local tab to restore.
    # TEMP can contain a short name whereas the terminal reports the long path.
    $folder = Join-Path $env:USERPROFILE ("-moke ' folder " + [char]0x4E2D + [guid]::NewGuid().ToString('N'))
    [void][IO.Directory]::CreateDirectory($folder)
    $process = Start-Process $app -PassThru
    $next = $null
    try {
        # Start the replacement without waiting for the old process to exit.
        # A fresh prompt in the first replacement proves it can accept input.
        # The last-tab shortcut needs a desktop that gives this window keyboard focus.
        $requests = if ($Arch -eq 'x64') { 'last tab', 'window', 'folder' } else { 'window', 'folder' }
        foreach ($request in $requests) {
            $session = Wait-ShellPrompt $process ([Diagnostics.Stopwatch]::StartNew()) 45
            Test-SingleWindow $process
            $start = @{ FilePath = $app; PassThru = $true }
            if ($request -eq 'folder') {
                $start.ArgumentList = '"' + $folder + '\."'
            }
            if ($request -eq 'last tab') {
                if ((Get-TerminalFocus $process).Current.ProcessId -ne $process.Id) { throw 'Expected focus for the last tab' }
                [Windows.Forms.SendKeys]::SendWait('^+w')
            } else {
                Request-WindowClose $process $session.Window
            }
            $next = Start-Process @start
            if (!$process.WaitForExit(30000) -or $process.ExitCode) { throw 'Old window did not close' }
            Write-Host "Restarted during close ($request): $($process.Id) -> $($next.Id)"
            $process.Dispose()
            $process = $next
            $next = $null
        }
        $timer = [Diagnostics.Stopwatch]::StartNew()
        $filter = "ParentProcessId=$($process.Id) AND Name='pwsh.exe'"
        $expectedCount = 1
        foreach ($expected in @($folder, ($env:SystemDrive + '\'))) {
            $expectedCount++
            if ($expected -ne $folder) {
                $again = Start-Process $app -ArgumentList ('"' + $expected + '\."') -PassThru
                try {
                    if (!$again.WaitForExit(15000)) {
                        $again.Kill()
                        throw 'Directory handoff timed out'
                    }
                    if ($again.ExitCode) { throw 'Directory handoff failed' }
                } finally { $again.Dispose() }
            }
            # The selected path can appear before the new process is visible to CIM.
            do {
                if ($process.WaitForExit(120)) { throw 'Exited during directory activation' }
                $window = Find-TerminalWindow $process
                $location = if ($window) { Find-Control $window 'Location' }
                $shells = @(Get-CimInstance Win32_Process -Filter $filter)
                $count = $shells.Count
                if ($count -gt $expectedCount -or $timer.Elapsed.TotalSeconds -gt 65) {
                    throw "Expected $expected with $expectedCount shells, found $count"
                }
            } until ($count -eq $expectedCount -and $location -and $location.Current.Name.TrimEnd('\') -eq $expected.TrimEnd('\'))
            if ($expected -eq $folder) {
                $previous = $shells.ProcessId
            } else {
                # A directory label and a process can precede the first prompt.
                # Let the new shell answer before asking whether it is idle.
                $added = @($shells | Where-Object { $_.ProcessId -notin $previous })
                if ($added.Count -ne 1) { throw 'Expected one additional shell' }
                Test-FreshPrompt $process $window $added[0] $expected $timer 65
            }
            Test-SingleWindow $process
            Write-Host "Verified working directory $expected with $count shells"
        }
        Request-WindowClose $process $window
        if (!$process.WaitForExit(30000) -or $process.ExitCode) { throw 'Folder window did not close' }
    } catch {
        Show-WindowState $process
        throw
    } finally {
        foreach ($copy in $process, $next) {
            if (!$copy) { continue }
            if (!$copy.HasExited) { $copy.Kill(); [void]$copy.WaitForExit(5000) }
            $copy.Dispose()
        }
        # A shell still closing after a failure can hold its directory for a moment.
        try { [IO.Directory]::Delete($folder, $false) } catch { Write-Warning "Could not remove $folder" }
    }
}

function Test-Window([bool]$Busy) {
    $token = [guid]::NewGuid().ToString('N')
    $receipt = Join-Path $env:USERPROFILE "moke-$token.txt"
    $process = Start-Process $app -PassThru
    try {
        $timer = [Diagnostics.Stopwatch]::StartNew()
        $session = Wait-ShellPrompt $process $timer 45
        $window = $session.Window
        $shell = $session.Shell
        $again = Start-Process $app -PassThru
        if (!$again.WaitForExit(15000)) { $again.Kill(); throw 'A second start opened another window' }
        if ($again.ExitCode -or $process.HasExited) { throw 'A second start did not use the open window' }
        if (!$Busy) {
            # Tee the shell output to a unique file as well as the terminal.
            Send-ShellCommand $process $shell "echo `$env:TERM_PROGRAM_VERSION | tee moke-$token.txt"
            do {
                if ($process.WaitForExit(100)) { throw 'Exited before the shell reply' }
                if ($timer.Elapsed.TotalSeconds -gt 60) { throw 'No shell reply' }
            } until ((Test-Path -LiteralPath $receipt) -and ([string](Get-Content -LiteralPath $receipt -Raw -ErrorAction SilentlyContinue)).Trim() -ceq $version)
            Write-Host 'Local shell received the application version'
        } else {
            Send-ShellCommand $process $shell 'cmd'
            do {
                if ($process.WaitForExit(100)) { throw 'Exited before the foreground command' }
                $command = Get-CimInstance Win32_Process -Filter "ParentProcessId=$($shell.ProcessId) AND Name='cmd.exe'"
                if ($timer.Elapsed.TotalSeconds -gt 60) { throw 'No foreground command' }
            } until ($command)
        }
        Request-WindowClose $process $window
        if ($Busy) {
            $timer.Restart()
            do {
                if ($process.WaitForExit(100)) { throw 'Closed without asking about the foreground command' }
                $confirm = Find-Control $window 'Confirm'
                if ($timer.Elapsed.TotalSeconds -gt 15) { throw 'Missing close confirmation' }
            } until ($confirm -and $confirm.Current.IsEnabled)
            Write-Host "Confirming closure with a foreground command"
            $confirm.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
        }
        if (!$process.WaitForExit(30000) -or $process.ExitCode) { throw 'Window did not close cleanly' }
        Write-Host "Window closed normally"
    } catch {
        Show-WindowState $process
        throw
    } finally {
        try {
            if (!$process.HasExited) { $process.Kill() }
        } catch { Write-Warning "Process cleanup failed: $_" }
        $process.Dispose()
        if (Test-Path -LiteralPath $receipt) { Remove-Item -LiteralPath $receipt }
    }
}

function Close-UpdatedWindow([string]$Case) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    # A second start may still be redirecting to the first window.
    do {
        $copies = @(Get-Process MokeTerminal -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $app })
        if ($timer.Elapsed.TotalSeconds -gt 45) { throw "Expected one running copy after $Case" }
        if ($copies.Count -ne 1) { Start-Sleep -Milliseconds 100 }
    } until ($copies.Count -eq 1)
    $process = $copies[0]
    try {
        $session = Wait-ShellPrompt $process $timer 60
        Request-WindowClose $process $session.Window
        if (!$process.WaitForExit(30000)) {
            throw "Cannot close the window after $Case"
        }
    } catch {
        Show-WindowState $process
        throw
    } finally {
        $process.Dispose()
    }
}

function Set-OlderFileList {
    $list = "$dir\moke.files"
    $subset = @(Get-Content -LiteralPath $list | Where-Object { $_ -ne 'licenses\fonts.txt' })
    Remove-Item -LiteralPath "$dir\licenses\fonts.txt"
    Set-Content -LiteralPath "$dir\retired.txt" -Value 'previous version'
    Set-Content -LiteralPath "$dir\licenses\unmanaged.txt" -Value 'preserve'
    [IO.File]::WriteAllLines($list, [string[]]($subset + 'retired.txt'), [Text.Encoding]::UTF8)
}

function Test-FileList {
    if ((Test-Path "$dir\retired.txt") -or !(Test-Path "$dir\licenses\fonts.txt") -or
        (Get-Content -LiteralPath "$dir\licenses\unmanaged.txt") -ne 'preserve') {
        throw 'The payload inventory was not respected'
    }
    Remove-Item -LiteralPath "$dir\licenses\unmanaged.txt"
    Write-Host 'Verified retired, added and unmanaged files'
}

function Test-Update([string]$Case, [string]$InterruptSetup = "") {
    $ticket = [guid]::NewGuid().ToString('N')
    $name = "com.mokelabs.terminal.update.$ticket"
    $prepared = [Threading.EventWaitHandle]::new($false, 'ManualReset', "$name.prepared")
    $consent = [Threading.EventWaitHandle]::new($false, 'ManualReset', "$name.consent")
    $ready = [Threading.EventWaitHandle]::new($false, 'ManualReset', "$name.ready")
    $locked = $null
    $process = $null
    $log = "$out\update-$Case.log"
    try {
        $busy = [Threading.Mutex]::new($false, 'com.mokelabs.terminal.running')
        $before = (Get-FileHash $app).Hash
        Set-ItemProperty $key DisplayVersion '0.0.1'
        $arguments = "/update /ticket=$ticket /DIR=`"$dir`" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP- /LOG=`"$log`""
        $file = $installer[0].FullName
        if ($InterruptSetup) {
            $file = $InterruptSetup
            $arguments += " /interrupt=$Case"
        }
        $process = Start-Process $file -PassThru -ArgumentList $arguments
        if ($Case -eq 'unpacking') {
            if (!$process.WaitForExit(60000) -or $process.ExitCode -ne 73 -or
                !(Test-Path "$dir\new\moke.files") -or !(Test-Path "$dir\update.pending") -or
                (Test-Path "$dir\old") -or (Get-FileHash $app).Hash -ne $before) {
                throw 'Expected interruption during extraction'
            }
            Write-Host 'Interrupted extraction with the original app intact'
            return
        }
        if (!$prepared.WaitOne(45000) -or $process.HasExited -or !(Test-Path "$dir\new\MokeTerminal.exe")) {
            throw 'Setup did not stage alongside the running version'
        }
        if ((Get-FileHash $app).Hash -ne $before) { throw 'Running version changed' }
        if ($Case -eq 'locked') {
            $locked = [IO.File]::OpenRead("$dir\moke_win.dll")
        } elseif ($Case -eq 'early') {
            # A harmless child that exits without a window or a ready signal.
            Copy-Item "$env:SystemRoot\System32\whoami.exe" "$dir\new\MokeTerminal.exe" -Force
        } elseif ($Case -in 'invalid','rollback') {
            [IO.File]::WriteAllBytes("$dir\new\MokeTerminal.exe", [byte[]](1,2,3))
        }
        if ($Case -eq 'noConsent') {
            if (!$process.WaitForExit(30000) -or $process.ExitCode -or (Test-Path "$dir\new") -or
                (Test-Path "$dir\old") -or (Test-Path "$dir\update.pending") -or
                (Get-FileHash $app).Hash -ne $before -or (Get-ItemProperty $key).DisplayVersion -cne '0.0.1') {
                throw 'Staging without consent changed the installation'
            }
            return
        }
        $busy.Dispose()
        [void]$consent.Set()
        if ($InterruptSetup -and $Case -ne 'shortcut') {
            if (!$process.WaitForExit(60000) -or $process.ExitCode -ne 73 -or !(Test-Path "$dir\update.pending")) {
                throw "Expected interruption at $Case"
            }
            if ($Case -eq 'registered') { Close-UpdatedWindow $Case }
            # A normal repair must work even if the old launch point is missing.
            Invoke-Setup $installer[0].FullName "repair-$Case"
            if ((Test-Path "$dir\new") -or (Test-Path "$dir\old") -or (Test-Path "$dir\update.pending") -or
                (Get-ItemProperty $key).DisplayVersion -cne $version) { throw "Repair failed at $Case" }
            foreach ($payload in Get-ChildItem "$out\app" -File -Recurse) {
                $installed = Join-Path $dir ($payload.FullName.Substring("$out\app\".Length))
                if ((Get-FileHash $installed).Hash -ne (Get-FileHash $payload.FullName).Hash) {
                    throw "Repair mismatch at $Case in $installed"
                }
            }
            return
        }
        if (!$process.WaitForExit(95000) -or $process.ExitCode) { throw "Update failed: $Case" }
        if ($locked) { $locked.Dispose() }
        $accepted = $Case -in 'success','shortcut'
        $expected = if ($accepted) { $version } else { '0.0.1' }
        if ((Get-ItemProperty $key).DisplayVersion -cne $expected -or (Get-FileHash $app).Hash -ne $before) {
            throw "Unexpected version after $Case"
        }
        if ($ready.WaitOne(0) -ne $accepted) { throw "Unexpected ready signal after $Case" }
        if ((Test-Path "$dir\new") -or (Test-Path "$dir\old") -or (Test-Path "$dir\update.pending")) { throw 'Staging directory left over' }
        if ((Test-Path "$dir\update.failed") -ne ($Case -in 'early','invalid')) { throw 'Unexpected retry state' }
        Close-UpdatedWindow $Case
        Write-Host "Update $Case passed"
    } catch {
        Get-Content $log -Tail 30 -ErrorAction SilentlyContinue
        throw
    } finally {
        if ($busy) { $busy.Dispose() }
        if ($locked) { $locked.Dispose() }
        if ($process) { $process.Dispose() }
        $consent.Dispose()
        $prepared.Dispose()
        $ready.Dispose()
    }
}

if ((Test-Path $dir) -or (Test-Path $menu) -or (Test-Path $key)) { throw 'Expected a clean runner' }
$failure = $null
try {
    foreach ($phase in 'install', 'reinstall') {
        if ($phase -eq 'reinstall') { Set-OlderFileList }
        Invoke-Setup $installer[0].FullName $phase
        Test-FolderMenu $true
        if ($phase -eq 'reinstall') { Test-FileList }
        if ((Get-ItemProperty $key).'Inno Setup: Language' -cne 'zh') {
            throw 'Setup did not retain the selected language'
        }
        if (Get-Process MokeTerminal -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $app }) {
            throw 'A silent installation started the terminal'
        }
        $registration = Get-ItemProperty $key
        if ($registration.Publisher -cne (Get-Content -Raw "$PSScriptRoot\..\..\scripts\package\publisher.txt").Trim() -or
            $registration.URLInfoAbout -cne (Get-Content -Raw "$PSScriptRoot\..\..\core\crates\moke-domain\src\update\repository.txt").Trim()) {
            throw 'Unexpected publisher or project URL'
        }
        if ($registration.DisplayVersion -cne $version -or !(Test-Path $menu)) {
            throw 'Missing or incorrect per-user registration'
        }
        foreach ($file in Get-ChildItem "$out\app" -File -Recurse) {
            $path = Join-Path $dir ($file.FullName.Substring("$out\app\".Length))
            if ((Get-FileHash $file.FullName).Hash -ne (Get-FileHash $path).Hash) { throw "Mismatch in $path" }
        }
        # Include the uninstaller generated during setup.
        python -I "$PSScriptRoot\check-imports.py" $dir $installer[0].FullName --arch $Arch --installed
        if ($LASTEXITCODE) { throw 'Installed import check failed' }
        Test-Window ($phase -eq 'reinstall')
    }
    if ($env:GITHUB_ACTIONS -eq 'true') {
        # Simulate an opt-out in the running app. Setup still remembers the initial choice.
        $verbs = @('Directory', 'Directory\Background', 'Drive', 'DesktopBackground') |
            ForEach-Object { "HKCU:\Software\Classes\$_\shell\com.mokelabs.terminal" }
        foreach ($verb in $verbs) { Remove-Item -LiteralPath $verb -Recurse }
        Invoke-Setup $installer[0].FullName 'after-opt-out'
        Test-FolderMenu $false
        $portable = '"C:\Portable\MokeTerminal.exe" "%1\."'
        try {
            foreach ($verb in $verbs) {
                [void](New-Item -Path "$verb\command" -Force)
                Set-Item -LiteralPath "$verb\command" -Value $portable
            }
            Invoke-Setup $installer[0].FullName 'portable-owner'
            foreach ($verb in $verbs) {
                if ((Get-Item -LiteralPath "$verb\command").GetValue('') -cne $portable) {
                    throw 'Setup replaced another application copy'
                }
            }
        } finally {
            foreach ($verb in $verbs) {
                if (Test-Path -LiteralPath $verb) { Remove-Item -LiteralPath $verb -Recurse }
            }
        }
        Invoke-Setup $installer[0].FullName 'without-menu'
        Test-FolderMenu $false
        Invoke-Setup $installer[0].FullName 'with-menu'
        Test-FolderMenu $true
        foreach ($case in 'noConsent','locked','invalid','early','success') {
            if (Test-Path "$dir\update.failed") { Remove-Item -LiteralPath "$dir\update.failed" }
            if ($case -eq 'success') { Set-OlderFileList }
            Test-Update $case
            Test-FolderMenu $true
            if ($case -eq 'success') { Test-FileList }
        }
        # Compile a second installer outside the artifact path. The shipping installer
        # contains no test switches. Neither copy is run on a development computer.
        $interrupt = New-Item -ItemType Directory -Path "$out\interrupt"
        & "$out\inno\ISCC.exe" /Qp /DInterruptTests "/DAppVersion=$version" "/DAppArch=$Arch" `
            "/DPayloadDir=$out\app" "/O$($interrupt.FullName)" /Finterrupt "$out\moke-terminal.iss"
        if ($LASTEXITCODE) { throw 'Test installer compilation failed' }
        Test-Update 'unpacking' "$out\interrupt\interrupt.exe"
        Test-Update 'success'
        Write-Host 'Update resumed after interrupted extraction'
        Test-Update 'shortcut' "$out\interrupt\interrupt.exe"
        foreach ($point in 'consent','backup','exchanged','registered','rollback') {
            Test-Update $point "$out\interrupt\interrupt.exe"
        }
        Test-OpenDirectory
    }
} catch {
    $failure = $_
} finally {
    try {
        if (Test-Path $uninstall) { Invoke-Setup $uninstall uninstall }
    } catch {
        if (!$failure) { throw }
        Write-Warning "Uninstall also failed: $_"
    }
}
if ($failure) { throw $failure }
$timer = [Diagnostics.Stopwatch]::StartNew()
while ((Test-Path $dir) -or (Test-Path $key) -or (Test-Path $menu)) {
    if ($timer.Elapsed.TotalSeconds -gt 15) { throw 'Installation remains after uninstall' }
    Start-Sleep -Milliseconds 200
}
Test-FolderMenu $false
