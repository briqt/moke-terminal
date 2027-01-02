// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later
using System.Text.Json;
using static MokeTerminal.MainWindow;
using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Windows.Graphics;

namespace MokeTerminal;
public sealed partial class MainWindow
{
    private void RecordCard(string stage)
    {
        var focus=FocusManager.GetFocusedElement(Root.XamlRoot);
        var card=hostCards.Find(c=>c.Open==focus);
        var target=savedHosts?.Find(h=>h.Id==card?.Id);
        Step($"{stage}: focused={AtFocus()} name={target?.Name} offset={HostList.VerticalOffset} search={HostSearch.Text}");
        if(card==null)throw new Exception("no focused host");
        var at=card.Open.TransformToVisual(HostList).TransformPoint(default);
        Step($"top={at.Y} bottom={at.Y+card.Open.ActualHeight} viewport={HostList.ActualHeight}");
        if(at.Y< -1 || at.Y+card.Open.ActualHeight>HostList.ActualHeight+1)throw new Exception("card outside viewport");
    }
    private async Task NewAndSave()
    {
        await PressKeys("Ctrl+Shift+H",17,16,72);
        await Until(()=>browsing,"hosts");
        await SetInput(HostSearch,"Lab");
        await Tap(AddHost,"add");
        await Until(()=>editingHost&&!hostWrite,"draft");
        var page=editPage!;
        var sizes=JourneyCase=="short"?new[]{480,440,424}:new[]{760,984};
        foreach(int width in sizes){
            AppWindow.ResizeClient(new SizeInt32(width,JourneyCase=="short"?352:550));
            await Task.Delay(680);
            foreach(var label in new[]{Strings.SaveConnect,Strings.Save,Strings.Cancel}){
                var button=Labeled(HostEditor,label);
                var pt=button.TransformToVisual(Root).TransformPoint(default);
                Step($"{label} {Root.ActualWidth}x{Root.ActualHeight} {pt.X},{pt.Y},{button.ActualWidth},{button.ActualHeight}");
                if(pt.X<0||pt.Y<0||pt.X+button.ActualWidth>Root.ActualWidth||pt.Y+button.ActualHeight>Root.ActualHeight)throw new Exception("actions clipped");
            }
        }
        var scroll=Contents<ScrollViewer>(HostEditor).First(s=>s!=HostEditor && s.Content is Grid);
        Step("scroll down before checking the error");
        scroll.ChangeView(null,scroll.ScrollableHeight,null,true);
        await Task.Delay(580);
        await Tap(Labeled(HostEditor,Strings.Save),"empty save");
        await Task.Delay(800);
        Step("empty save returned focus "+AtFocus()+" offset="+scroll.VerticalOffset);
        await Task.Delay(480);
        await SetInput(Named<TextBox>(page,Strings.HostName),"New destination");
        await SetInput(Named<TextBox>(page,Strings.UserName),"demo");
        await SetInput(Named<TextBox>(page,Strings.Address),"127.0.0.1");
        await SetInput(Named<TextBox>(page,Strings.Port),TestPort);
        await Tap(Labeled(HostEditor,Strings.Save),"save only");
        await Until(()=>!editingHost&&!hostWrite,"saved");
        await Task.Delay(660);
        RecordCard("after new host");
        var id=savedHosts!.First(h=>h.Name=="New destination").Id;
        if(HostSearch.Text!=""||!hostCards.Any(c=>c.Id==id&&c.Open.FocusState!=FocusState.Unfocused))throw new Exception("new host not focused");
    }
    private async Task FixPort()
    {
        await NewRemote("offline");
        var origin=current!;
        var login=origin.Remote!;
        int count=sessions.Count;
        Step("first attempt "+login.Attempt+" phase="+origin.State.Str("phase")+" reason="+origin.State.Str("reason")+" controls="+string.Join(",",Contents<Button>(view.Strip).Select(b=>b.Tag as string)));
        if(JourneyCase=="narrow"){
            AppWindow.ResizeClient(new SizeInt32(448,398));
            await Task.Delay(800);
            foreach(var b in Contents<Button>(view.Strip).Where(b=>b.Tag is string)){
                var pt=b.TransformToVisual(Root).TransformPoint(default);
                Step($"strip {b.Tag} rect={pt.X},{pt.Y} {b.ActualWidth}x{b.ActualHeight}");
            }
            await Tap(Labeled(Root,Strings.Details),"expand details");
            await Task.Delay(640);
            await Tap(Labeled(Root,Strings.HideDetails),"hide details");
        }
        async Task Edit(){
            await Until(()=>Contents<Button>(Root).Any(b=>b.Content as string==Strings.EditHost && b.IsLoaded),"edit available");
            await Tap(Labeled(Root,Strings.EditHost),"edit disconnected host");
            await Until(()=>editingHost&&!hostWrite&&editPage!=null,"edit form");
            await Task.Delay(560);
        }
        await Edit();
        await Tap(Labeled(HostEditor,Strings.Cancel),"cancel edit");
        await Until(()=>!browsing && current==origin,"back after cancel");
        Step("back after cancel "+current!.Id);
        await Edit();
        var page=editPage!;
        await SetInput(Named<TextBox>(page,Strings.Port),TestPort);
        await Tap(Labeled(HostEditor,Strings.Save),"save");
        await Until(()=>!browsing && current==origin && login.EditedHost!=null,"back after save");
        await Task.Delay(760);
        Step("back after save "+current!.Id+" "+login.EditedHost!.Port+" "+login.Attempt);
        Step("visible caption "+origin.JourneyLabel);
        if(origin.JourneyLabel.Contains("127.0.0.1:1"))throw new Exception("old port in the session label");
        if(JourneyCase=="stale"){
            var next=login.EditedHost;
            var args=next.Reference();
            args["port"]=1;args["user"]=next.User;args["name"]="Changed";args["address"]=next.Address;
            args["group"]="";args["auth"]=next.Auth;args["tmux"]=false;
            var done=new TaskCompletionSource<JsonElement>();
            if(!host.Send("saveHost",args:args,complete:r=>done.TrySetResult(r.Clone())))throw new Exception("not dispatched");
            if(!(await done.Task.WaitAsync(TimeSpan.FromSeconds(9))).Ok())throw new Exception("out of band edit");
            await Task.Delay(520);
        }
        Step("return controls="+string.Join(",",Contents<Button>(view.Strip).Select(b=>b.Tag as string)));
        await Tap(Labeled(Root,Strings.Reconnect),"reconnect");
        if(JourneyCase=="stale"){
            await Until(()=>login.Command==0 && login.Error=="conflict","outdated revision");
            Step("revision rejected "+login.Error);return;
        }
        await SignIn();
        if(origin!=current || sessions.Count!=count || login.Target.Port!=int.Parse(TestPort))throw new Exception("wrong session");
        Step($"reconnected pane={origin.Id} port={login.Target.Port} attempt={login.Attempt}");
    }
    private async Task LocalClient()
    {
        await ShowLauncher();
        if(JourneyCase=="no-client"){
            await PressKeys("Escape",27);
            await AliasJourney("local");
            return;
        }
        await Tap(choices.Children.OfType<Button>().First(b=>AutomationProperties.GetName(b)=="Office"),"Office via system client");
        await Until(()=>current?.Remote?.Stage=="ready","system client");
        var row=current!;
        Step("system client active "+row.State.Flag("localSsh")+" "+row.GroupId);
        if(!row.State.Flag("localSsh")||row.Remote?.Target.Mode!="local")throw new Exception("not local ssh");
        await PressKeys("Ctrl+Shift+E",17,16,69);
        await Until(()=>inspector?.LocalClientStatus==true,"client file notice");
        await Task.Delay(750);
        await PressKeys("Ctrl+Shift+E",17,16,69);
        await PressKeys("Ctrl+Shift+E",17,16,69);
        await Task.Delay(450);
        host.Text(row.Id,"exit");await Task.Delay(220);await PressKeys("exit",13);
        await Until(()=>row.Remote!.Stage=="disconnected","client exit");
        await Tap(Labeled(Root,Strings.Reconnect),"reconnect client");
        await Until(()=>row.Remote!.Stage=="ready","client again");
        RequestClose(row);
        await Until(()=>closeDialog!=null,"remote close");
        await Task.Delay(680);
        await PressKeys("cancel remote close",13);
        Step("local client restored");
    }
}
public sealed partial class FileInspector
{
    internal bool LocalClientStatus=>listing.Location.Str("source")=="localSsh" && listing.Status.Str("code")=="files.localSsh" && listing.Rows.Count==0;
}

public sealed partial class SessionRow
{
    internal string JourneyLabel=>Label.Text;
}
