// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private Button? backupUpload, backupOpenFile;
    private readonly Button backupButton = new();
    private readonly Border backupHighlight = new();
    private readonly StackPanel backups = new(), backupBody = new();
    private readonly TextBlock backupTitle = new() { TextWrapping = TextWrapping.Wrap };
    private TextBlock? backupFormIssue;
    private readonly TextBlock backupIssue = new() { TextWrapping = TextWrapping.Wrap };
    private readonly StackPanel backupProgress = new() { Orientation = Orientation.Horizontal, Spacing = 10 };
    private ContentDialog? backupDialog;
    private JsonElement backupState;
    private ulong backupToken, backupCommand;
    private bool backupBusy, backupList, backupDirty;
    private Action? afterBackup;
    private string backupAction = "";
    private readonly List<PasswordBox> backupSecrets = [];
    private string BackupLabel(string name, string fallback) =>
        backupState.Field("labels").Str(name) is { Length: > 0 } label ? label : fallback;
    private bool ShowsBackups => settings && ReferenceEquals(options.Content, backups);
    private bool BackupLeaving => afterBackup != null || !ShowsBackups || host.Closing;
    private bool CancellableBackup => backupAction is "status" or "list" or "configure" or "upload"
        or "download" or "open" or "export" or "unlock" or "preview";

    private ulong backupRefreshCommand;
    private bool backupRefreshFinished;

    // Both phases invalidate pending lists. Never rebuild the open editor,
    // write back its draft or move the window while reflecting a restore.
    private void RefreshBackupData(JsonElement value)
    {
        ulong command = value.Number("command");
        string phase = value.Str("phase");
        if (command == 0 || phase is not ("before" or "after") ||
            command < backupRefreshCommand || (command == backupRefreshCommand &&
            (backupRefreshFinished || phase == "before"))) return;
        bool finished = phase == "after";
        (backupRefreshCommand, backupRefreshFinished) = (command, finished);
        ReadHosts();
        reloadHostKeys?.Invoke();
        networkListRead = false;
        networkLive.Clear();
        ++networkRead;
        if (networkReady)
            ReadNetworks(ok => { if (ok && networksVisible) networkUpdate?.Invoke(); });
        if (networkWatching) WatchNetworks(restart: true);
        host.Send("settings", args: new() { ["language"] = Strings.Language }, complete: reply =>
        {
            if (command != backupRefreshCommand || finished != backupRefreshFinished ||
                !reply.Ok() || reply.Field("data") is not { ValueKind: JsonValueKind.Object } data) return;
            loading = true;
            try
            {
                RestoreTheme(data);
                if (materialAvailable)
                {
                    terminalTransparent.IsOn = data.Flag("terminalTransparent");
                    terminalOpacity.Value = data.Int("terminalOpacity", 30);
                    UpdateMaterialControls();
                    RetryMaterial();
                }
                RestoreInput(data);
                RestoreColors(data);
                RestoreUpdates(data);
                ApplyTheme();
                Resize(true);
            }
            finally { loading = false; }
        });
    }

    private void StartBackupPage()
    {
        backups.Children.Clear();
        backupTitle.Style = StyleFor("TitleTextBlockStyle");
        backups.Children.Add(backupTitle);
        backups.Children.Add(backupBody);
        backupProgress.Visibility = Visibility.Collapsed;
        backupProgress.Margin = new Thickness(0, 12, 0, 0);
        backups.Children.Add(backupProgress);
        AutomationProperties.SetLiveSetting(backupIssue, AutomationLiveSetting.Assertive);
        backups.Children.Add(backupIssue);
        BackupRun(() => BackupHome());
    }

    private void ClearBackupPage()
    {
        foreach (var secret in backupSecrets) secret.Password = "";
        backupSecrets.Clear();
        backupBody.Children.Clear();
        backupUpload = backupOpenFile = null;
        backupDirty = false;
        backupFormIssue = null;
        backupIssue.Visibility = Visibility.Collapsed;
    }

    private void BackupPage(string title, bool home = false)
    {
        ClearBackupPage();
        backupList = home;
        backupTitle.Text = title;
        options.ChangeView(null, 0, null, true);
    }

    private static TextBlock BackupText(string value, string style = "BodyTextBlockStyle") =>
        new() { Text = value, Style = StyleFor(style), TextWrapping = TextWrapping.Wrap };

    private static Button BackupButton(string label, Action run, string? style = null)
    {
        var text = BackupText(label);
        var b = new Button { Content = text, HorizontalAlignment = HorizontalAlignment.Left };
        if (style != null) b.Style = StyleFor(style);
        AutomationProperties.SetName(b, label);
        b.Click += (_, _) => run();
        return b;
    }

    private static Button BackupRow(StackPanel parent, string title, string hint, string glyph, Action run, bool enter = true)
    {
        var card = new Grid { Style = StyleFor("PreferenceRowStyle"), ColumnSpacing = 14 };
        card.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        card.ColumnDefinitions.Add(new ColumnDefinition());
        card.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        card.Children.Add(new FontIcon { Glyph = glyph, FontSize = 17 });
        var words = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Spacing = 2 };
        words.Children.Add(BackupText(title));
        if (hint.Length != 0) words.Children.Add(BackupText(hint, "PreferenceNote"));
        Grid.SetColumn(words, 1);
        card.Children.Add(words);
        if (enter)
        {
            var next = new FontIcon { Glyph = "\uE76C", FontSize = 12 };
            Grid.SetColumn(next, 2);
            card.Children.Add(next);
        }
        var button = new Button { Style = StyleFor("Quiet"), Content = card };
        AutomationProperties.SetName(button, hint.Length == 0 ? title : $"{title}, {hint}");
        button.Click += (_, _) => run();
        parent.Children.Add(button);
        return button;
    }

    private void BackupMessage(string text, bool failure = true)
    {
        var issue = backupFormIssue ?? backupIssue;
        issue.Text = text;
        if (issue == backupIssue) issue.Margin = new Thickness(0, 12, 0, 0);
        issue.Style = StyleFor(failure ? "BackupError" : "BodyTextBlockStyle");
        issue.Visibility = text.Length == 0 ? Visibility.Collapsed : Visibility.Visible;
        if (text.Length != 0) issue.StartBringIntoView();
    }

    // One command owns the shared backup session until its terminal reply.
    // Leaving a page may stop a read, but cannot undo a committed write.
    private async void BackupRun(Func<Task> step, bool interruptList = false)
    {
        if (BackupLeaving || backupDialog != null) return;
        if (backupBusy)
        {
            if (interruptList && backupAction == "list")
            {
                afterBackup = () => BackupRun(step);
                host.Cancel(backupCommand);
            }
            return;
        }
        backupBusy = true;
        backupIssue.Visibility = Visibility.Collapsed;
        if (backupFormIssue != null) backupFormIssue.Visibility = Visibility.Collapsed;
        try { await step(); }
        catch (Exception) { if (!BackupLeaving) BackupMessage(Strings.BackupFailure); }
        finally
        {
            backupBusy = false;
            var next = afterBackup;
            afterBackup = null;
            if (!host.Closing) next?.Invoke();
        }
    }

    private Task<JsonElement> BackupAsk(string action, JsonObject? fields = null, string? password = null, string? passphrase = null)
    {
        var completion = new TaskCompletionSource<JsonElement>(TaskCreationOptions.RunContinuationsAsynchronously);
        backupAction = action;
        backupProgress.Children.Clear();
        var inline = action switch { "open" => backupOpenFile, "upload" => backupUpload, _ => null };
        var original = inline?.Content;
        if (inline != null)
        {
            inline.IsEnabled = false;
            inline.Content = BackupText(Strings.BackupProgress(action));
            AutomationProperties.SetName(inline, Strings.BackupProgress(action));
        }
        else if (action is not ("close" or "preview" or "list" or "configure"))
        {
            var status = BackupText(Strings.BackupProgress(action));
            status.VerticalAlignment = VerticalAlignment.Center;
            AutomationProperties.SetLiveSetting(status, AutomationLiveSetting.Polite);
            backupProgress.Children.Add(new ProgressRing { Width = 18, Height = 18, IsActive = true });
            backupProgress.Children.Add(status);
            if (CancellableBackup)
                backupProgress.Children.Add(BackupButton(Strings.Cancel, () => host.Cancel(backupCommand)));
            backupProgress.Visibility = Visibility.Visible;
        }
        void Answer(JsonElement reply)
        {
            if (inline != null)
            {
                inline.Content = original;
                inline.IsEnabled = true;
                AutomationProperties.SetName(inline, action == "open" ? Strings.BackupImport : Strings.BackupUpload);
            }
            backupCommand = 0;
            backupAction = "";
            backupProgress.Visibility = Visibility.Collapsed;
            backupProgress.Children.Clear();
            var data = reply.Field("data");
            if (!reply.Ok() || data.ValueKind != JsonValueKind.Object)
            {
                if (!BackupLeaving && reply.Str("status") != "cancelled") BackupMessage(Strings.BackupFailure);
                completion.TrySetResult(default);
                return;
            }
            if (data.Number("token") is > 0 and var token) backupToken = token;
            completion.TrySetResult(data.Clone());
        }
        if (!host.SendBackup(action, fields, password, passphrase, Answer, out backupCommand)) Answer(default);
        return completion.Task;
    }

    private async Task ReleaseBackup()
    {
        if (backupToken == 0) return;
        var result = await BackupAsk("close", new() { ["token"] = backupToken });
        if (result.ValueKind != JsonValueKind.Object || result.Str("error") != "")
        {
            // Keep ownership if dispatch failed. Back can retry the same close.
            throw new InvalidOperationException();
        }
        backupToken = 0;
    }

    private bool BackToBackupList()
    {
        if (backupList) return false;
        if (!DeferBackupLeave(() => BackupRun(() => BackupHome()))) BackupRun(() => BackupHome());
        return true;
    }

    private bool DeferBackupLeave(Action next)
    {
        if (backupDialog != null || filePickers > 0 || afterBackup != null) return true;
        if (backupBusy)
        {
            afterBackup = () => { if (!DeferBackupLeave(next)) next(); };
            if (CancellableBackup) host.Cancel(backupCommand);
            return true;
        }
        if (backupDirty)
        {
            DiscardBackup(next);
            return true;
        }
        ClearBackupPage();
        if (backupToken == 0) return false;
        BackupRun(async () => { await ReleaseBackup(); afterBackup = next; });
        return true;
    }

    private async void DiscardBackup(Action next)
    {
        if (!await BackupConfirm(Strings.BackupDiscard, "", Strings.DiscardChanges, true)) return;
        backupDirty = false;
        if (!DeferBackupLeave(next)) next();
    }

    private async Task<bool> BackupConfirm(string title, string message, string label, bool danger)
    {
        var dialog = new ContentDialog
        {
            XamlRoot = Root.XamlRoot, RequestedTheme = Root.ActualTheme,
            Title = title, PrimaryButtonText = label, CloseButtonText = Strings.Cancel,
            DefaultButton = ContentDialogButton.Close
        };
        if (message.Length > 0) dialog.Content = new ScrollViewer
        {
            Content = BackupText(message), HorizontalScrollMode = ScrollMode.Disabled,
            HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled, MaxHeight = Math.Max(88, Root.ActualHeight - 245)
        };
        if (danger) dialog.PrimaryButtonStyle = StyleFor("DestructiveButton");
        backupDialog = dialog;
        try { return await dialog.ShowAsync() == ContentDialogResult.Primary && !host.Closing; }
        catch (Exception) { return false; }
        finally { backupDialog = null; }
    }

    private async Task BackupHome(string note = "", bool error = false)
    {
        await ReleaseBackup();
        if (BackupLeaving) return;
        BackupPage(Strings.Backups, home: true);
        backupState = await BackupAsk("status");
        if (BackupLeaving) return;
        var state = backupState;
        bool connected = state.Flag("connected");
        if (connected)
        {
            var account = new StackPanel { Margin = new Thickness(0, 18, 0, 0), Spacing = 10 };
            backupBody.Children.Add(account);
            var address = Uri.TryCreate(state.Str("url"), UriKind.Absolute, out var uri) ? uri.Authority : "WebDAV";
            BackupRow(account, address, state.Str("username") + " · " + state.Str("directory"), "\uE753",
                () => BackupRun(EditDav, true));
            var controls = new StackPanel { Spacing = 4 };
            var upload = backupUpload = BackupButton(Strings.BackupUpload, () => BackupRun(UploadBackup), "AccentButtonStyle");
            controls.Children.Add(upload);
            if (state.Str("lastBackup") is { Length: > 0 } when)
                controls.Children.Add(BackupText(Strings.BackupLast(when), "PreferenceNote"));
            account.Children.Add(controls);
            if (note.Length > 0) account.Children.Add(BackupText(note, error ? "BackupError" : "BodyTextBlockStyle"));
            var refresh = new Button { Style = StyleFor("Tool"), Content = new FontIcon { Glyph = "\uE72C", FontSize = 16 } };
            Describe(refresh, Strings.Refresh);
            refresh.Click += (_, _) => BackupRun(() => BackupHome());
            var header = BackupText(BackupLabel("backups", Strings.BackupList), "BodyStrongTextBlockStyle");
            header.VerticalAlignment = VerticalAlignment.Center;
            var heading = new Grid { Margin = new Thickness(0, 16, 0, 5) };
            heading.ColumnDefinitions.Add(new ColumnDefinition());
            heading.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            heading.Children.Add(header);
            Grid.SetColumn(refresh, 1);
            heading.Children.Add(refresh);
            backupBody.Children.Add(heading);
            var listing = new StackPanel { Spacing = 4 };
            listing.Children.Add(BackupText(Strings.BackupProgress("list"), "MinorText"));
            backupBody.Children.Add(listing);
            AddBackupFiles();
            upload.IsEnabled = refresh.IsEnabled = false;
            var result = await BackupAsk("list");
            upload.IsEnabled = refresh.IsEnabled = true;
            listing.Children.Clear();
            if (BackupLeaving) return;
            if (result.Field("items") is { ValueKind: JsonValueKind.Array } items)
            {
                if (items.GetArrayLength() == 0) listing.Children.Add(BackupText(Strings.BackupEmpty, "MinorText"));
                foreach (var item in items.EnumerateArray())
                    BackupRow(listing, item.Str("title"), item.Str("subtitle"), "\uE7C3",
                        () => BackupRun(() => InspectBackup(item)));
            }
            else
            {
                listing.Children.Add(BackupText(BackupError(result), "BackupError"));
                listing.Children.Add(BackupButton(Strings.Retry, () => BackupRun(() => BackupHome())));
            }
        }
        else
        {
            backupBody.Children.Add(new TextBlock { Text = Strings.BackupIntro, Style = StyleFor("MinorText"),
                TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 10, 0, 0) });
            AddBackupFiles();
            var dav = Group(backupBody, "WebDAV");
            if (state.Flag("unreadable") || state.Flag("damaged") || state.Str("message") != "" || state.ValueKind == JsonValueKind.Undefined)
            {
                dav.Children.Add(BackupText(BackupError(state), "BackupError"));
                if (!state.Flag("damaged")) dav.Children.Add(BackupButton(Strings.Retry, () => BackupRun(() => BackupHome())));
            }
            BackupRow(dav, Strings.BackupConnect, "", "\uE753", () => BackupRun(EditDav));
            if (note.Length != 0) BackupMessage(note, error);
        }
    }

    private static string BackupError(JsonElement result) =>
        result.Str("message") is { Length: > 0 } message ? message : Strings.BackupFailure;

    private void AddBackupFiles()
    {
        var files = Group(backupBody, Strings.BackupFiles);
        BackupRow(files, Strings.BackupExport, Strings.BackupExportHint, "\uE792", () => BackupRun(ExportPage, true));
        backupOpenFile = BackupRow(files, Strings.BackupImport, Strings.BackupImportHint, "\uE8E5", () => BackupRun(ImportBackup, true), enter: false);
    }

    private async Task UploadBackup()
    {
        var result = await BackupAsk("upload");
        if (BackupLeaving || result.ValueKind == JsonValueKind.Undefined) return;
        if (result.Str("error") != "") await BackupHome(BackupError(result), true);
        else await BackupHome(Strings.BackupSent(result.Str("name")));
    }
}
