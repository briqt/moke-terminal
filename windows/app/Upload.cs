// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml;
using static MokeTerminal.MainWindow;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    internal bool DecideUpload(ulong view, ulong token, string action) =>
        host.Send("upload", view, new() { ["token"] = token, ["action"] = action },
            result => Report("upload", result.Str("code"), FindSession(view)));

    // Each event is the whole state of the one batch a session can have.
    private void UploadEvent(SessionRow row, PaneView? owner, JsonElement value)
    {
        ulong token = value.Number("token");
        string state = value.Str("state");
        owner?.WithdrawUpload(row);
        if (state != "failed") Withdraw("upload.failed", row);
        if (state is "closed" or "asking" or "failed") Withdraw("upload", row);
        var files = value.Field("files").ValueKind == JsonValueKind.Array ? value.Field("files").EnumerateArray().ToArray() : [];
        int count = value.Int("count", files.Length);
        void Decide(string action) => DecideUpload(row.Id, token, action);
        switch (state)
        {
            case "reading":
                Notify(NoticeKind.Offer, "upload", Strings.PreparingUpload, row, actions: (Strings.Cancel, () => Decide("close")));
                break;
            case "asking":
                if (owner != null && OwnsKeyboard(owner) && row.Remote != null) owner.AskUpload(row, value, files, count);
                else Decide("close");
                break;
            case "sending":
                long total = (long)value.Number("total");
                Notify(NoticeKind.Offer, "upload", Strings.Uploading(count, files.Length > 0 ? files[0].Str("name") : "",
                    total > 0 ? (int)((long)value.Number("sent") * 100 / total) : 0), row, actions: (Strings.Cancel, () => Decide("close")));
                break;
            case "sent":
                Notify(NoticeKind.Offer, "upload", Strings.Uploaded(count), row,
                    close: () => Decide("close"), actions: (Strings.InsertPath(count), () => Decide("insert")));
                break;
            case "failed":
                Notify(NoticeKind.Offer, "upload.failed", Strings.Notice("upload", value.Str("code")), row,
                    close: () => Decide("close"), actions: (Strings.Retry, () => Decide("confirm")));
                break;
        }
    }
}

public sealed partial class PaneView
{
    internal void WithdrawUpload(SessionRow row)
    {
        if (pendingPaste is not { Upload: true } open || open.View != row.Id) return;
        pendingPaste = null;
        HidePaste();
    }

    // The reconnect notice owns the strip while the connection is down.
    // Keep the upload visible separately until it can be retried there.
    private Notice? interrupted;
    private void UpdateInterruptedUpload(Notice? failedUpload)
    {
        var failure = !offTerminal && !window.SidebarOpen && current?.Remote?.Stage == "disconnected"
            ? failedUpload : null;
        if (failure == interrupted) return;
        interrupted = failure;
        InterruptedUpload.Children.Clear();
        InterruptedUpload.Visibility = failure == null ? Visibility.Collapsed : Visibility.Visible;
        if (failure == null) return;
        InterruptedUpload.Children.Add(Announced(new TextBlock { Text = failure.Text, Style = StyleFor("StripText") },
            AutomationLiveSetting.Assertive));
        var close = new Button { Content = Strings.Close, Style = StyleFor("StripButton"), AllowFocusOnInteraction = false };
        close.Click += (_, _) => failure.Close?.Invoke();
        Grid.SetColumn(close, 1);
        InterruptedUpload.Children.Add(close);
    }

    internal void AskUpload(SessionRow row, JsonElement value, JsonElement[] files, int count)
    {
        ulong token = value.Number("token");
        var remote = row.Remote!;
        // Over the end of the page that has room beside the current line.
        bool low = attached && Native.moke_strip(host.Handle, bound,
            (uint)Math.Ceiling(251 * XamlRoot.RasterizationScale), -1, 0) == 1;
        var prompt = new PastePrompt(row.Id, token, remote.Attempt, remote.PaneSample, inputEpoch, low ? int.MaxValue : 10, true);
        if (!CurrentPaste(prompt))
        {
            window.DecideUpload(row.Id, token, "close");
            return;
        }
        ClearPaste();
        pendingPaste = prompt;
        PasteTitle.Text = Strings.AskUpload(remote.Target.Label);
        PasteNote.Text = value.Str("destination") + " · " + Strings.FileCount(count, (long)value.Number("total"));
        foreach (var file in files)
        {
            var line = new Grid { ColumnSpacing = 16, MinHeight = 17 };
            line.ColumnDefinitions.Add(new ColumnDefinition());
            line.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            var name = new TextBlock { Text = file.Str("name"), FontSize = 12, TextTrimming = TextTrimming.CharacterEllipsis };
            var size = new TextBlock { Text = Strings.FileSize((long)file.Number("size")), Style = StyleFor("Subtle") };
            Grid.SetColumn(size, 1);
            line.Children.Add(name);
            line.Children.Add(size);
            PastePreview.Children.Add(line);
        }
        if (count > files.Length) PreviewMore(Strings.MoreFiles(count - files.Length));
        ShowPaste(prompt, Strings.Upload);
    }
}
