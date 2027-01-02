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
    private static readonly string[] BackupCategories = ["hosts", "keys", "networks", "fingerprints", "settings"];

    private static JsonObject BackupItem(JsonElement item) => new() { ["item"] = JsonNode.Parse(item.GetRawText()) };

    private async Task InspectBackup(JsonElement item)
    {
        await ReleaseBackup();
        if (BackupLeaving) return;
        BackupPage(item.Str("title"));
        var opened = await BackupAsk("download", BackupItem(item));
        if (BackupLeaving) return;
        if (opened.Number("token") == 0)
        {
            var error = BackupBlock(backupBody);
            error.Children.Add(BackupText(BackupError(opened), "BackupError"));
            error.Children.Add(BackupButton(Strings.Retry, () => BackupRun(() => InspectBackup(item))));
            return;
        }
        await BackupDetail(opened);
    }

    private async Task BackupDetail(JsonElement opened)
    {
        var item = opened.Field("item");
        string title = opened.Str("title");
        if (title == "") title = item.Str("title");
        BackupPage(title == "" ? Strings.BackupImport : title);
        string subtitle = opened.Str("subtitle");
        if (subtitle == "") subtitle = item.Str("subtitle");
        if (subtitle.Length > 0) backupBody.Children.Add(BackupText(subtitle, "MinorText"));
        if (opened.Number("file") != 0)
        {
            await RestoreOptions(opened);
            if (BackupLeaving) return;
        }
        else if (opened.Str("error") is "PASSWORD_REQUIRED" or "WRONG_PASSWORD")
        {
            var fields = BackupBlock(backupBody);
            var pass = BackupSecret(fields, Strings.BackupPassword);
            fields.Children.Add(BackupText(Strings.BackupUnlockHint, "PreferenceNote"));
            async Task Unlock()
            {
                if (pass.Password.Length == 0) { BackupInvalid(pass, Strings.BackupRequired); return; }
                var pending = BackupAsk("unlock", new() { ["token"] = backupToken }, passphrase: pass.Password);
                pass.IsEnabled = false;
                JsonElement result;
                try { result = await pending; }
                finally { pass.IsEnabled = true; }
                if (BackupLeaving || result.ValueKind == JsonValueKind.Undefined) return;
                if (result.Str("error") != "")
                {
                    BackupInvalid(pass, BackupError(result));
                    return;
                }
                await BackupDetail(result);
            }
            fields.Children.Add(BackupButton(Strings.BackupUnlock, () => BackupRun(Unlock), "AccentButtonStyle"));
            pass.KeyDown += (_, e) =>
            {
                if (e.Key != Windows.System.VirtualKey.Enter || e.Handled) return;
                e.Handled = true;
                BackupRun(Unlock);
            };
            BackupFocus(pass);
        }
        else BackupBlock(backupBody).Children.Add(BackupText(BackupError(opened), "BackupError"));

        if (item.ValueKind == JsonValueKind.Object && opened.Str("deleteTitle") != "")
        {
            async Task Delete()
            {
                if (!await BackupConfirm(opened.Str("deleteTitle"), opened.Str("deleteMessage"), Strings.Delete, true)) return;
                var fields = BackupItem(item);
                fields["confirmed"] = true;
                var result = await BackupAsk("delete", fields);
                if (BackupLeaving) return;
                // The previous listing was consumed by the delete, including a conflict.
                // Only an explicit selection in a fresh list can authorize another attempt.
                if (result.Str("error") != "" || result.ValueKind == JsonValueKind.Undefined)
                    await BackupHome(BackupError(result), true);
                else await BackupHome();
            }
            var danger = BackupBlock(backupBody);
            danger.Margin = new Thickness(0, 36, 0, 0);
            danger.Children.Add(BackupButton(Strings.BackupDelete, () => BackupRun(Delete), "DestructiveButton"));
        }
    }

    private async Task RestoreOptions(JsonElement opened)
    {
        var group = Group(backupBody, Strings.BackupWhat);
        var boxes = new Dictionary<string, CheckBox>();
        var counts = opened.Field("counts");
        foreach (string category in BackupCategories)
        {
            var title = Strings.BackupCategory(category);
            var count = Strings.BackupCount(counts.Int(category));
            var row = new Grid { Style = StyleFor("PreferenceRowStyle"), MinHeight = 46, Padding = new Thickness(0) };
            var words = new Grid { ColumnSpacing = 12, VerticalAlignment = VerticalAlignment.Center };
            words.ColumnDefinitions.Add(new ColumnDefinition());
            words.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            words.Children.Add(BackupText(title));
            var detail = BackupText(count, "MinorText");
            Grid.SetColumn(detail, 1);
            words.Children.Add(detail);
            var box = new CheckBox { IsChecked = true, Content = words, HorizontalAlignment = HorizontalAlignment.Stretch,
                HorizontalContentAlignment = HorizontalAlignment.Stretch, VerticalAlignment = VerticalAlignment.Stretch,
                VerticalContentAlignment = VerticalAlignment.Center, Padding = new Thickness(12, 0, 0, 0),
                Margin = new Thickness(12, 0, 12, 0), FocusVisualMargin = new Thickness(-14, -2, -14, -2) };
            AutomationProperties.SetName(box, title + ", " + count);
            boxes.Add(category, box);
            row.Children.Add(box);
            group.Children.Add(row);
        }
        var modes = Group(backupBody, Strings.BackupMode);
        var merge = new RadioButton { Content = Strings.BackupMerge, IsChecked = true, MinWidth = 0 };
        var replace = new RadioButton { Content = Strings.BackupReplace, MinWidth = 0 };
        modes.Children.Add(new StackPanel { Orientation = Orientation.Horizontal, Spacing = 24, Children = { merge, replace } });
        var hint = BackupText(BackupLabel("mergeHint", Strings.BackupModeHint(false)), "PreferenceNote");
        modes.Children.Add(hint);
        var changes = Group(backupBody, Strings.BackupChanges);
        AutomationProperties.SetLiveSetting(changes, AutomationLiveSetting.Polite);

        JsonElement plan = default;
        int revision = 0;
        bool auto = false, pending = false;
        Button apply = null!;
        apply = BackupButton(Strings.BackupApply, () => BackupRun(Apply), "AccentButtonStyle");
        apply.IsEnabled = false;
        BackupBlock(backupBody).Children.Add(apply);

        async Task Apply()
        {
            var selected = plan;
            if (!apply.IsEnabled || selected.Number("preview") == 0) return;
            if (!await BackupConfirm(selected.Str("confirmTitle"), selected.Str("confirmMessage"),
                Strings.BackupApply, selected.Flag("dangerous"))) return;
            if (selected.Number("preview") != plan.Number("preview") || BackupLeaving) return;
            apply.IsEnabled = merge.IsEnabled = replace.IsEnabled = false;
            foreach (var box in boxes.Values) box.IsEnabled = false;
            var result = await BackupAsk("apply", new() { ["preview"] = selected.Number("preview"), ["confirmed"] = true });
            if (BackupLeaving) return;
            if (result.Str("outcome") is not ("full" or "partial" or "failed"))
            {
                BackupMessage(BackupError(result));
                foreach (var box in boxes.Values) box.IsEnabled = true;
                merge.IsEnabled = replace.IsEnabled = true;
                await Preview();
                return;
            }
            BackupResult(result, opened);
        }

        async Task Preview()
        {
            pending = true;
            try
            {
                while (!BackupLeaving)
                {
                    int requested = revision;
                    var categories = new JsonArray();
                    foreach (var (name, box) in boxes)
                        if (box.IsChecked == true) categories.Add((JsonNode)name);
                    apply.IsEnabled = false;
                    changes.Children.Clear();
                    if (categories.Count == 0) return;
                    changes.Children.Add(BackupText(Strings.BackupProgress("preview"), "MinorText"));
                    var request = new JsonObject { ["file"] = opened.Number("file"), ["categories"] = categories,
                        ["replace"] = replace.IsChecked == true, ["auto"] = auto };
                    auto = false;
                    var result = await BackupAsk("preview", request);
                    if (BackupLeaving) return;
                    if (requested != revision) continue;
                    changes.Children.Clear();
                    if (result.Str("error") != "" || result.Number("preview") == 0)
                    {
                        changes.Children.Add(BackupText(BackupError(result), "BackupError"));
                        changes.Children.Add(BackupButton(Strings.Retry, () => BackupRun(Preview)));
                        return;
                    }
                    plan = result;
                    if (result.Str("modeHint") is { Length: > 0 } description) hint.Text = description;
                    var selected = result.Field("categories").EnumerateArray().Select(c => c.GetString()).ToHashSet();
                    foreach (var (name, box) in boxes) box.IsChecked = selected.Contains(name);
                    BackupLines(changes, result);
                    apply.IsEnabled = selected.Count > 0 && result.Flag("canApply");
                    return;
                }
            }
            finally { pending = false; }
        }
        void Changed(bool selectDependencies)
        {
            plan = default;
            apply.IsEnabled = false;
            ++revision;
            auto = selectDependencies;
            hint.Text = BackupLabel(replace.IsChecked == true ? "replaceHint" : "mergeHint", Strings.BackupModeHint(replace.IsChecked == true));
            if (!pending) BackupRun(Preview);
        }
        foreach (var (name, box) in boxes)
        {
            void Toggle() => Changed(name == "hosts" && box.IsChecked == true);
            box.Click += (_, _) => Toggle();
            var row = (Grid)box.Parent;
            row.Tapped += (_, e) =>
            {
                if (!ReferenceEquals(e.OriginalSource, row) || !box.IsEnabled) return;
                box.IsChecked = box.IsChecked != true;
                box.Focus(FocusState.Pointer);
                Toggle();
                e.Handled = true;
            };
        }
        replace.Click += (_, _) => Changed(false);
        merge.Click += (_, _) => Changed(false);
        BackupFocus(boxes["hosts"]);
        await Preview();
    }

    private static void BackupLines(StackPanel fields, JsonElement data)
    {
        if (data.Field("lines") is not { ValueKind: JsonValueKind.Array } lines) return;
        foreach (var line in lines.EnumerateArray())
            if (line.GetString() is { Length: > 0 } text) fields.Children.Add(BackupText(text));
    }

    private void BackupResult(JsonElement result, JsonElement opened)
    {
        BackupPage(result.Str("title"));
        var summary = BackupBlock(backupBody);
        BackupLines(summary, result);
        if (result.Flag("retry"))
            summary.Children.Add(BackupButton(Strings.BackupAgain, () => BackupRun(() => BackupDetail(opened))));
        if (result.Field("needsLogin") is { ValueKind: JsonValueKind.Array } networks && networks.GetArrayLength() > 0)
        {
            var group = Group(backupBody, result.Str("loginTitle") is { Length: > 0 } title ? title : BackupLabel("login", Strings.BackupLogins));
            foreach (var item in networks.EnumerateArray())
                if (item.GetString() is { Length: > 0 } name) group.Children.Add(BackupText(name));
            group.Children.Add(BackupText(Strings.BackupLoginHint, "PreferenceNote"));
        }
        var done = BackupButton(Strings.Done, () => BackToBackupList(), "AccentButtonStyle");
        BackupBlock(backupBody).Children.Add(done);
        BackupFocus(done);
    }
}
