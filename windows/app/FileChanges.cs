// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Windows.System;
using static MokeTerminal.MainWindow;

namespace MokeTerminal;

public sealed partial class FileInspector
{
    private bool Editing => Editor.Visibility == Visibility.Visible;
    private bool submitting, loadingName;
    private string? refusedName;
    private long editorEpoch;
    private ulong progressRequest;
    private readonly Dictionary<(ulong View, ulong Request), ContentDialog> questions = [];

    private void SetupChanges()
    {
        StopOperation.Content = Word("stop");
        StopOperation.Click += (_, _) =>
        {
            if (progressRequest != 0) Command("stop", new() { ["request"] = progressRequest });
        };
        NameField.TextCompositionStarted += (_, _) => composing = true;
        NameField.TextCompositionEnded += (_, _) => composing = false;
        NameField.TextChanging += (_, _) =>
        {
            if (loadingName || submitting || !Editing || composing) return;
            refusedName = null;
            NameError.Visibility = Visibility.Collapsed;
            Command("draft", new() { ["text"] = NameField.Text });
        };
        NameField.KeyDown += (_, e) =>
        {
            if (composing || e.OriginalKey == (VirtualKey)0xE5 || e.Key is not (VirtualKey.Enter or VirtualKey.Escape)) return;
            e.Handled = true;
            window.ClaimShortcut((uint)e.Key);
            if (!e.KeyStatus.WasKeyDown) FinishName(e.Key == VirtualKey.Escape);
        };
        NameField.LostFocus += (_, _) =>
        {
            if (window.Active && NameField.Text != refusedName) FinishName(false);
        };
    }

    private void FinishName(bool cancel)
    {
        if (!Editing || submitting || composing || loadingName || host.Closing || view == 0) return;
        submitting = true;
        long epoch = editorEpoch;
        if (!Command(cancel ? "cancelEdit" : "submit", cancel ? null : new() { ["text"] = NameField.Text }, reply =>
        {
            if (epoch != editorEpoch || reply.Ok()) return;
            submitting = false;
            Issue(reply.Str("code"));
        })) submitting = false;
    }

    private void ShowField(JsonElement field)
    {
        long epoch = ++editorEpoch;
        bool was = Editing;
        bool focused = ContainsFocus(NameField);
        loadingName = true;
        submitting = false;
        try
        {
            if (field.ValueKind != JsonValueKind.Object)
            {
                Editor.Visibility = Visibility.Collapsed;
                NameField.Text = "";
                if (focused) FocusList();
                return;
            }
            string label = field.Str("operation") switch
            {
                "createFolder" => "newFolder",
                "createFile" => "newFile",
                _ => "rename"
            };
            AutomationProperties.SetName(NameField, Word(label));
            string error = field.Field("error").Str("text");
            NameField.Text = field.Str("text");
            refusedName = error.Length > 0 ? NameField.Text : null;
            NameError.Text = error;
            NameError.Visibility = error.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
            if (error.Length > 0) Announce(NameError);
            string? key = field.Field("key").ValueKind is JsonValueKind.String or JsonValueKind.Array
                ? Native.FileName(field.Field("key")) : null;
            if (key != null) Files.ScrollIntoView(key);
            Editor.Visibility = Visibility.Visible;
            Editor.UpdateLayout();
            int end = Math.Clamp(Native.FileSelectionEnd(field), 0, NameField.Text.Length);
            DispatcherQueue.TryEnqueue(() =>
            {
                if (epoch != editorEpoch || !Editing || view == 0 || host.Closing) return;
                double y = HeaderHeight;
                if (key != null && Files.ContainerFromItem(key) is ListViewItem row)
                    y = row.TransformToVisual(Files).TransformPoint(default).Y;
                Editor.Margin = new Thickness(9, Math.Min(Math.Max(0, y - 5),
                    Math.Max(0, Files.ActualHeight - Editor.ActualHeight)), 9, 0);
                // The host also replays unfinished fields on a tab switch.
                // Check focus after layout, before moving the keyboard.
                if (ContainsFocus(this))
                {
                    NameField.Focus(FocusState.Programmatic);
                    if (!was) NameField.Select(0, end);
                }
            });
        }
        finally { loadingName = false; }
    }

