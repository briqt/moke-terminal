// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later
using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Windows.ApplicationModel.DataTransfer;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private static string Profile=>Environment.GetEnvironmentVariable("MOKE_TEST_HOME")!;
    private static string TempRoot=>Environment.GetEnvironmentVariable("RUNNER_TEMP")!;
    private static string TestPort=>Environment.GetEnvironmentVariable("PROBE_PORT")!;
    private static T Named<T>(DependencyObject parent,string name) where T:FrameworkElement =>
        Contents<T>(parent).First(b=>AutomationProperties.GetName(b)==name);
    private static Button Labeled(DependencyObject parent,string name)=>
        Contents<Button>(parent).First(b=>b.IsLoaded && b.Content as string==name && b.Visibility==Visibility.Visible);
    private async Task SetInput(TextBox field,string value)
    {
        Step("field "+AutomationProperties.GetName(field));
        field.StartBringIntoView();
        field.Focus(FocusState.Keyboard);
        field.Text=value;
        field.Select(value.Length,0);
        await Task.Delay(270);
    }
    private async Task Seed()
    {
        async Task<JsonElement> SendOne(Func<Action<JsonElement>,bool> send){
            var reply=new TaskCompletionSource<JsonElement>(TaskCreationOptions.RunContinuationsAsynchronously);
            if(!send(v=>reply.TrySetResult(v.Clone())))throw new Exception("setup rejected");
            var result=await reply.Task.WaitAsync(TimeSpan.FromSeconds(14));
            if(!result.Ok())throw new Exception("setup "+result.Str("code"));
            return result.Field("data");
        }
        foreach(var name in new[]{"first","second","third"}){
            var file=Path.Combine(Profile,".ssh",name);
            await SendOne(done=>host.SaveKey("file",name,file,"",false,done));
        }
        for(int i=1;i<=21;i++){
            var fields=new JsonObject{["name"]=$"Lab {i:00}",["address"]="127.0.0.1",["user"]="sample"+i,
                ["port"]=int.Parse(TestPort),["tmux"]=false,["group"]=i<10?"Studio":i<19?"Build":"",["auth"]="password"};
            await SendOne(done=>host.Send("saveHost",args:fields,complete:done));
        }
        var start=current;
        Open("cmd");
        await Until(()=>current!=start && current?.State.Str("phase")=="ready","second shell");
        host.Send("rename",current!.Id,new(){["title"]="Studio"});
        await Task.Delay(750);
        Step("prepared sample profile");
    }
    private async Task NewRemote(string mode)
    {
        await PressKeys("Ctrl+Shift+H",17,16,72);
        await Until(()=>browsing,"hosts");
        if(mode=="address"){
            await SetInput(HostSearch,"dev@127.0.0.1:"+TestPort);
            await PressKeys("Enter from the host search field",13);
            Step("current screen hosts="+browsing+" search="+HostSearch.Text);
            return;
        }
        AddHost.StartBringIntoView();
        await Task.Delay(450);
        await Tap(AddHost,"add host");
        await Until(()=>editingHost && editPage!=null,"add form");
        var form=editPage!;
        await SetInput(Named<TextBox>(form,Strings.HostName),"Studio");
        await SetInput(Named<TextBox>(form,Strings.UserName),"demo");
        await SetInput(Named<TextBox>(form,Strings.Address),"127.0.0.1");
        await SetInput(Named<TextBox>(form,Strings.Port),mode=="offline"?"1":TestPort);
        if(mode=="keyfile"){
            var auth=Named<ComboBox>(form,Strings.Authentication);
            auth.StartBringIntoView();await Task.Delay(260);
            auth.SelectedIndex=1;Step("select key authentication");
            await Task.Delay(460);
            await Tap(Labeled(form,Strings.AddKey),"add key",true);
            await Until(()=>cancelKey!=null,"key form");
            var picker=Labeled(HostEditor,Strings.ChooseKey);
            ChoosePath(Path.Combine(Profile,".ssh","office"));
            await Tap(picker,"choose local private key file",true);
            await Until(()=>picker.Content as string=="office","picker",24000);
            var save=Labeled(HostEditor,Strings.Save);
            save.StartBringIntoView();
            await Task.Delay(620);
            if(!save.Focus(FocusState.Keyboard))throw new Exception("save focus");
            await PressKeys("keyboard save key",13);
            await Until(()=>cancelKey==null&&!hostWrite,"key saved");
        }
        if(mode=="tmux"){
            var selection=Named<ComboBox>(form,Strings.Multiplexer);
            selection.StartBringIntoView();selection.SelectedIndex=1;
            Step("select tmux");await Task.Delay(480);
        }
        if(mode=="password"){
            Step("fill disposable password");
            hostPassword!.StartBringIntoView();
            hostPassword.Password=Environment.GetEnvironmentVariable("PROBE_PASSWORD")!;
            await Task.Delay(400);
        }
        var initial=current;
        await Tap(Labeled(HostEditor,Strings.SaveConnect),"save and connect");
        await Until(()=>current!=initial && current?.Remote!=null,"launch");
        if(mode=="wrongform")await WrongOnce();
        else if(mode=="slowconnect"){
            await Task.Delay(580);
            var button=Contents<Button>(Root).FirstOrDefault(b=>b.Tag as string==Strings.Cancel && b.IsLoaded);
            if(button!=null)await Tap(button,"cancel while connecting");
            Step("cancel button="+(button!=null)+" stage="+current?.Remote?.Stage);
            await Task.Delay(700);
        }
        else if(mode is "offline" or "tmux")await ObserveError(mode);
        else await SignIn();
    }
    private async Task WrongOnce()
    {
        var connection=current!.Remote!;
        bool incorrect=false;
        for(int i=0;i<5;i++){
            await Until(()=>connection.ActiveQuestion!=null||connection.ServerQuestion!=0||connection.Stage is "ready" or "disconnected","login event",18000);
            var q=connection.ActiveQuestion;
            Step($"attempt={connection.Attempt} stage={connection.Stage} serverQuestion={connection.ServerQuestion} again={q?.Again} code={connection.Error}");
            if(connection.Stage is "ready" or "disconnected")break;
            await Task.Delay(950);
            if(q?.Trust==true){Step("accept host key");view.JourneyAnswer(q);}
            else {
                Step(incorrect?"submit correct credential on same session":"submit one wrong credential");
                if(connection.ServerQuestion!=0){
                    await PromptThroughTerminal(connection,incorrect?Environment.GetEnvironmentVariable("PROBE_PASSWORD")!:"mistyped-example");
                }else if(q!=null){
                    if(incorrect)view.JourneyAnswer(q);
                    else view.WrongExample(q);
                }
                incorrect=true;
            }
            await Task.Delay(650);
        }
        await Task.Delay(1500);
    }
    private async Task ObserveError(string mode)
    {
        var connection=current!.Remote!;
        for(int i=0;i<5;i++){
            await Until(()=>connection.ActiveQuestion!=null||connection.ServerQuestion!=0||connection.Command==0||connection.Stage=="ready","connection result",24000);
            if(connection.ServerQuestion!=0){
                if(mode=="nokey"){ Step("terminal question remains");return; }
                await PromptThroughTerminal(connection,Environment.GetEnvironmentVariable("PROBE_PASSWORD")!);
                continue;
            }
            if(connection.ActiveQuestion is not {} q)break;
            await Task.Delay(550);
            Step(q.Trust?"accept initial fingerprint":"submit sample password");
            view.JourneyAnswer(q);
            await Task.Delay(650);
        }
        Step("status "+connection.Stage+" code="+connection.Error);
        await Task.Delay(1000);
    }
    private async Task AliasJourney(string mode)
    {
        await PressKeys("Ctrl+Shift+H",17,16,72);
        await Until(()=>browsing && configuration.Count!=0,"host list");
        await Tap(Card("Office"),"configuration card",true);
        if(mode=="local"){
            Step("native SSH required, host page="+browsing);
            return;
        }
        await Until(()=>current?.Remote!=null,"connection opens");
        if(mode=="wrong"){await WrongOnce();return;}
        if(mode=="nokey"){await ObserveError(mode);return;}
        await SignIn();
        var first=current!;
        if(mode=="changed"){
            await File.WriteAllTextAsync(Path.Combine(TempRoot,"rotate-key"),"changed");
        }
        if(mode=="lost"){
            Step("loopback connection interrupted");
            host.Text(first.Id,"close");
            await Until(()=>first.Remote!.Stage=="disconnected","disconnection",16000);
            await Task.Delay(800);
            await Tap(Labeled(Root,Strings.Reconnect),"reconnect");
            await SignIn();
            return;
        }
        await PressKeys("Ctrl+Shift+H",17,16,72);
        await Until(()=>browsing,"reopen list");
        await Tap(Card("Office"),"open same alias again",true);
        await Until(()=>current!=first && current?.Remote!=null,"second login");
        if(mode=="changed")await ObserveError(mode);
        else await SignIn();
    }
    private async Task TabsJourney()
    {
        int initial=sessions.Count;
        for(int i=initial;i<5;i++){
            await PressKeys("Ctrl+Shift+T",17,16,84);
            await Until(()=>sessions.Count>i && current?.State.Str("phase")=="ready","new session");
        }
        for(byte i=1;i<=5;i++)await PressKeys("Ctrl+Alt+"+i,17,18,(byte)(48+i));
        var last=current!;
        Step("edit session title");
        EditSessionTitle(last);
        await Until(()=>last.Editing||titleDialog!=null,"edit title");
        var input=titleDialog?.Content as TextBox??Contents<TextBox>(last).First(x=>x.Name=="Editor");
        await SetInput(input,"Daily");
        await PressKeys("Enter",13);
        await Task.Delay(350);
        await PressKeys("Ctrl+Shift+W",17,16,87);
        await Until(()=>undo.Count>0||closeDialog!=null,"closed session");
        if(closeDialog!=null){Step("close asks for confirmation");return;}
        var restore=Contents<Button>(Root).FirstOrDefault(b=>b.Content as string==Strings.Undo && b.IsLoaded);
        if(restore!=null)await Tap(restore,"undo close");
        else {Step("invoke undo command");Undo(last);}
        await Until(()=>!last.Hidden,"restored session");
    }
    private async Task TextJourney()
    {
        host.Text(current!.Id,"for /l %i in (1,1,120) do @echo Project %i");
        await Task.Delay(400);await PressKeys("Enter",13);
        await Task.Delay(900);
        await PressKeys("Ctrl+Shift+F",17,16,70);
        await Until(()=>view.Finding,"find field");
        await SetInput(Contents<TextBox>(view).Single(x=>x.Name=="FindBox"),"Project");
        await PressKeys("next match",13);
        await PressKeys("Escape",27);
        await PressKeys("Ctrl++",17,187);
        await PressKeys("Ctrl+-",17,189);
        await PressKeys("Ctrl+0",17,48);
        int x=(int)Root.ActualWidth*2/3,y=(int)Root.ActualHeight/2;
        var pt=new XY{X=x,Y=y};ClientToScreen(hwnd,ref pt);
        SetCursorPos(pt.X,pt.Y);
        Step("wheel up");
        for(int i=0;i<9;i++){mouse_event(0x0800,0,0,120,0);await Task.Delay(80);}
        await Task.Delay(520);
        Step("select lines");
        SetCursorPos(pt.X-190,pt.Y);
        mouse_event(2,0,0,0,0);
        try{for(int i=0;i<=20;i++){SetCursorPos(pt.X-190+i*10,pt.Y+i*2);await Task.Delay(30);}}
        finally{mouse_event(4,0,0,0,0);}
        await PressKeys("Ctrl+Shift+C",17,16,67);
        var data=new DataPackage();
        data.SetText("echo Alpha\r\necho Bravo");
        Clipboard.SetContent(data);
        await PressKeys("Ctrl+Shift+V",17,16,86);
        await Task.Delay(700);
        await PressKeys("Escape",27);
    }
    private async Task PreferencesJourney()
    {
        await PressKeys("Ctrl+,",17,188);
        await Until(()=>settings,"settings");
        Step("switch theme");themes.SelectedIndex=2;
        await Task.Delay(800);themes.SelectedIndex=1;
        Step("change font size");size.Value=13;
        await Task.Delay(550);size.Value=10.5;
        await Tap(inputButton,"input");
        await Tap(shellChoice,"default opening",true);
        await PressKeys("Escape",27);
        await Tap(backupButton,"backup");
        await Task.Delay(1100);
        await Tap(aboutButton,"about");
        await Tap(updateButton,"check updates",true);
        await Task.Delay(3600);
    }
}
public sealed partial class PaneView
{
    internal void WrongExample(LoginQuestion prompt)
    {
        password!.Password="incorrect-example";
        Answer(current!,prompt,true);
    }
}
