#requires -Version 7.4
# Copyright (C) 2026 briqt
# SPDX-License-Identifier: GPL-3.0-or-later
param([string]$Tag, [switch]$Test)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$ProgressPreference = 'SilentlyContinue'
$root = (Resolve-Path "$PSScriptRoot\..\..").Path
Set-Location $root
$version = ([xml](Get-Content -Raw windows/app/MokeTerminal.csproj)).Project.PropertyGroup.Version
if ($Tag -and "v$version" -cne $Tag) { throw 'Windows project version does not match the tag' }

$out = "$root\build\windows"
$payload = "$out\app"
$target = 'x86_64-pc-windows-msvc'
$env:PYTHONUTF8 = '1'
$env:CARGO_INCREMENTAL = '0'
$env:CARGO_TARGET_DIR = "$out\target"
$env:CARGO_PROFILE_DEV_DEBUG = '0'
$env:AWS_LC_SYS_PREBUILT_NASM = '1'
$env:MOKE_VT_NATIVE = "$out\vt"
$env:NUGET_PACKAGES = "$out\packages"
$env:DOTNET_CLI_TELEMETRY_OPTOUT = '1'
$env:DOTNET_GENERATE_ASPNET_CERTIFICATE = 'false'
$env:DOTNET_NOLOGO = '1'
# Start with a fresh payload. An old DLL must never enter the installer.
New-Item -ItemType Directory $out | Out-Null

function Get-VerifiedFile($Url, $Path, $Digest, $Algorithm = 'SHA256') {
    curl.exe -q --proto '=https' -fsSL --retry 3 --max-time 300 -o $Path $Url
    if ((Get-FileHash -LiteralPath $Path -Algorithm $Algorithm).Hash -ne $Digest) {
        throw "Unexpected digest for $Url"
    }
}

function New-TestProfile {
    $env:MOKE_TEST_HOME = (New-Item -ItemType Directory "$out\profiles\$([guid]::NewGuid())" -Force).FullName
}

# Run independent test suites even when a previous suite failed.
$failures = [Collections.Generic.List[string]]::new()
function Invoke-TestSuite($Program, [string[]]$Arguments = @()) {
    New-TestProfile
    $PSNativeCommandUseErrorActionPreference = $false
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) {
        $failures.Add("$Program $Arguments (exit $LASTEXITCODE)")
    }
}

function Test-RustLibraries {
    # Cargo tells us where each executable lives. Stage the console there so
    # the tests exercise the shipped host, including its process lifetime.
    $argsForTest = @('test', '--locked', '--target', $target, '--lib', '--no-run', '--message-format=json-render-diagnostics')
    $core = cargo @argsForTest --manifest-path ../../core/Cargo.toml -p moke-pty -p moke-desktop -p moke-domain -p moke-vt
    $native = cargo @argsForTest
    $binaries = @{}
    foreach ($line in $core + $native) {
        $message = $line | ConvertFrom-Json
        if ($message.reason -eq 'compiler-artifact' -and $message.profile.test -and $message.executable) {
            $binaries[$message.target.name] = $message.executable
        }
    }
    foreach ($name in 'moke_pty','moke_desktop','moke_domain','moke_vt','moke_win') {
        $exe = $binaries[$name]
        if (!$exe) { throw "Missing test binary for $name" }
        $dest = Join-Path (Split-Path $exe) conpty
        if (!(Test-Path $dest)) { Copy-Item "$payload\conpty" $dest -Recurse }
        $dest = Join-Path (Split-Path $exe) fonts
        if (!(Test-Path $dest)) { Copy-Item ../../app/src/main/res/font $dest -Recurse }
        Invoke-TestSuite $exe '--test-threads=1'
    }
    # The native integration tests each need their own process and empty profile.
    $exe = $binaries['moke_win']
    $cases = & $exe --ignored --list --format terse | Where-Object { $_.EndsWith(': test') }
    if (!$cases) { throw 'Missing isolated native tests' }
    foreach ($case in $cases) {
        Invoke-TestSuite $exe @('--ignored', '--exact', $case.Substring(0, $case.Length - 6))
    }
}