    private void ClearChanges()
    {
        ++editorEpoch;
        submitting = true;
        Editor.Visibility = Operation.Visibility = Visibility.Collapsed;
        progressRequest = 0;
        refusedName = null;
        composing = false;
        NameField.Text = "";
    }

    private bool ChangeEvent(ulong id, JsonElement data)
    {
        var kind = data.Str("kind");
        if (kind == "ask") { Ask(id, data); return true; }
        if (kind == "dismiss")
        {
            var token = (id, data.Number("request"));
            if (questions.Remove(token, out var dialog)) window.DismissDialog(dialog);
            return true;
        }
        if (kind == "result")
        {
            if (id == view)
            {
                progressRequest = 0;
                Operation.Visibility = Visibility.Collapsed;
            }
            var owner = window.FindSession(id);
            string note = data.Field("notice").Str("text");
            if (note.Length > 0) window.Notify(NoticeKind.Failure, "files.result", note, owner, passes: true);
            else if (data.Str("moved") is { Length: > 0 } moved)
                window.Notify(NoticeKind.Status, "files.moved", moved, owner, passes: true);
            return true;
        }
        if (kind == "item" && data.Field("copy") is { ValueKind: JsonValueKind.Object } copy)
        {
            string path = Native.FileName(copy.Field("path"));
            string label = copy.Field("button").Str("label");
            var owner = window.FindSession(id);
            string message = copy.Str("text");
            string gone = copy.Str("gone");
            string key = "files.copy." + data.Str("name");
            async void Show()
            {
                try
                {
                    if (await window.ShellFile("reveal", path, CancellationToken.None) == "ok") return;
                }
                catch (Exception) { }
                window.Notify(NoticeKind.Failure, key, gone, owner, passes: true);
            }
            window.Notify(NoticeKind.Offer, key, message, owner, !copy.Flag("persistent"),
                () => window.Withdraw(key, owner), (label, Show));
            return true;
        }
        if (view == 0 || id != view || id != sent) return false;
        if (kind == "edit") { ShowField(data.Field("field")); return true; }
        if (kind != "progress") return false;
        progressRequest = data.Number("request");
        OperationText.Text = data.Str("name") + " · " + data.Str("progress");
        StopOperation.IsEnabled = !data.Flag("stopping");
        Operation.Visibility = Visibility.Visible;
        return true;
    }

    private async void Ask(ulong viewId, JsonElement data)
    {
        var id = (viewId, data.Number("request"));
        if (host.Closing || questions.ContainsKey(id)) return;
        // The poll buffer is reused while this question waits for the window.
        var buttons = data.Field("buttons").Clone().EnumerateArray().ToArray();
        var cancel = buttons.FirstOrDefault(b => b.Flag("default"));
        var body = new StackPanel { Spacing = 10 };
        if (data.Str("message") is { Length: > 0 } message)
            body.Children.Add(new TextBlock { Text = message, TextWrapping = TextWrapping.Wrap });
        string choice = cancel.Str("choice");
        var dialog = new WindowDialog
        {
            Title = data.Str("title"), Content = body,
            CloseButtonText = cancel.Str("label"), DefaultButton = ContentDialogButton.Close
        };
        var choices = buttons.Where(b => !b.Flag("default")).ToArray();
        foreach (var entry in choices)
        {
            if (choices.Length == 1)
            {
                dialog.PrimaryButtonText = entry.Str("label");
                if (entry.Flag("destructive")) dialog.PrimaryButtonStyle = StyleFor("DestructiveButton");
                continue;
            }
            var button = new Button { Content = entry.Str("label"), HorizontalAlignment = HorizontalAlignment.Stretch };
            if (entry.Flag("destructive")) button.Style = StyleFor("DestructiveButton");
            button.Click += (_, _) =>
            {
                if (questions.GetValueOrDefault(id) != dialog) return;
                choice = entry.Str("choice");
                dialog.Hide();
            };
            body.Children.Add(button);
        }
        questions.Add(id, dialog);
        var result = await window.ShowDialog(dialog);
        if (questions.GetValueOrDefault(id) != dialog) return;
        questions.Remove(id);
        if (host.Closing || result == null) return;
        if (result == ContentDialogResult.Primary && choices.Length == 1) choice = choices[0].Str("choice");
        Send(viewId, "answer", new() { ["request"] = id.Item2, ["choice"] = choice });
    }
}
