// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later
using System.Diagnostics;
using System.Runtime.InteropServices;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Windows.Graphics;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private static readonly string JourneyCase=Environment.GetEnvironmentVariable("PROBE_CASE")!;
    private static readonly string journeyFolder=Environment.GetEnvironmentVariable("MEASURE")!;
    private static string OutPath(string name)=>Path.Combine(journeyFolder,name);
    private static void Step(string text)=>File.AppendAllText(OutPath("steps.txt"),$"{DateTime.UtcNow.Ticks} {text}\n");
    [DllImport("user32.dll")] private static extern nint GetForegroundWindow();
    [DllImport("user32.dll")] private static extern int ClientToScreen(nint window,ref XY point);
    [DllImport("user32.dll")] private static extern int GetSystemMetrics(int type);
    [DllImport("user32.dll")] private static extern int SetCursorPos(int x,int y);
    [DllImport("user32.dll")] private static extern void mouse_event(uint flags,int x,int y,int data,nuint extra);
    [DllImport("user32.dll")] private static extern void keybd_event(byte key,byte scan,uint flags,nuint extra);
    [StructLayout(LayoutKind.Sequential)] private struct XY { internal int X,Y; }
    private static IEnumerable<T> Contents<T>(DependencyObject node) where T:DependencyObject {
        if(node is T value)yield return value;
        for(int i=0;i<VisualTreeHelper.GetChildrenCount(node);i++)
            foreach(var child in Contents<T>(VisualTreeHelper.GetChild(node,i)))yield return child;
    }
    private static async Task Until(Func<bool> ready,string name,int limit=12000) {
        var timer=Stopwatch.StartNew();
        while(!ready()) {
            if(timer.ElapsedMilliseconds>limit)throw new TimeoutException(name);
            await Task.Delay(25);
        }
    }
    private string AtFocus(){
        var element=FocusManager.GetFocusedElement(Root.XamlRoot) as FrameworkElement;
        return $"{element?.Name}/{element?.GetType().Name} tag={element?.Tag as string}";
    }
    private async Task PressKeys(string description,params byte[] keys){
        if(GetForegroundWindow()!=hwnd)throw new Exception("keyboard inactive");
        Step(description);
        foreach(var key in keys)keybd_event(key,0,0,0);
        foreach(var key in keys.Reverse())keybd_event(key,0,2,0);
        await Task.Delay(420);
    }
    private async Task Tap(FrameworkElement element,string description,bool bring=false){
        if(bring){element.StartBringIntoView();await Task.Delay(450);}
        await Until(()=>element.IsLoaded && element.ActualWidth>0,"layout "+description);
        Root.UpdateLayout();
        await Task.Delay(160);
        var at=element.TransformToVisual(Root).TransformPoint(new Windows.Foundation.Point(element.ActualWidth/2,element.ActualHeight/2));
        var point=new XY{X=(int)Math.Round(at.X),Y=(int)Math.Round(at.Y)};
        if(ClientToScreen(hwnd,ref point)==0||point.X<0||point.Y<0||point.X>=GetSystemMetrics(0)||point.Y>=GetSystemMetrics(1))throw new Exception("outside "+description);
        Step($"click {description} {point.X},{point.Y}");
        SetCursorPos(point.X-2,point.Y);
        await Task.Delay(110);
        SetCursorPos(point.X,point.Y);
        await Task.Delay(170);
        mouse_event(2,0,0,0,0);
        await Task.Delay(54);
        mouse_event(4,0,0,0,0);
        await Task.Delay(460);
    }
    private async void Journey()
    {
        try {
            Step("started "+JourneyCase);
            Root.SizeChanged+=(_,_)=>{
                var pos=new XY();
                ClientToScreen(hwnd,ref pos);
                File.AppendAllText(OutPath("bounds.txt"),$"{DateTime.UtcNow.Ticks} {pos.X} {pos.Y} {(int)Root.ActualWidth} {(int)Root.ActualHeight}\n");
            };
            await Until(()=>active && view.HasFocus && current?.State.Str("phase")=="ready" && remoteEnabled && savedHosts!=null,"shell");
            AppWindow.MoveAndResize(new RectInt32(8,8,Math.Min(1000,GetSystemMetrics(0)-20),Math.Min(697,GetSystemMetrics(1)-70)));
            SetCursorPos(2,2);
            await Task.Delay(780);
            Step($"ready config={configuration.Count} saved={savedHosts!.Count} error={configError} listError={listError}");
            switch(JourneyCase){
                case "correct" or "stale" or "narrow":await FixPort();break;
                case "new" or "short":await NewAndSave();break;
                case "client" or "no-client":await LocalClient();break;
                case "seed":await Seed();break;
                case "wrongform" or "slowconnect" or "address" or "password" or "keyfile" or "offline" or "tmux":await NewRemote(JourneyCase);break;
                case "local" or "wrong" or "nokey" or "changed" or "lost" or "again":await AliasJourney(JourneyCase);break;
                case "daily":await TabsJourney();break;
                case "terminal":await TextJourney();break;
                case "backup":await BackupJourney();break;
                case "files":await FileJourney();break;
                case "settings":await PreferencesJourney();break;
                default:await HostJourney();break;
            }
            Step("end "+AtFocus());
            await Task.Delay(1000);
            File.WriteAllText(OutPath("done"),"ok");
        }catch(Exception ex){
            Step(ex.ToString());
            await Task.Delay(1300);
        }finally{host.Shutdown(JourneyCase=="seed");}
    }
}
public sealed partial class PaneView
{
    internal void JourneyAnswer(LoginQuestion prompt)
    {
        if(!prompt.Trust)password!.Password=Environment.GetEnvironmentVariable("PROBE_PASSWORD")!;
        Answer(current!,prompt,true);
    }
}
