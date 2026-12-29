#requires -Version 7.4
# Copyright (C) 2026 briqt
# SPDX-License-Identifier: GPL-3.0-or-later
# Run only on a disposable Windows runner.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$out = (Resolve-Path "$PSScriptRoot\..\..\build\windows").Path
$installer = @(Get-ChildItem "$out\*-windows-x64-setup.exe")
if ($installer.Count -ne 1) { throw 'Expected one installer' }
$version = $installer[0].VersionInfo.ProductVersion.TrimEnd()
$dir = "$env:LOCALAPPDATA\Programs\Moke Terminal"
$menu = Join-Path ([Environment]::GetFolderPath('Programs')) 'Moke Terminal.lnk'
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\com.mokelabs.terminal_is1'
$app = "$dir\MokeTerminal.exe"
$uninstall = "$dir\unins000.exe"

function Invoke-Setup($Exe, $Phase) {
    $log = "$out\$Phase.log"
    $argsForSetup = "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /LOG=`"$log`""
    if ($Phase -ne 'uninstall') { $argsForSetup += ' /SP-' }
    $process = Start-Process $Exe -PassThru -ArgumentList $argsForSetup
    if (!$process.WaitForExit(90000) -or $process.ExitCode) {
        Get-Content $log -Tail 30
        throw "Failed to $Phase"
    }
    Write-Host "$Phase completed"
}

function Test-Window {
    $process = Start-Process $app -PassThru
    try {
        $timer = [Diagnostics.Stopwatch]::StartNew()
        do {
            if ($process.WaitForExit(200)) { throw "Early exit $($process.ExitCode)" }
            $process.Refresh()
            if ($timer.Elapsed.TotalSeconds -gt 45) { throw 'No main window' }
        } until ($process.MainWindowHandle -ne 0 -and $process.Responding)
        Write-Host "Window ready after $($timer.ElapsedMilliseconds) ms"
        if (!$process.CloseMainWindow() -or !$process.WaitForExit(30000) -or $process.ExitCode) {
            throw 'Window did not close cleanly'
        }
    } finally {
        if (!$process.HasExited) { $process.Kill($true) }
        $process.Dispose()
    }
}

if ((Test-Path $dir) -or (Test-Path $menu) -or (Test-Path $key)) { throw 'Expected a clean runner' }
try {
    foreach ($phase in 'install', 'reinstall') {
        Invoke-Setup $installer[0].FullName $phase
        if ((Get-ItemProperty $key).DisplayVersion -cne $version -or !(Test-Path $menu)) {
            throw 'Missing or incorrect per-user registration'
        }
        foreach ($file in Get-ChildItem "$out\app" -File -Recurse) {
            $path = Join-Path $dir ([IO.Path]::GetRelativePath("$out\app", $file.FullName))
            if ((Get-FileHash $file.FullName).Hash -ne (Get-FileHash $path).Hash) { throw "Mismatch in $path" }
        }
        # Include the uninstaller generated during setup.
        python -I "$PSScriptRoot\check-imports.py" $dir $installer[0].FullName
        Test-Window
    }
} finally {
    if (Test-Path $uninstall) { Invoke-Setup $uninstall uninstall }
}
$timer = [Diagnostics.Stopwatch]::StartNew()
while ((Test-Path $dir) -or (Test-Path $key) -or (Test-Path $menu)) {
    if ($timer.Elapsed.TotalSeconds -gt 15) { throw 'Installation remains after uninstall' }
    Start-Sleep -Milliseconds 200
}
