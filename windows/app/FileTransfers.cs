// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text;
using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using static MokeTerminal.MainWindow;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private bool hasTransfers;

    private void ShowTransfers()
    {
        if (inspector == null || !FileAvailable) return;
        DismissSidebar();
        ShowFiles(true);
        inspector.ExpandTransfers();
    }

    internal void TransferSummary(JsonElement summary)
    {
        FileProgress.Content = summary.Str("sidebar");
        hasTransfers = summary.Flag("showSidebar");
        UpdateTransferBadge();
    }

    private void UpdateTransferBadge() => FileProgress.Visibility =
        hasTransfers && !filesOpen && FileAvailable ? Visibility.Visible : Visibility.Collapsed;
}

public sealed partial class FileInspector
{
    private sealed class TransferLine
    {
        internal readonly Grid Row = new() { Padding = new Thickness(8, 5, 0, 5), ColumnSpacing = 4 };
        internal readonly TextBlock Name = new() { FontSize = 13, TextTrimming = TextTrimming.CharacterEllipsis };
        internal readonly TextBlock Detail = new() { Style = StyleFor("Subtle"), TextTrimming = TextTrimming.CharacterEllipsis };
        internal readonly StackPanel Buttons = new() { Orientation = Orientation.Horizontal };
        internal string? Path;
        internal TransferLine()
        {
            Row.ColumnDefinitions.Add(new ColumnDefinition());
            Row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            Row.Children.Add(new StackPanel { Spacing = 2, Children = { Name, Detail } });
            Grid.SetColumn(Buttons, 1);
            Row.Children.Add(Buttons);
        }
    }

    private readonly Dictionary<string, TransferLine> transfers = [];
    private sealed class TransferReport
    {
        internal readonly StringBuilder Text = new();
        internal int Next;
    }
    private readonly Dictionary<string, TransferReport> reports = [];
    private HashSet<string>? previousTransfers;
    private bool expanded, foldable, retryStorage;

    private void SetupTransfers()
    {
        Summary.Click += (_, _) => { expanded = !expanded; FitJobs(); };
        SizeChanged += (_, _) => FitJobs();
        SetupDrop();
    }

    internal void ExpandTransfers()
    {
        expanded = true;
        FitJobs();
    }

    private void FitJobs()
    {
        TransferPanel.MaxHeight = Math.Max(32, ActualHeight * 0.4);
        Summary.Visibility = foldable ? Visibility.Visible : Visibility.Collapsed;
        SummaryGlyph.Glyph = expanded ? "\uE70D" : "\uE70E";
        JobScroll.Visibility = foldable && !expanded ? Visibility.Collapsed : Visibility.Visible;
    }

    private void RemoveTask(string id)
    {
        if (transfers.Remove(id, out var entry)) Jobs.Children.Remove(entry.Row);
        reports.Remove(id);
    }

    private bool TransferEvent(ulong id, JsonElement data)
    {
        string task = data.Str("task");
        switch (data.Str("kind"))
        {
            case "resetTransfers":
                previousTransfers = [.. transfers.Keys];
                return true;
            case "transfer":
                previousTransfers?.Remove(task);
                PresentTransfer(task, data);
                return true;
            case "removeTransfer":
                RemoveTask(task);
                return true;
            case "transfers":
                if (previousTransfers != null)
                {
                    foreach (var old in previousTransfers) RemoveTask(old);
                    previousTransfers = null;
                }
                foldable = data.Flag("foldable");
                if (!foldable) expanded = false;
                SummaryText.Text = data.Str("summary");
                AutomationProperties.SetName(Summary, SummaryText.Text);
                TransferPanel.Visibility = transfers.Count == 0 ? Visibility.Collapsed : Visibility.Visible;
                FitJobs();
                window.TransferSummary(data);
                return true;
            case "transferIssues":
                if (id != view || task.Length == 0) return true;
                if (data.Int("start") == 0) reports[task] = new();
                if (!reports.TryGetValue(task, out var report)) return true;
                if (data.Int("start") != report.Next)
                {
                    reports.Remove(task);
                    return true;
                }
                var part = data.Str("text");
                report.Text.Append(part);
                report.Next += part.Count(c => c == '\n');
                if (data.Flag("end"))
                {
                    reports.Remove(task);
                    ShowIssues(data, report.Text.ToString());
                }
                return true;
            case "notice" when data.Field("reason").Field("button").Str("action") == "retryStorage":
                retryStorage = true;
                return false;
            default: return false;
        }
    }

    private void PresentTransfer(string task, JsonElement data)
    {
        if (!transfers.TryGetValue(task, out var line))
        {
            transfers[task] = line = new TransferLine();
            Jobs.Children.Add(line.Row);
        }
        line.Name.Text = data.Str("name");
        line.Detail.Text = data.Str("detail");
        ToolTipService.SetToolTip(line.Row, line.Name.Text + "\n" + line.Detail.Text);
        line.Path = data.Field("path").ValueKind is JsonValueKind.String or JsonValueKind.Array
            ? Native.FileName(data.Field("path")) : null;
        int index = 0;
        foreach (var item in data.Field("buttons").EnumerateArray())
        {
            string action = item.Str("action");
            Button button;
            // Keep a pressed button alive through progress-only updates.
            if (index < line.Buttons.Children.Count && line.Buttons.Children[index] is Button held && held.Tag as string == action)
                button = held;
            else
            {
                var glyph = action switch
                {
                    "cancel" => "\uE71A", "resume" => "\uE768", "retry" => "\uE72C",
                    "reveal" => "\uE8B7", "issues" => "\uE8FD", _ => "\uE711"
                };
                button = new Button { Tag = action, Style = StyleFor("Tool"), Content = new FontIcon { Glyph = glyph, FontSize = 13 } };
                Describe(button, item.Str("title"));
                button.Click += (_, _) =>
                {
                    if (!button.IsEnabled || transfers.GetValueOrDefault(task) != line || !line.Buttons.Children.Contains(button)) return;
                    if (action == "reveal" && line.Path != null) RevealTransfer(line.Path);
                    else Command("transfer", new() { ["task"] = task, ["operation"] = action });
                };
                if (index < line.Buttons.Children.Count) line.Buttons.Children.RemoveAt(index);
                line.Buttons.Children.Insert(index, button);
            }
            button.IsEnabled = item.Flag("enabled");
            ++index;
        }
        while (line.Buttons.Children.Count > index) line.Buttons.Children.RemoveAt(index);
    }

    private async void RevealTransfer(string path)
    {
        try
        {
            string result = await window.ShellFile("reveal", path, CancellationToken.None);
            if (result.StartsWith("files.", StringComparison.Ordinal)) Issue(result);
        }
        catch { Issue("files.localRead"); }
    }

    private async void ShowIssues(JsonElement data, string text)
    {
        if (host.Closing) return;
        var dialog = new WindowDialog
        {
            Title = data.Str("title"),
            CloseButtonText = data.Str("close"), PrimaryButtonText = data.Str("copy"), DefaultButton = ContentDialogButton.Close,
            Content = new ScrollViewer
            {
                MaxHeight = Math.Max(100, ActualHeight * 0.6), IsTabStop = false, HorizontalScrollMode = ScrollMode.Disabled,
                Content = new TextBlock { Text = text, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true }
            }
        };
        if (await window.ShowDialog(dialog) != ContentDialogResult.Primary) return;
        try { CopyText(text); }
        catch (Exception) { window.Report("copy", "clipboard"); }
    }
}
