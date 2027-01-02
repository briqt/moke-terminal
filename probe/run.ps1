$ErrorActionPreference = 'Stop'
if($env:GITHUB_ACTIONS -ne 'true' -or !$env:RUNNER_TEMP -or $env:RUNNER_OS -ne 'Windows') {throw 'Windows runner required'}
$root=(New-Item -ItemType Directory C:\measure).FullName
$bin=(Resolve-Path 'build\windows\app\MokeTerminal.exe').Path
$exe="$env:WINDIR\System32\WindowsPowerShell\v1.0\powershell.exe"
$env:MOKE_FILES='1'
$env:MOKE_SPLITS='1'
$env:PROBE_PASSWORD=[guid]::NewGuid().ToString('N')
$env:KEY_PASS='sample-only'
$folder=(New-Item -ItemType Directory "$env:RUNNER_TEMP\host-files").FullName
[IO.File]::WriteAllText("$folder\readme.txt","Here is a sample file.")
$serverInfo=[Diagnostics.ProcessStartInfo]::new((Resolve-Path 'probe\server.exe').Path)
$serverInfo.UseShellExecute=$false
$serverInfo.RedirectStandardOutput=$true
$serverInfo.ArgumentList.Add("$env:ProgramFiles\Git\usr\lib\ssh\sftp-server.exe")
$serverInfo.ArgumentList.Add($folder)
$server=[Diagnostics.Process]::Start($serverInfo)
function Make-Profile([string]$case){
    $homeDir=(New-Item -ItemType Directory "$env:RUNNER_TEMP\profile-$case").FullName
    $env:MOKE_TEST_HOME=$homeDir
    $mode=$case -replace '^used-',''
    $env:PROBE_CASE=$mode
    if(Test-Path "$env:RUNNER_TEMP\delay-connect"){Remove-Item -LiteralPath "$env:RUNNER_TEMP\delay-connect"}
    if($mode -eq 'slowconnect'){[IO.File]::WriteAllText("$env:RUNNER_TEMP\delay-connect",'delay')}
    if(Test-Path "$env:RUNNER_TEMP\rotate-key"){Remove-Item -LiteralPath "$env:RUNNER_TEMP\rotate-key"}
    $sid=[System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value
    & icacls.exe $homeDir /inheritance:r /grant:r "*$($sid):(OI)(CI)F" |Out-Null
    if($LASTEXITCODE){throw 'Profile permissions'}
    if($mode -ne $case){
        $seed="$env:RUNNER_TEMP\profile-seed\.moke"
        if(!(Test-Path $seed)){throw 'No saved profile'}
        Copy-Item -LiteralPath $seed -Destination $homeDir -Recurse -Force
    }
    $ssh=(New-Item -ItemType Directory "$homeDir\.ssh").FullName
    if($mode -eq 'seed' -or $mode -eq 'keyfile'){
        foreach ($key in $(if($mode -eq 'seed'){'first','second','third'}else{'office'})) {
            & .\probe\server.exe fixture-key "$ssh\$key" plain
            if($LASTEXITCODE){throw 'Failed to prepare key'}
        }
    }
    if($mode -eq 'files'){
        foreach($testFile in 'upload.txt','project.txt'){
            if(Test-Path "$folder\$testFile"){Remove-Item -LiteralPath "$folder\$testFile"}
        }
        [IO.File]::WriteAllText("$folder\readme.txt","Here is a sample file.")
    }
    if($mode -in @('empty','draftempty')){return}
    $targets=@('Office')
    if($case -match 'mixed|multi|slow|missing'){$targets=@('Office','Reports','Build')}
    if($case -match 'refresh|many|deleted'){$targets=1..22|ForEach-Object { 'Node-{0:D2}' -f $_ }}
    $lines=@()
    foreach($target in $targets) {
        $user=$target.ToLowerInvariant()
        $lines+="Host $target","    HostName 127.0.0.1","    Port $env:PROBE_PORT","    User $user"
        if($case -match 'keys|mixed|multi|slow|missing'){
            $pass=if(($target -eq 'Reports' -and $case -match 'mixed') -or ($mode -match 'multi' -and $target -ne 'Office')){'encrypted'}else{'plain'}
            if(!($mode -eq 'missing' -and $target -eq 'Reports')) {
                & .\probe\server.exe fixture-key "$ssh\$user" $pass
                if($LASTEXITCODE){throw 'Failed to generate sample key'}
            }
            $lines+="    IdentityFile ~/.ssh/$user"
        }
    }
    if($mode -eq 'nokey'){$lines+='    IdentityFile ~/.ssh/absent','    IdentitiesOnly yes'}
    if($mode -eq 'client'){
        $null=New-Item -ItemType Directory "$homeDir\bin"
        Copy-Item .\probe\server.exe "$homeDir\bin\ssh.exe"
    }
    if($mode -in @('client','no-client','local')){$lines+='    CertificateFile ~/.ssh/sample-cert.pub'}
    if($mode -eq 'jump'){
        $lines+='    ProxyJump Relay','Host Relay','    HostName 127.0.0.1',"    Port $env:PROBE_PORT",'    User relay'
    }
    [IO.File]::WriteAllLines("$ssh\config",$lines,[Text.UTF8Encoding]::new($false))
}
function Normal-Profile {
    $normal=Join-Path $HOME '.moke'
    if(Test-Path $normal){(Get-ChildItem -LiteralPath $normal -Force -File -Recurse | ForEach-Object {"$($_.Length) $($_.LastWriteTimeUtc.Ticks)"}) -join ','}else{'absent'}
}
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class Foreground {
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr w);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr w,System.Text.StringBuilder text,int cch);
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk,byte scan,uint flags,int extra);
}
'@
try{
    $env:PROBE_PORT=$server.StandardOutput.ReadLineAsync().WaitAsync([TimeSpan]::FromSeconds(12)).GetAwaiter().GetResult()
    if(!$env:PROBE_PORT){throw 'No loopback server'}
    $failures=0
    $cases='short','correct','stale','seed','used-short','used-correct','used-new','used-keys'
    foreach($case in $cases){
        Make-Profile $case
        $env:MEASURE=(New-Item -ItemType Directory "$root\$case").FullName
        $before=Normal-Profile
        $clock=[Diagnostics.Stopwatch]::StartNew()
        $capture=Start-Process -FilePath $exe -ArgumentList '-NoProfile','-NonInteractive','-File','probe\record.ps1' -PassThru -WindowStyle Hidden
        try {
            while(!(Test-Path "$env:MEASURE\ready") -and !$capture.HasExited -and $clock.Elapsed.TotalSeconds -lt 20){Start-Sleep -Milliseconds 50}
            if(!(Test-Path "$env:MEASURE\ready")){throw 'No recorder'}
            $p=Start-Process -FilePath $bin -WorkingDirectory "$env:MOKE_TEST_HOME" -PassThru
            $activated=$false
            try {
                while(!$p.HasExited -and $clock.Elapsed.TotalSeconds -lt 115){
                    if(!$activated) {
                        $p.Refresh()
                        if ($p.MainWindowHandle -ne 0) {
                            $activated=[Foreground]::SetForegroundWindow($p.MainWindowHandle)
                        }
                    }
                    if(Test-Path "$env:MEASURE\pick"){
                        $picked=Get-Content -LiteralPath "$env:MEASURE\pick" -Raw
                        $until=[datetime]::UtcNow.AddSeconds(10)
                        do{
                            Start-Sleep -Milliseconds 125
                            $w=[Foreground]::GetForegroundWindow()
                            $class=[Text.StringBuilder]::new(256)
                            $null=[Foreground]::GetClassName($w,$class,$class.Capacity)
                        }until($class.ToString() -eq '#32770' -or [datetime]::UtcNow -gt $until)
                        if($class.ToString() -eq '#32770'){
                            Start-Sleep -Milliseconds 580
                            Set-Clipboard -Value $picked
                            [Foreground]::keybd_event(17,29,0,0)
                            [Foreground]::keybd_event(65,30,0,0)
                            [Foreground]::keybd_event(65,30,2,0)
                            [Foreground]::keybd_event(86,47,0,0)
                            [Foreground]::keybd_event(86,47,2,0)
                            [Foreground]::keybd_event(17,29,2,0)
                            Start-Sleep -Milliseconds 500
                            [Foreground]::keybd_event(13,28,0,0)
                            [Foreground]::keybd_event(13,28,2,0)
                        }
                        Remove-Item -LiteralPath "$env:MEASURE\pick"
                    }
                    Start-Sleep -Milliseconds 120
                }
            } finally {
                if(!$p.HasExited){$p.Kill($true);$p.WaitForExit(10000)|Out-Null}
            }
        } finally {
            [IO.File]::WriteAllText("$env:MEASURE\stop","")
            if(!$capture.WaitForExit(12000)){$capture.Kill($true);throw 'Capture timeout'}
        }
        if((Normal-Profile) -ne $before){throw 'Unexpected profile change'}
        Write-Output "Recorded $case"
        if(Test-Path "$env:MEASURE\steps.txt"){Get-Content "$env:MEASURE\steps.txt"}
        if($p.ExitCode -ne 0 -or !(Test-Path "$env:MEASURE\done")){ $failures++ }
        if($failures -ge 12){throw 'Four incomplete runs'}
    }
    if($failures){throw "$failures incomplete runs"}
}finally{
    if(!$server.HasExited){$server.Kill($true);$server.WaitForExit(5000)|Out-Null}
    $server.StandardOutput.ReadToEnd()|Out-File "$root\server.txt"
}
