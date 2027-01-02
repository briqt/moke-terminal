// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;

namespace MokeTerminal;
public sealed partial class MainWindow
{
    private static void ChoosePath(string path) {
        Step("system picker "+Path.GetFileName(path));
        File.WriteAllText(OutPath("pick-next"),path);
        File.Move(OutPath("pick-next"),OutPath("pick"));
    }
    private async Task BackupJourney()
    {
        await PressKeys("Ctrl+,",17,188);
        await Until(()=>settings,"settings");
        await Tap(backupButton,"backup");
        Button? FindAction(string label)=>Contents<Button>(backupBody).FirstOrDefault(b=>AutomationProperties.GetName(b).StartsWith(label,StringComparison.Ordinal));
        async Task Choose(string label){
            await Until(()=>FindAction(label)?.IsEnabled==true && !backupBusy,label);
            await Tap(FindAction(label)!,label,true);
        }
        string sample=Path.Combine(Profile,"sample.mokesync");
        await Choose(Strings.BackupExport);
        await Until(()=>Contents<PasswordBox>(backupBody).Count()==2,"backup passphrase");
        foreach(var box in Contents<PasswordBox>(backupBody)){
            Step("fill sample backup passphrase");
            box.Focus(FocusState.Keyboard);box.Password="sample-backup";
            await Task.Delay(480);
        }
        ChoosePath(sample);
        await Choose(Strings.BackupEncrypt);
        await Until(()=>File.Exists(sample)&&!backupBusy,"backup saved",30000);
        await Task.Delay(680);
        ChoosePath(sample);
        await Choose(Strings.BackupImport);
        await Until(()=>Contents<PasswordBox>(backupBody).Any(),"password to unlock",23000);
        Contents<PasswordBox>(backupBody).First().Password="sample-backup";
        Step("enter sample passphrase");
        await Choose(Strings.BackupUnlock);
        await Until(()=>FindAction(Strings.BackupApply)!=null&&!backupBusy,"restore preview",22000);
        await Task.Delay(1000);
        var apply=FindAction(Strings.BackupApply)!;
        if(apply.IsEnabled){
            await Choose(Strings.BackupApply);
            await Until(()=>backupDialog!=null,"merge confirmation");
            await Task.Delay(640);
            if(backupDialog?.Title is not string text)throw new Exception("missing confirmation");
            Step("confirm merge in temporary profile "+text);
            await Tap(Contents<Button>(backupDialog).First(b=>b.Name=="PrimaryButton"),"confirm");
            await Until(()=>backupDialog==null&&!backupBusy,"applied",20000);
        } else Step("nothing selected for restore");
    }
    private async Task FileJourney()
    {
        await PressKeys("Ctrl+Shift+H",17,16,72);
        await Until(()=>browsing && configuration.Count>0,"configuration");
        await Tap(Card("Office"),"connect from hosts",true);
        await SignIn();
        await PressKeys("Ctrl+Shift+E",17,16,69);
        var files=inspector??throw new Exception("no file panel");
        await Until(()=>files.JourneyVisible,"file list");
        await files.RunTransferJourney(PressKeys,ChoosePath);
    }
}
public sealed partial class FileInspector
{
    internal bool JourneyVisible=>listing.Complete && listing.Location.Str("source")=="remote" && listing.Items.ContainsKey("readme.txt");
    internal async Task RunTransferJourney(Func<string,byte[],Task> key,Action<string> pick)
    {
        var source=Path.Combine(Environment.GetEnvironmentVariable("MOKE_TEST_HOME")!,"upload.txt");
        var saved=Path.Combine(Environment.GetEnvironmentVariable("MOKE_TEST_HOME")!,"returned.txt");
        var folder=Path.Combine(Environment.GetEnvironmentVariable("RUNNER_TEMP")!,"host-files");
        await File.WriteAllTextAsync(source,"Sample transfer");
        async Task Await(Func<bool> condition,string stage){
            for(int i=0;i<500;i++){
                if(condition())return;
                await Task.Delay(45);
            }
            throw new TimeoutException(stage);
        }
        Files.SelectedItem="readme.txt";FocusList();
        await Task.Delay(500);
        await key("Space to preview",[32]);
        await Await(()=>Previewing,"preview");
        await Task.Delay(780);
        await key("Escape",[27]);
        await Await(()=>!Previewing,"close preview");
        Files.SelectedItem="readme.txt";FocusList();
        await key("F2",[113]);
        await Await(()=>Editing,"rename");
        NameField.Text="project.txt";
        await Task.Delay(390);
        await key("Enter to rename",[13]);
        await Await(()=>File.Exists(Path.Combine(folder,"project.txt")),"renamed");
        pick(source);
        Command("import",new(){["folders"]=false});
        await Await(()=>File.Exists(Path.Combine(folder,"upload.txt")),"uploaded");
        await Task.Delay(550);
        if(!listing.Items.ContainsKey("upload.txt"))Command("refresh");
        await Await(()=>listing.Items.ContainsKey("upload.txt"),"uploaded entry");
        Files.SelectedItem="upload.txt";FocusList();
        await Task.Delay(450);
        pick(saved);
        Command("download",new(){["keys"]=Keys(["upload.txt"]),["choose"]=true});
        await Await(()=>transfers.Values.Any(line=>line.Path==saved),"published");
        if(await File.ReadAllTextAsync(saved)!="Sample transfer")throw new Exception("download mismatch");
    }
}
