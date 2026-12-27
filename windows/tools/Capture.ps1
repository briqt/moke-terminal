# Copyright (C) 2026 briqt
# SPDX-License-Identifier: GPL-3.0-or-later
$ErrorActionPreference='Stop'
$run=Split-Path $PSScriptRoot
Set-Location $run
$env:MOKE_TEST_HOME="$run\home"
$env:TEMP=$env:TMP=$env:MOKE_TEST_HOME
$process=$null
try {
    New-Item -Type Directory -Path $env:MOKE_TEST_HOME |Out-Null
    Add-Type -AssemblyName System.Drawing
    Add-Type -Path "$run\Capture.dll"
    $idle=[TestWindow]::Idle()
    "Idle milliseconds $idle"|Set-Content capture.log
    if ($idle -lt 600000) {throw 'Desktop recently used'}
    $process=Start-Process "$run\publish\MokeTerminal.exe" -WorkingDirectory $env:MOKE_TEST_HOME -PassThru
    $deadline=(Get-Date).AddSeconds(12)
    do {
        Start-Sleep -Milliseconds 150
        $process.Refresh()
        if ($process.HasExited -or (Get-Date) -gt $deadline){throw 'No window'}
    } until ($process.MainWindowHandle -ne 0)
    Start-Sleep -Seconds 3
    [TestWindow]::Capture($process.MainWindowHandle,$process.Id,"$run\window.png")
    [void]$process.CloseMainWindow()
    if (!$process.WaitForExit(15000) -or $process.ExitCode){throw 'Application shutdown failed'}
} catch {
    $_.Exception.Message |Add-Content capture.log
    exit 1
} finally {
    if ($process -and !$process.HasExited){$process.Kill(); [void]$process.WaitForExit(2000)}
}
