# Copyright (C) 2026 briqt
# SPDX-License-Identifier: GPL-3.0-or-later
$ErrorActionPreference='Stop'
$run=Split-Path $PSScriptRoot
$root=Split-Path $run
Set-Location $run
$env:DOTNET_ROOT="$root\dotnet"
$env:DOTNET_CLI_HOME="$root\home"
$env:DOTNET_GENERATE_ASPNET_CERTIFICATE='false'
$env:DOTNET_CLI_TELEMETRY_OPTOUT='1'
$env:DOTNET_NOLOGO='1'
$env:DOTNET_PROCESSOR_COUNT='1'
$env:MSBUILDDISABLENODEREUSE='1'
$env:NUGET_PACKAGES="$root\cache"
$env:NUGET_HTTP_CACHE_PATH="$root\http"
$env:TEMP=$env:TMP="$root\tmp"
$env:LIB="$root\linker\crt;$root\linker\um;$root\linker\ucrt"
$env:PATH="$root\linker\bin;$env:PATH"
[Diagnostics.Process]::GetCurrentProcess().PriorityClass='BelowNormal'
New-Item -Type Directory -Force -Path $env:TEMP,$env:DOTNET_CLI_HOME | Out-Null
$dotnet="$env:DOTNET_ROOT\dotnet.exe"
foreach ($tool in $dotnet,"$root\linker\bin\link.exe") {
    $signature=Get-AuthenticodeSignature -LiteralPath $tool
    if ($signature.Status -ne 'Valid' -or
        $signature.SignerCertificate.GetNameInfo([System.Security.Cryptography.X509Certificates.X509NameType]::SimpleName,$false) -cne 'Microsoft Corporation') {
        throw 'Invalid tool signature or publisher'
    }
}
if ((& $dotnet --version) -ne '10.0.405'){throw 'Unexpected SDK version'}
$lock=Join-Path (Split-Path $root) 'build.lock'
$deadline=(Get-Date).AddMinutes(10)
while ($true) {
    if ((Get-Date) -ge $deadline){throw 'Build queue timeout'}
    if (!(Test-Path $lock) -and (Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory -ge 1048576) {
        try {New-Item -Type Directory -Path $lock|Out-Null;break}
        catch {if (!(Test-Path $lock)){throw}}
    }
    Start-Sleep -Seconds 4
}
try {
    "app $PID" |Set-Content "$lock\owner-app"
    & $dotnet publish app\MokeTerminal.csproj -c Release -o publish -m:1 -p:Platform=x64 -p:UseSharedCompilation=false -p:BuildInParallel=false -p:RestoreLockedMode=true -p:RestoreDisableParallel=true -p:RestoreSources=https://api.nuget.org/v3/index.json -p:IlcUseEnvironmentalTools=true -p:NativeDebugSymbols=false
    if ($LASTEXITCODE){throw 'Publish failed'}
    Copy-Item moke_win.dll publish
    Copy-Item conpty publish -Recurse
    & "$env:SystemRoot\Microsoft.NET\Framework64\v4.0.30319\csc.exe" /nologo /target:library /platform:x64 /reference:System.Drawing.dll /out:Capture.dll tools\Capture.cs
    if ($LASTEXITCODE){throw 'Capture helper build failed'}
} finally {
    Remove-Item -LiteralPath "$lock\owner-app" -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $lock
}

$name='com.mokelabs.terminal.'+(Split-Path -Leaf $run)
$action=New-ScheduledTaskAction -Execute "$PSHOME\powershell.exe" -Argument "-NoProfile -NonInteractive -WindowStyle Hidden -File $PSScriptRoot\Capture.ps1" -WorkingDirectory $run
$principal=New-ScheduledTaskPrincipal -UserId ([Security.Principal.WindowsIdentity]::GetCurrent().Name) -LogonType Interactive -RunLevel Limited
$settings=New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit (New-TimeSpan -Seconds 60) -Priority 7
Register-ScheduledTask -TaskName $name -Action $action -Principal $principal -Settings $settings |Out-Null
try {
    Start-ScheduledTask -TaskName $name
    $deadline=(Get-Date).AddSeconds(62)
    do {
        Start-Sleep -Milliseconds 500
        $task=Get-ScheduledTask -TaskName $name
        $info=Get-ScheduledTaskInfo -TaskName $name
        if ((Get-Date) -gt $deadline){throw 'Capture timeout'}
    } while ($task.State -in 'Running','Queued' -or $info.LastTaskResult -eq 267011)
    Get-Content "$run\capture.log"
    if ($info.LastTaskResult -or !(Test-Path "$run\window.png")){throw 'No screenshot'}
} finally {
    Stop-ScheduledTask -TaskName $name -ErrorAction SilentlyContinue
    Unregister-ScheduledTask -TaskName $name -Confirm:$false
}