# Use the Windows image's C++ desktop workload and SDK.
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$vs = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 `
    Microsoft.VisualStudio.Component.Windows11SDK.26100 -format json | ConvertFrom-Json
if (!$vs -or !$vs.installationVersion) { throw 'Expected Visual Studio with C++ tools and SDK 26100' }
$tools = "$($vs.installationPath)\VC\Tools\MSVC"
$toolset = (Get-Content "$($vs.installationPath)\VC\Auxiliary\Build\Microsoft.VCToolsVersion.default.txt" -Raw).Trim()
Write-Host "Runner image: $env:ImageOS $env:ImageVersion"
Write-Host "Visual Studio $($vs.installationVersion), MSVC $toolset"
foreach ($name in 'cl.exe','link.exe') {
    $file = "$tools\$toolset\bin\Hostx64\x64\$name"
    $hash = Get-FileHash -LiteralPath $file -Algorithm SHA256
    Write-Host "$name SHA256 $($hash.Hash)"
    $signature = Get-AuthenticodeSignature -LiteralPath $file
    $cert = $signature.SignerCertificate
    if ($signature.Status -ne 'Valid' -or !$cert -or
        $cert.GetNameInfo([System.Security.Cryptography.X509Certificates.X509NameType]::SimpleName, $false) -cne 'Microsoft Corporation' -or
        ($cert.SubjectName.Decode([System.Security.Cryptography.X509Certificates.X500DistinguishedNameFlags]::UseNewLines) -split '\r?\n') -cnotcontains 'O=Microsoft Corporation') {
        throw "Invalid signature or unexpected publisher for $name"
    }
}

Write-Host '::group::Build the network helper and its notices'
Push-Location netbridge
try {
    $env:GOTOOLCHAIN = 'local'
    $env:GOWORK = 'off'
    go mod download
    go mod verify
    git diff --exit-code HEAD -- go.mod go.sum
} finally { Pop-Location }
$python = python -I -c "import sys; from pathlib import Path; print(Path(sys.executable).as_posix())"
& "$env:ProgramFiles\Git\bin\bash.exe" scripts/build-netbridge-host.sh windows amd64 $python
$licenses = New-Item -ItemType Directory "$payload\licenses"
Copy-Item "$root\build\netbridge\windows-amd64\moke-netbridge.exe" $payload
Copy-Item "$root\build\netbridge\windows-amd64\moke-netbridge.exe.licenses.txt" "$licenses\network.txt"
Write-Host '::endgroup::'

Write-Host '::group::Build the terminal engine'
python -X utf8 scripts/vt/native.py fetch
python -X utf8 scripts/vt/native.py build-host $env:MOKE_VT_NATIVE
python -I scripts/windows/stage-conpty.py $payload
Write-Host '::endgroup::'

Write-Host '::group::Build the native host and collect notices'
$env:RUSTUP_TOOLCHAIN = python -I -c "import tomllib; print(tomllib.load(open('core/rust-toolchain.toml', 'rb'))['toolchain']['channel'])"
Get-VerifiedFile "https://static.rust-lang.org/dist/channel-rust-$env:RUSTUP_TOOLCHAIN.toml" `
    "$out\rust.toml" '5b7037aed7436905b9c8ebc5af92554df9e045408a294a8f08f216ff7687d273'
rustup toolchain install $env:RUSTUP_TOOLCHAIN --profile minimal --component rust-docs --no-self-update
# rustup authenticates its downloads against its manifest. Compare the
# component digests it used with those in the pinned release manifest.
$sysroot = Split-Path (Split-Path (rustup which rustc))
@'
import sys, tomllib
from pathlib import Path
release, installed = [tomllib.loads(Path(p).read_text(encoding="utf-8")) for p in sys.argv[1:3]]
for name in ("cargo", "rustc", "rust-std", "rust-docs"):
    want, got = [m["pkg"][name]["target"][sys.argv[3]] for m in (release, installed)]
    if any(want[key] != got[key] for key in ("hash", "xz_hash")):
        sys.exit(f"Unexpected Rust component: {name}")
