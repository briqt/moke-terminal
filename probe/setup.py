from pathlib import Path
s=Path('scripts/windows/build.ps1').read_text()
prefix=s[:s.index("if (!$TestOnly) {\n    Write-Host '::group::Build the network helper")]
vt=s[s.index("Write-Host '::group::Build the terminal engine"):s.index("# Load the host")]
sdk=s[s.index('Write-Host "::group::Set up the $Arch .NET SDK"'):s.index('if (!$TestOnly) {\n    Write-Host "::group::Publish the $Arch application"')]
publish=s[s.index('dotnet publish windows/app'):s.index('python -I scripts/windows/stage-conpty.py $payload --arch $Arch --check')]
vt=vt[vt.index("    $env:MOKE_VT_NATIVE ="):vt.index("    # The native build checks")]+vt[vt.index("python -I scripts/windows/stage-conpty.py"):]
Path('scripts/windows/measure.ps1').write_text(prefix+sdk+'''Write-Host '::endgroup::'
dotnet build windows/app/MokeTerminal.csproj -c Release -r $rid "-p:Platform=$platform" "-p:Version=$version" -p:RestoreLockedMode=true
'''+vt+r'''
Push-Location windows/native
try {
    cargo build --release --lib --target $target --locked
    Copy-Item "$env:CARGO_TARGET_DIR\$target\release\moke_win.dll" $payload
} finally { Pop-Location }
'''+publish+r'''
python -I scripts/windows/stage-conpty.py $payload --arch $Arch --check
dotnet build windows/app/tests/HostTests.csproj "-p:Platform=$platform" -o "$out\tests" --artifacts-path "$out\artifacts"
Copy-Item "$payload\moke_win.dll" "$out\tests"
Copy-Item "$payload\conpty" "$out\tests" -Recurse
New-TestProfile
& "$out\tests\HostTests.exe" --protocol
''')
p=Path('windows/native/src/preferences.rs');t=p.read_text()
i=t.index('pub(crate) fn test_home()')
p.write_text(t[:t.index('    #[cfg(debug_assertions)]',i)]+'''    let path=PathBuf::from(std::env::var_os("MOKE_TEST_HOME").expect("isolated profile"));
    assert!(path.is_absolute());
    Some(path)
'''+t[t.index('\n}',i):])
import shutil
app=Path('windows/app')
for name in ('Journey.cs','JourneyHosts.cs','JourneySession.cs','JourneyFeatures.cs','JourneyReturn.cs'):
    shutil.copyfile('probe/'+name,app/name)
def replace(p,old,new):
    data=p.read_text()
    assert data.count(old)==1,(p,old)
    p.write_text(data.replace(old,new))
replace(app/'MainWindow.xaml.cs','        updateTimer.Start();','        Journey();')
replace(app/'Strings.cs','CultureInfo.CurrentUICulture.TwoLetterISOLanguageName == "zh"', 'Environment.GetEnvironmentVariable("MEASURE") != null')
replace(app/'MainWindow.xaml.cs','else if (pendingDirectories.Count == 0) Open();','else if (pendingDirectories.Count == 0) Open("cmd");')

# Run the original import flow against the same isolated catalog.
s=Path('probe/import-before.txt').read_text()
prefix=s[:s.index('    private sealed record KeyFile')]
prior=s[s.index('    private void ImportHosts('):s.index('    private static FrameworkElement ImportHeading(')]
prior+=s[s.index('    private void ChooseKeys('):]
prior=prior.replace('ChooseKeys(', 'PriorChooseKeys(').replace('ImportHosts(', 'PriorImportHosts(')
(app/'PriorImport.cs').write_text(prefix+prior)
replace(app/'ConfigImport.cs','        var (surface, fields, back) = FormPage(Strings.ImportTitle, ShowList);','''        if (JourneyCase.StartsWith("before")) { PriorImportHosts(only, files); return; }
        var (surface, fields, back) = FormPage(Strings.ImportTitle, ShowList);''')
replace(app/'ConfigImport.cs','                    progress.Text = Strings.ReadingKeys(++index, total);','''                    progress.Text = Strings.ReadingKeys(++index, total);
                    if (JourneyCase=="slow" && index==2) await Task.Delay(1900);''')
replace(app/'ConfigImport.cs','        if (keys.Ok()) saved.AddRange', '        Step("key choices "+needed.Count);\\n        if (keys.Ok()) saved.AddRange'.replace('\\n','\n'))
replace(app/'HostForm.cs','        HostList.Visibility = Visibility.Visible;', '        Step("host list");\n        HostList.Visibility = Visibility.Visible;')
replace(app/'FormLayout.cs','        var back = new Button { Style = StyleFor("Tool")', '        Step("form "+title);\n        var back = new Button { Style = StyleFor("Tool")')
replace(app/'Hosts.cs','        var open = new Button { Content = grid', '        var open = new Button { Tag = id, Content = grid')

