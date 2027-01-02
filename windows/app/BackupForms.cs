// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using Microsoft.Windows.Storage.Pickers;
using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private static StackPanel BackupBlock(StackPanel parent, int gap = 10)
    {
        var fields = new StackPanel { Margin = new Thickness(0, 16, 0, 0), Spacing = gap };
        parent.Children.Add(fields);
        return fields;
    }

    private PasswordBox BackupSecret(StackPanel parent, string label, string hint = "")
    {
        var field = FormPassword(label);
        field.PasswordRevealMode = PasswordRevealMode.Peek;
        field.HorizontalAlignment = HorizontalAlignment.Stretch;
        AutomationProperties.SetHelpText(field, hint);
        backupSecrets.Add(field);
        AddBackupField(parent, field, hint);
        return field;
    }

    private static TextBox BackupField(StackPanel parent, string label, string value, string hint = "")
    {
        var field = new TextBox { Header = FormLabel(label), Text = value, IsSpellCheckEnabled = false,
            IsTextPredictionEnabled = false };
        AutomationProperties.SetName(field, label);
        AutomationProperties.SetHelpText(field, hint);
        AddBackupField(parent, field, hint);
        return field;
    }

    private static void BackupFocus(Control control)
    {
        control.Focus(FocusState.Programmatic);
        control.StartBringIntoView();
    }

    private static TextBlock BackupIssue(StackPanel parent)
    {
        var issue = BackupText("", "BackupError");
        issue.Visibility = Visibility.Collapsed;
        AutomationProperties.SetLiveSetting(issue, AutomationLiveSetting.Assertive);
        parent.Children.Add(issue);
        return issue;
    }

    private static void AddBackupField(StackPanel parent, Control field, string hint)
    {
        var entry = new StackPanel { Spacing = 4, Children = { field } };
        var error = BackupIssue(entry);
        if (hint.Length > 0) entry.Children.Add(BackupText(hint, "PreferenceNote"));
        void Reset()
        {
            error.Visibility = Visibility.Collapsed;
            AutomationProperties.SetHelpText(field, hint);
        }
        if (field is PasswordBox password) password.PasswordChanged += (_, _) => Reset();
        if (field is TextBox text) text.TextChanged += (_, _) => Reset();
        parent.Children.Add(entry);
    }

    private static bool BackupInvalid(Control field, string text)
    {
        if (field.Parent is StackPanel row && row.Children[1] is TextBlock error)
        {
            error.Text = text;
            error.Visibility = Visibility.Visible;
        }
        AutomationProperties.SetHelpText(field, text);
        BackupFocus(field);
        if (field is PasswordBox password) password.SelectAll();
        return false;
    }

    private bool CheckPassphrase(PasswordBox first, PasswordBox second)
    {
        if (!BackupCommand.LongEnough(first.Password))
            return BackupInvalid(first, Strings.BackupShort);
        return first.Password == second.Password || BackupInvalid(second, Strings.BackupMismatch);
    }

    private Task EditDav()
    {
        var state = backupState;
        bool editing = state.Flag("connected"), canReuse = state.Flag("hasPassphrase");
        BackupPage(editing ? "WebDAV" : Strings.BackupConnect);
        var fields = BackupBlock(backupBody, 14);
        var address = BackupField(fields, Strings.BackupAddress, state.Str("url"), Strings.BackupAddressHint);
        address.PlaceholderText = "https://";
        var username = BackupField(fields, BackupLabel("username", Strings.BackupUser), state.Str("username"));
        var password = BackupSecret(fields, Strings.Password, Strings.BackupServerHint);
        var folder = BackupField(fields, Strings.BackupFolder, state.Str("directory") is { Length: > 0 } directory
            ? directory : "/moke-terminal/", Strings.BackupFolderHint);
        var encryption = BackupText(Strings.BackupEncryption, "BodyStrongTextBlockStyle");
        encryption.Margin = new Thickness(0, 8, 0, 0);
        fields.Children.Add(encryption);
        var pass = BackupSecret(fields, Strings.BackupPassword, canReuse ? Strings.BackupKeep : "");
        var confirm = BackupSecret(fields, BackupLabel("confirmPassphrase", Strings.BackupConfirm),
            editing ? Strings.BackupEditingWarning : Strings.BackupWarning);
        foreach (var field in new[] { address, username, folder }) field.TextChanged += (_, _) => backupDirty = true;
        foreach (var field in backupSecrets) field.PasswordChanged += (_, _) => backupDirty = true;

        backupFormIssue = BackupIssue(fields);
        Button save = null!;
        save = BackupButton(editing ? Strings.Save : Strings.BackupConnectAction, () => BackupRun(SaveDav), "AccentButtonStyle");
        async Task SaveDav()
        {
            var url = address.Text.Trim();
            if (!Uri.TryCreate(url, UriKind.Absolute, out var server) || server.Scheme != Uri.UriSchemeHttps ||
                server.UserInfo.Length != 0 || server.Host.Length == 0)
            { BackupInvalid(address, Strings.BackupBadAddress); return; }
            if (string.IsNullOrWhiteSpace(username.Text)) { BackupInvalid(username, Strings.BackupRequired); return; }
            if (password.Password.Length == 0) { BackupInvalid(password, Strings.BackupRequired); return; }
            bool reuse = canReuse && pass.Password.Length == 0 && confirm.Password.Length == 0;
            if (!reuse && !CheckPassphrase(pass, confirm)) return;
            var request = BackupAsk("configure", new() {
                ["url"] = url, ["username"] = username.Text.Trim(),
                ["directory"] = folder.Text.Trim() is { Length: > 0 } path ? path : "/moke-terminal/"
            }, password.Password, reuse ? null : pass.Password);
            var label = editing ? Strings.Save : Strings.BackupConnectAction;
            void Saving(bool busy)
            {
                foreach (var control in new Control[] { address, username, password, folder, pass, confirm, save })
                    control.IsEnabled = !busy;
                string title = busy ? Strings.BackupProgress("configure") : label;
                save.Content = BackupText(title);
                AutomationProperties.SetName(save, title);
            }
            Saving(true);
            JsonElement result;
            try { result = await request; }
            finally { Saving(false); }
            if (result.ValueKind == JsonValueKind.Undefined) return;
            if (result.Str("error") is { Length: > 0 } code)
            {
                var field = code switch
                {
                    "AUTH" => (Control)password,
                    "CERTIFICATE" or "INVALID_URL" => address,
                    "FORBIDDEN" or "NOT_FOUND" => folder,
                    "SHORT" => pass,
                    _ => null
                };
                if (field != null) BackupInvalid(field, BackupError(result));
                else BackupMessage(BackupError(result));
                if (code is "UNCONFIRMED" or "UNKNOWN") backupState = await BackupAsk("status");
                return;
            }
            password.Password = pass.Password = confirm.Password = "";
            backupDirty = false;
            if (!BackupLeaving) await BackupHome();
        }
        async Task ClearDav()
        {
            if (!await BackupConfirm(Strings.BackupRemoveTitle, Strings.BackupRemoveHint, Strings.BackupRemove, true)) return;
            var result = await BackupAsk("clear", new() { ["confirmed"] = true });
            if (result.ValueKind == JsonValueKind.Undefined) return;
            if (result.Str("error") != "") { BackupMessage(BackupError(result)); return; }
            password.Password = pass.Password = confirm.Password = "";
            backupDirty = false;
            if (!BackupLeaving) await BackupHome();
        }
        var remove = editing || state.Flag("damaged") ? BackupButton(Strings.BackupRemove, () => BackupRun(ClearDav), "DestructiveButton") : null;
        fields.Children.Add(FormActions(remove, BackupButton(Strings.Cancel, () => BackToBackupList()), save));
        BackupFocus(address);
        return Task.CompletedTask;
    }

    private Task ExportPage()
    {
        BackupPage(Strings.BackupExport);
        var fields = BackupBlock(backupBody);
        bool canReuse = backupState.Flag("hasPassphrase");
        var useSaved = new CheckBox { Content = Strings.BackupReuse, IsChecked = canReuse };
        if (canReuse) fields.Children.Add(useSaved);
        var note = BackupText(Strings.BackupReuseHint, "PreferenceNote");
        fields.Children.Add(note);
        var fresh = new StackPanel { Spacing = 10 };
        fields.Children.Add(fresh);
        var pass = BackupSecret(fresh, Strings.BackupPassword);
        var confirm = BackupSecret(fresh, BackupLabel("confirmPassphrase", Strings.BackupConfirm), Strings.BackupWarning);
        backupFormIssue = BackupIssue(fields);
        void Toggle()
        {
            bool reuse = useSaved.IsChecked == true;
            note.Visibility = reuse ? Visibility.Visible : Visibility.Collapsed;
            fresh.Visibility = reuse ? Visibility.Collapsed : Visibility.Visible;
            if (reuse) pass.Password = confirm.Password = "";
        }
        Toggle();
        useSaved.Click += (_, _) => Toggle();
        async Task Export()
        {
            bool reuse = useSaved.IsChecked == true;
            if (!reuse && !CheckPassphrase(pass, confirm)) return;
            var pending = BackupAsk("export", passphrase: reuse ? null : pass.Password);
            pass.IsEnabled = confirm.IsEnabled = useSaved.IsEnabled = false;
            JsonElement result;
            try { result = await pending; }
            finally { pass.IsEnabled = confirm.IsEnabled = useSaved.IsEnabled = true; }
            if (BackupLeaving || result.ValueKind == JsonValueKind.Undefined) return;
            if (result.Str("error") != "" || backupToken == 0) { BackupMessage(BackupError(result)); return; }
            pass.Password = confirm.Password = "";
            await PickExport(result.Str("name"));
        }
        fields.Children.Add(FormActions(null, BackupButton(Strings.Cancel, () => BackToBackupList()),
            BackupButton(Strings.BackupEncrypt, () => BackupRun(Export), "AccentButtonStyle")));
        BackupFocus(canReuse ? useSaved : pass);
        return Task.CompletedTask;
    }

    private async Task PickExport(string name)
    {
        try
        {
            var picker = new FileSavePicker(AppWindow.Id)
            {
                DefaultFileExtension = ".mokesync", SuggestedFileName = System.IO.Path.GetFileNameWithoutExtension(name),
                ShowOverwritePrompt = false
            };
            picker.FileTypeChoices.Add(Strings.BackupFiles, new List<string> { ".mokesync" });
            var file = await AwaitFilePicker(picker.PickSaveFileAsync().AsTask());
            if (file == null || BackupLeaving) { await ReleaseBackup(); return; }
            // The picker returns only a path. Existence after it closes cannot
            // prove the user approved replacing a file that may just have arrived.
            var path = file.Path;
            bool replace = await Task.Run(() => File.Exists(path));
            if (BackupLeaving) return;
            if (replace && !await BackupConfirm(Strings.BackupOverwrite, path, Strings.BackupReplace, true))
            {
                await ReleaseBackup();
                return;
            }
            var result = await BackupAsk("save", new() { ["path"] = Native.FileKey(path), ["token"] = backupToken, ["replace"] = replace });
            if (BackupLeaving) return;
            if (result.ValueKind != JsonValueKind.Undefined && result.Str("error") == "")
            {
                await BackupHome(Strings.BackupSaved);
                return;
            }
            SaveFailed(BackupError(result));
        }
        catch (Exception) when (!host.Closing) { SaveFailed(Strings.BackupPickerError); }
        void SaveFailed(string message)
        {
            BackupPage(Strings.BackupExport);
            var fields = BackupBlock(backupBody);
            fields.Children.Add(BackupText(message, "BackupError"));
            fields.Children.Add(BackupButton(Strings.Retry, () => BackupRun(() => PickExport(name)), "AccentButtonStyle"));
            fields.Children.Add(BackupButton(Strings.Cancel, () => BackToBackupList()));
        }
    }

    private async Task ImportBackup()
    {
        try
        {
            var picker = new FileOpenPicker(AppWindow.Id);
            picker.FileTypeFilter.Add(".mokesync");
            picker.FileTypeFilter.Add("*");
            var file = await AwaitFilePicker(picker.PickSingleFileAsync().AsTask());
            if (file == null || BackupLeaving) return;
            var opened = await BackupAsk("open", new() { ["path"] = Native.FileKey(file.Path) });
            if (!BackupLeaving) await BackupDetail(opened);
        }
        catch (Exception) { if (!BackupLeaving) BackupMessage(Strings.BackupPickerError); }
    }
}