'@ | python -I - "$out\rust.toml" "$sysroot\lib\rustlib\multirust-channel-manifest.toml" $target
# Load the host's Hybrid CRT flags from windows/native/.cargo/config.toml.
Push-Location windows/native
try {
    cargo build --release --lib --target $target --locked
    Copy-Item "$env:CARGO_TARGET_DIR\$target\release\moke_win.dll" $payload
    cargo metadata --locked --format-version 1 > "$out\metadata.json"
    cargo tree --locked --target $target -e normal,no-proc-macro --prefix none --format '{p}' > "$out\tree.txt"
    $libdir = rustc --print target-libdir --target $target
    python -B -X utf8 ../../scripts/rust-notices.py "$out\metadata.json" "$out\tree.txt" $libdir "$licenses\rust.txt"
    Copy-Item "$env:MOKE_VT_NATIVE\NOTICES.txt" "$licenses\terminal.txt"
    Copy-Item ../../LICENSE $payload
    # The symbol fonts are the Android app's, and so are their notices.
    $notices = [IO.File]::ReadAllText("$root\app\src\main\assets\notices\app.txt")
    $fonts = [regex]::Match($notices, '(?ms)^== JetBrains Mono, Noto Sans Symbols 2 ==.*^== Symbols Nerd Font Mono ==.*?(?=^== |\z)').Value
    if (!$fonts) { throw 'Missing font notices' }
    # The text font of the Android app is not in this package.
    $fonts = $fonts -replace '(?m)^JetBrains Mono: .*\r?\n\r?\n' -replace 'JetBrains Mono, (?=Noto)' -replace '\(see JetBrains Mono\)', '(see Noto Sans Symbols 2)'
    if ($fonts -match 'JetBrains') { throw 'Font notices name a font that is not shipped' }
    $apache = [IO.File]::ReadAllText("$root\LICENSE-APACHE-2.0.txt")
    [IO.File]::WriteAllText("$licenses\fonts.txt", $fonts.Replace('(see AndroidX)', '(see below)') + "== Apache License 2.0 ==`n`n$apache")
    if ($Test) {
        Write-Host '::endgroup::'
        Write-Host '::group::Run Windows Rust tests'
        cargo build --lib --target $target --locked
        Test-RustLibraries
    }
} finally { Pop-Location }
Write-Host '::endgroup::'

Write-Host '::group::Publish the x64 application'
Get-VerifiedFile 'https://builds.dotnet.microsoft.com/dotnet/Sdk/10.0.405/dotnet-sdk-10.0.405-win-x64.zip' `
    "$out\sdk.zip" '0f6f74b00a3a610520f722ae54ef00fdd5039df797eae23f42ed705a0d7d156759ca4aedbf888f5039d60d75e9a547e330e03e3f73a567a06c519fb09237c282' SHA512
$env:DOTNET_ROOT = (New-Item -ItemType Directory "$out\dotnet").FullName
tar.exe -xf "$out\sdk.zip" -C $env:DOTNET_ROOT
$env:PATH = "$env:DOTNET_ROOT;$env:PATH"
if ((dotnet --version) -ne '10.0.405') { throw 'Unexpected .NET SDK' }
dotnet publish windows/app/MokeTerminal.csproj -c Release -r win-x64 -p:Platform=x64 `
    -p:RestoreLockedMode=true -p:NativeDebugSymbols=false -o $payload
