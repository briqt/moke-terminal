// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;

namespace MokeTerminal;
public sealed partial class MainWindow
{
    private async Task ShowLauncher()
    {
        await Tap(Drop,"new session menu");
        await Until(()=>shellMenu.IsOpen,"menu");
        await Task.Delay(460);
        Step("choices "+string.Join(" | ",choices.Children.OfType<Button>().Select(b=>AutomationProperties.GetName(b))));
    }
    private async Task PendingDraft(bool empty)
    {
        async Task LastChoice(){
            await ShowLauncher();
            await Tap(choices.Children.OfType<Button>().Last(),"last item");
        }
        if(empty)await LastChoice();
        else {
            await PressKeys("Ctrl+Shift+H",17,16,72);
            await Until(()=>browsing,"host page");
            await Tap(AddHost,"add host",true);
        }
        await Until(()=>hostForm && editPage!=null,"new draft");
        var original=editPage;
        Step("leave unchanged draft");
        await LastChoice();
        await Until(()=>original!=editPage && discardHost==null,"unchanged draft left");
        if(!empty){
            Step("search focus "+AtFocus());
            await Tap(AddHost,"new draft",true);
        }
        await Until(()=>hostForm && editPage!=null,"second draft");
        var field=Named<TextBox>(editPage!,Strings.HostName);
        await SetInput(field,"Pending changes");
        await Tap(HostsButton,"sidebar hosts");
        if(field.Text!="Pending changes"||!hostForm)throw new Exception("changed draft missing");
        await LastChoice();
        await Until(()=>discardHost!=null,"discard request");
        Step("discard dialog "+AtFocus());
        await Task.Delay(680);
        await PressKeys("Enter to continue editing",13);
        await Until(()=>discardHost==null,"keep editing");
        if(field.Text!="Pending changes"||!hostForm)throw new Exception("text changed");
        await LastChoice();
        await Until(()=>discardHost!=null,"confirm discard");
        await Task.Delay(720);
        await Tap(Contents<Button>(discardHost!).First(b=>b.Name=="PrimaryButton"),"discard");
        await Until(()=>discardHost==null,"discarded");
        await Task.Delay(530);
        Step("draft after discard editor="+editingHost+" "+AtFocus());
    }
    private async Task DeletedFocus()
    {
        await PressKeys("Ctrl+Shift+H",17,16,72);
        await Until(()=>browsing && configuration.Count==22,"host page");
        await SetInput(HostSearch,"node-");
        var before=Card("Node-18");
        before.StartBringIntoView();
        await Task.Delay(550);
        before.Focus(FocusState.Keyboard);
        await Task.Delay(620);
        var file=Path.Combine(Profile,".ssh","config");
        var lines=await File.ReadAllLinesAsync(file);
        Step("remove focused entry Node-18");
        await File.WriteAllLinesAsync(file,lines.Take(68).Concat(lines.Skip(72)));
        await Until(()=>configuration.Count==21,"deleted host");
        await Task.Delay(760);
        Step("after delete "+AtFocus()+" next="+(FocusManager.GetFocusedElement(Root.XamlRoot)==Card("Node-19")));
        await SetInput(HostSearch,"Node-19");
        Card("Node-19").Focus(FocusState.Keyboard);
        await Task.Delay(650);
        Step("remove only matching host");
        await File.WriteAllLinesAsync(file,lines.Take(68).Concat(lines.Skip(76)));
        await Until(()=>configuration.Count==20,"no matching host");
        await Task.Delay(710);
        Step("no remaining entry "+AtFocus());
    }
    private async Task DefaultJourney()
    {
        var result=new TaskCompletionSource<System.Text.Json.JsonElement>(TaskCreationOptions.RunContinuationsAsynchronously);
        if(!host.Send("saveHost",args:new(){["name"]="Office",["address"]="127.0.0.1",["port"]=int.Parse(TestPort),
            ["tmux"]=false,["user"]="other",["auth"]="password"},complete:r=>result.TrySetResult(r.Clone())))
            throw new Exception("new host");
        var saved=await result.Task.WaitAsync(TimeSpan.FromSeconds(14));
        if(!saved.Ok())throw new Exception("sample "+saved.Str("code"));
        ReadHosts();
        await Until(()=>savedHosts?.Any(h=>h.Name=="Office")==true,"saved");
        var target=savedHosts!.First(h=>h.Name=="Office");
        await ShowLauncher();
        await PressKeys("Escape",27);
        Step("set saved Office as default");
        SetDefault(OpenChoice.For(target));
        await Until(()=>!defaultPending && defaultId.Names(target),"set default");
        await Task.Delay(750);
        await ShowLauncher();
        await PressKeys("Escape",27);
        await Tap(Add,"open default host");
        await SignIn();
    }
    private async Task HostJourney()
    {
        if(JourneyCase=="default"){await DefaultJourney();return;}
        if(JourneyCase is "draft" or "draftempty"){await PendingDraft(JourneyCase=="draftempty");return;}
        if(JourneyCase=="deleted"){await DeletedFocus();return;}
        if(JourneyCase is "first" or "many" or "empty"){
            await ShowLauncher();
            if(JourneyCase=="first"){
                var first=choices.Children.OfType<Button>().FirstOrDefault(b=>AutomationProperties.GetName(b)=="Office");
                if(first!=null)await Tap(first,"Office in menu");
                else {
                    await Tap(choices.Children.OfType<Button>().Last(),"all hosts");
                    await Until(()=>browsing,"all hosts");
                    await SetInput(HostSearch,"Office");
                    await Tap(Card("Office"),"Office in search",true);
                }
                await SignIn();
                await PressKeys("Ctrl+Shift+H",17,16,72);
                await Until(()=>browsing && configuration.Count>0,"host list");
                await Tap(Card("Office"),"Office card",true);
                await SignIn();
                return;
            }
            var all=choices.Children.OfType<Button>().Last();
            await Tap(all,"last menu entry");
            await Until(()=>browsing,"hosts from launcher");
            await Task.Delay(620);
            Step($"hosts focus={AtFocus()} editor={editingHost}");
            return;
        }
        await PressKeys("Ctrl+Shift+H",17,16,72);
        await Until(()=>browsing && configuration.Count>0,"hosts");
        if(JourneyCase=="refresh"){
            await PressKeys("type N",78);
            await PressKeys("type o",79);
            var item=Card("Node-18");
            Step("scroll to Node-18 and focus it");
            item.StartBringIntoView();
            await Task.Delay(510);
            item.Focus(FocusState.Keyboard);
            await Task.Delay(480);
            Step($"before offset={HostList.VerticalOffset} search={HostSearch.Text} focus={AtFocus()}");
            string source=Path.Combine(Environment.GetEnvironmentVariable("MOKE_TEST_HOME")!,".ssh","config");
            Step("append a configuration entry");
            await File.AppendAllTextAsync(source,"\nHost Node-23\n    HostName 127.0.0.1\n    User added\n");
            await Until(()=>configuration.Count>=23,"refresh",19000);
            await Task.Delay(720);
            Step($"after offset={HostList.VerticalOffset} search={HostSearch.Text} focus={AtFocus()}");
            await Task.Delay(620);
            await ShowLauncher();
            await Tap(choices.Children.OfType<Button>().Last(),"all hosts");
            await Task.Delay(460);
            Step($"all hosts offset={HostList.VerticalOffset} search={HostSearch.Text} focus={AtFocus()}");
            return;
        }
        await ImportJourney();
    }
    private Button Card(string name)
    {
        var id=configuration.First(h=>h.Name==name).Id;
        return Contents<Button>(Cards).First(b=>b.Tag as string==id);
    }
    private async Task PromptThroughTerminal(Connection remote,string value){
        var question=remote.ServerQuestion;
        await Until(()=>view.HasFocus&&remote.AcceptsInput,"terminal question");
        await Task.Delay(710);
        if(question==0||question!=remote.ServerQuestion||remote!=current?.Remote)throw new Exception("question changed");
        Step("enter disposable credential in the active terminal");
        if(!host.Text(current.Id,value))throw new Exception("terminal input rejected");
        await Task.Delay(160);
        await PressKeys("submit",13);
        await Until(()=>remote.ServerQuestion!=question,"question ended");
    }
    private async Task SignIn()
    {
        await Until(()=>current?.Remote!=null,"login row");
        var remote=current!.Remote!;
        for(int i=0;i<4;i++){
            await Until(()=>remote.ActiveQuestion!=null||remote.ServerQuestion!=0||remote.Stage is "ready" or "disconnected","login prompt");
            if(remote.ServerQuestion!=0){
                await PromptThroughTerminal(remote,Environment.GetEnvironmentVariable("PROBE_PASSWORD")!);
                continue;
            }
            if(remote.ActiveQuestion is not {} question)break;
            await Task.Delay(650);
            Step(question.Trust?"accept loopback fingerprint":"submit disposable password");
            view.JourneyAnswer(question);
            await Task.Delay(500);
        }
        Step("login "+remote.Stage);
        if(remote.Stage!="ready")throw new Exception("login "+remote.Error);
        await Task.Delay(610);
    }
    private async Task ImportJourney()
    {
        var link=Contents<HyperlinkButton>(Cards).First(b=>b.Content as string==Strings.Import);
        await Tap(link,"import configuration",true);
        await Until(()=>editingHost && !hostWrite && editPage!=null,"import page");
        CheckBox? Option()=>Contents<CheckBox>(HostEditor).FirstOrDefault(b=>b.Content is TextBlock && b.Visibility==Visibility.Visible);
        if(JourneyCase!="jump"){
            await Until(()=>Option()!=null,"include keys");
            if(Option()!.IsChecked!=true)await Tap(Option()!,"include private keys");
        }
        var count=configuration.Count;
        var commit=Contents<Button>(HostEditor).First(b=>b.Content as string==Strings.ImportCount(count));
        HostEditor.IsEnabledChanged+=(_,_)=>Step("editor enabled="+HostEditor.IsEnabled);
        var old=editPage;
        await Tap(commit,"import "+count);
        await Until(()=>old!=editPage && !hostWrite,"finish import",24000);
        await Task.Delay(720);
        Step("imported "+savedHosts?.Count+" editor="+editingHost+" focus="+AtFocus());
        if(JourneyCase is "mixed" or "multi" or "mixedbad" or "multibad"){
            var boxes=Contents<PasswordBox>(HostEditor).Where(b=>b.Visibility==Visibility.Visible).ToArray();
            if(boxes.Length==0)throw new Exception("no prompt");
            var done=Labeled(HostEditor,Strings.Done);
            if(JourneyCase is "mixedbad" or "multibad"){
                Step("enter one wrong sample passphrase");
                boxes[0].Password="mistyped";
                if(JourneyCase=="multibad"){
                    boxes[1].Focus(FocusState.Keyboard);
                    boxes[1].Password=Environment.GetEnvironmentVariable("KEY_PASS")!;
                    Step("correct passphrase in second field");
                    await Task.Delay(440);
                }
                await Tap(done,"Done with incorrect passphrase");
                await Until(()=>!hostWrite,"declined");
                Step("after error focus="+AtFocus()+" editing="+editingHost);
                if(!editingHost)throw new Exception("left after error");
                if(JourneyCase=="multibad"){
                    await Until(()=>savedHosts?.Count(h=>h.KeyId!="")==2,"following key assigned");
                    Step("linked while first prompt remains=2");
                    boxes=boxes.Where(b=>b.Visibility==Visibility.Visible).ToArray();
                }
                await Task.Delay(650);
            }
            foreach(var field in boxes){
                Step("fill sample passphrase");
                field.Focus(FocusState.Keyboard);
                field.Password=Environment.GetEnvironmentVariable("KEY_PASS")!;
                await Task.Delay(430);
            }
            await Tap(done,"Done with filled passphrases");
            await Until(()=>!editingHost && !hostWrite,"unlock");
            await Until(()=>savedHosts!=null && savedHosts.Count(h=>h.KeyId!="")>=count,"keys linked");
            Step("linked "+count);
        }
        if(!editingHost){
            await Task.Delay(650);
            RecordCard("after import");
            await ShowLauncher();
        }
    }
}
