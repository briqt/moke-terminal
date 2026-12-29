// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.Windows.Storage.Pickers;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private int reportsRequest;

    private async void CheckCrashNotice()
    {
        await App.Diagnostics;
        if (host.Closing) return;
        host.Send("crashNotice", complete: result =>
        {
            string id = result.Field("data").Str("reportId");
            if (id.Length == 0 || (settings && ReferenceEquals(options.Content, about))) return;
            Notify(NoticeKind.Offer, "crash", Strings.CrashDetected, close: () => Withdraw("crash"),
                actions: (Strings.ViewReport, () => Settings(about, id)));
        });
    }

    private void LoadReports(string? selected)
    {
        var list = reports!;
        int request = ++reportsRequest;
        list.Children.Clear();
        void Loaded(JsonElement result)
        {
            if (request != reportsRequest || !settings || !ReferenceEquals(options.Content, about)) return;
            if (result.Field("data").Field("reports") is not { ValueKind: JsonValueKind.Array } entries)
            {
                list.Children.Add(Bar(Strings.ReadReportsError, false, (Strings.Retry, () => LoadReports(selected))));
                return;
            }
            if (entries.GetArrayLength() == 0)
                list.Children.Add(new TextBlock { Text = Strings.NoReports, Style = StyleFor("PreferenceNote") });
            foreach (var entry in entries.EnumerateArray())
            {
                var id = entry.Str("id");
                var report = entry.Field("report");
                var body = new StackPanel { Spacing = 12 };
                var panel = new Expander
                {
                    HorizontalAlignment = HorizontalAlignment.Stretch,
                    HorizontalContentAlignment = HorizontalAlignment.Stretch, Content = body
                };
                if (report.ValueKind == JsonValueKind.Object)
                {
                    string time = report.Str("createdAt");
                    if (DateTimeOffset.TryParse(time, out var when)) time = when.LocalDateTime.ToString("G");
                    panel.Header = $"{time}   ·   {report.Str("appVersion")}   ·   {report.Str("abi")}";
                    using var output = new MemoryStream();
                    using (var writer = new Utf8JsonWriter(output, new() { Indented = true })) report.WriteTo(writer);
                    string text = Encoding.UTF8.GetString(output.ToArray());
                    body.Children.Add(new TextBlock { Text = text, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true });
                    body.Children.Add(ReportActions(id, text));
                }
                else
                {
                    panel.Header = Strings.ReadReportsError;
                    body.Children.Add(DeleteReportButton(id));
                }
                AutomationProperties.SetAutomationId(panel, "CrashReport");
                list.Children.Add(panel);
                if (id == selected)
                {
                    panel.IsExpanded = true;
                    panel.StartBringIntoView();
                }
            }
        }
        if (!host.Send("crashes", complete: Loaded)) Loaded(default);
    }

    [LibraryImport("moke_win.dll")]
    private static unsafe partial int moke_copy_report(nint window, byte* data, nuint size);

    private unsafe bool CopyReport(string text)
    {
        byte[] data = Encoding.UTF8.GetBytes(text);
        fixed (byte* p = data) return moke_copy_report(hwnd, p, (nuint)data.Length) == 0;
    }

    private StackPanel ReportActions(string id, string text)
    {
        var actions = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
        var issue = ReportIssue();
        void Fail(string code) => Report("report", code, inPlace: message => ShowIssue(issue, message));
        var copy = new Button { Content = Strings.Copy };
        var save = new Button { Content = Strings.Save };
        copy.Click += async (_, _) =>
        {
            copy.Content = Strings.Copy;
            copy.IsEnabled = false;
            ShowIssue(issue, "");
            try
            {
                if (await Task.Run(() => CopyReport(text))) copy.Content = Strings.ReportCopied;
                else Fail("clipboard");
            }
            catch (Exception) { Fail("clipboard"); }
            finally { copy.IsEnabled = true; }
        };
        save.Click += async (_, _) =>
        {
            save.Content = Strings.Save;
            save.IsEnabled = false;
            ShowIssue(issue, "");
            try
            {
                var picker = new FileSavePicker(AppWindow.Id)
                {
                    SuggestedFileName = $"moke-crash-{id}",
                    DefaultFileExtension = ".json"
                };
                picker.FileTypeChoices.Add("JSON", new List<string> { ".json" });
                if (await picker.PickSaveFileAsync() is { } file)
                {
                    await System.IO.File.WriteAllTextAsync(file.Path, text);
                    save.Content = Strings.ReportSaved;
                }
            }
            catch (Exception) { Fail("write"); }
            finally { save.IsEnabled = true; }
        };
        actions.Children.Add(copy);
        actions.Children.Add(save);
        actions.Children.Add(DeleteReportButton(id));
        actions.Children.Add(issue);
        return actions;
    }

    private static TextBlock ReportIssue()
    {
        var text = new TextBlock { Style = StyleFor("Subtle"), Visibility = Visibility.Collapsed };
        AutomationProperties.SetLiveSetting(text, AutomationLiveSetting.Assertive);
        return text;
    }

    private static void ShowIssue(TextBlock issue, string message)
    {
        issue.Text = message;
        issue.Visibility = message.Length == 0 ? Visibility.Collapsed : Visibility.Visible;
        if (message.Length != 0) (FrameworkElementAutomationPeer.FromElement(issue) ??
            FrameworkElementAutomationPeer.CreatePeerForElement(issue))?.RaiseAutomationEvent(AutomationEvents.LiveRegionChanged);
    }

    private FrameworkElement DeleteReportButton(string id)
    {
        var confirm = new Button { Content = Strings.Delete };
        var cancel = new Button { Content = Strings.Cancel };
        var buttons = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
        buttons.Children.Add(confirm);
        buttons.Children.Add(cancel);
        var content = new StackPanel { Spacing = 12 };
        content.Children.Add(new TextBlock { Text = Strings.DeleteReport, Style = StyleFor("BodyStrongTextBlockStyle") });
        content.Children.Add(new TextBlock { Text = Strings.CannotUndo, TextWrapping = TextWrapping.Wrap });
        content.Children.Add(buttons);
        var flyout = new Flyout { Content = content };
        var delete = new Button { Content = Strings.Delete, Flyout = flyout };
        var issue = ReportIssue();
        AutomationProperties.SetAutomationId(delete, "DeleteReport");
        AutomationProperties.SetAutomationId(confirm, "ConfirmDeleteReport");
        cancel.Click += (_, _) => flyout.Hide();
        confirm.Click += (_, _) =>
        {
            flyout.Hide();
            delete.IsEnabled = false;
            void Deleted(JsonElement result)
            {
                delete.IsEnabled = true;
                if (!result.Ok() && result.Str("code") != "missing")
                    // An unaccepted request changed nothing either.
                    Report("report", result.Str("code") is { Length: > 0 } code && code is not "busy" ? "delete" : "",
                        inPlace: message => ShowIssue(issue, message));
                else if (settings && ReferenceEquals(options.Content, about)) LoadReports(null);
            }
            if (!host.Send("deleteCrash", args: new() { ["reportId"] = id }, complete: Deleted))
                Deleted(default);
        };
        return new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8, Children = { delete, issue } };
    }
}