python -I scripts/windows/stage-conpty.py $payload --check
if ((Get-Item "$payload\MokeTerminal.exe").VersionInfo.ProductVersion -cne $version) { throw 'Wrong app version' }
foreach ($file in 'moke-netbridge.exe','licenses\network.txt','MainWindow.xbf','MokeTerminal.pri','Microsoft.UI.Xaml.dll','Microsoft.WindowsAppRuntime.dll',
    'fonts\noto_sans_symbols2.ttf','fonts\symbols_nerd_font.ttf','licenses\fonts.txt') {
    if (!(Test-Path "$payload\$file" -PathType Leaf)) { throw "Missing $file" }
}
# The runtime packs and the UI packages contain several identical license files.
$seen = @{}
$packages = (Get-Content -Raw windows/app/packages.lock.json | ConvertFrom-Json -AsHashtable).dependencies
foreach ($entry in $packages['net10.0-windows10.0.19041'].GetEnumerator()) {
    if ($entry.Key -notmatch '^Microsoft\.(WindowsAppSDK\.|Web\.WebView2$)') { continue }
    $dir = "$env:NUGET_PACKAGES\$($entry.Key)\$($entry.Value.resolved)"
    $files = Get-ChildItem $dir -File | Where-Object Name -Match 'license|notice|thirdparty|redist'
    if (!$files) { throw "No notices in $dir" }
    foreach ($file in $files) {
        $digest = (Get-FileHash $file.FullName).Hash
        if (!$seen[$digest]) {
            Copy-Item $file.FullName "$licenses\$($entry.Key)-$($file.Name)"
            $seen[$digest] = $true
        }
    }
}
$runtime = "$env:NUGET_PACKAGES\microsoft.netcore.app.runtime.win-x64\$($packages['net10.0-windows10.0.19041']['Microsoft.DotNet.ILCompiler'].resolved)"
foreach ($file in 'LICENSE.TXT','THIRD-PARTY-NOTICES.TXT') {
    Copy-Item "$runtime\$file" "$licenses\dotnet-$file"
}
if ($Test) {
    Write-Host '::endgroup::'
    Write-Host '::group::Run C# host tests'
    dotnet build windows/app/tests/HostTests.csproj -o "$out\tests" --artifacts-path "$out\artifacts"
    Copy-Item "$env:CARGO_TARGET_DIR\$target\debug\moke_win.dll" "$out\tests"
    Copy-Item "$payload\conpty" "$out\tests" -Recurse
    # SafeDirectories searches the executable's directory for moke_win.dll.
    $env:DOTNET_ROOT_X64 = $env:DOTNET_ROOT
    Invoke-TestSuite "$out\tests\HostTests.exe"
}
Write-Host '::endgroup::'

Write-Host '::group::Check runtime imports and compile the unsigned installer'
Copy-Item windows/installer/moke-terminal.iss $out
Get-VerifiedFile 'https://raw.githubusercontent.com/jrsoftware/issrc/6ef32198ef1f7b7b375cd4b6b90896c2a58eb4c2/Files/Languages/ChineseSimplified.isl' `
    "$out\ChineseSimplified.isl" 'e0b0b350e2245f3c5e65586dfe43d574f6e7f06f2261149aba284954b3fc9a8d'
Get-VerifiedFile 'https://github.com/jrsoftware/issrc/releases/download/is-6_7_4/innosetup-6.7.4.exe' `
    "$out\inno.exe" 'a549929319f9120716677c685535ca4671e4b937b5fdc87e2585f32d8eb30e8c'
$signature = Get-AuthenticodeSignature "$out\inno.exe"
if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.GetNameInfo('SimpleName', $false) -cne 'Pyrsys B.V.') {
    throw 'Unexpected installer compiler signature'
}
$setup = Start-Process "$out\inno.exe" -PassThru -ArgumentList `
    "/PORTABLE=1 /CURRENTUSER /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP- /DIR=`"$out\inno`""
if (!$setup.WaitForExit(90000) -or $setup.ExitCode) { throw 'Compiler extraction failed' }
if ((Get-FileHash "$out\inno\ISCC.exe").Hash -ne 'f02fa0e5f237b47d7ed1edae9b991866ec94fe02af61eb6a73e94f92fe8e0604') {
    throw 'Unexpected installer compiler'
}
& "$out\inno\ISCC.exe" /Qp "/DAppVersion=$version" "/DPayloadDir=$payload" "/O$out" "$out\moke-terminal.iss"
$installer = Get-Item "$out\moke-terminal-v$version-windows-x64-setup.exe"
if ($installer.VersionInfo.ProductVersion.TrimEnd() -cne $version) { throw 'Wrong installer version' }
python -I scripts/windows/check-imports.py $payload $installer.FullName
Get-FileHash $installer.FullName
Write-Host '::endgroup::'
if ($failures.Count) { throw "Failed test suites: $($failures -join ', ')" }
