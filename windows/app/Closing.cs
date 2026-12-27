// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using System.Text.Json.Nodes;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private bool closing;
    private SessionRow? closeTarget;
    private readonly DispatcherTimer undoDeadline = new();
    private readonly List<(SessionRow Row, long Until)> undo = [];
    private SessionRow? restoring;
    private readonly DispatcherTimer dismiss = new() { Interval = TimeSpan.FromSeconds(4) };
    private string failureCode = "";
    private string noticeKey = "";

    private void SetupClosing()
    {
        Confirm.Content = Strings.Close;
        Cancel.Content = Strings.Cancel;
        Confirm.Click += (_, _) => CommitClose();
        Cancel.Click += (_, _) => CancelClose();
        dismiss.Tick += (_, _) => { dismiss.Stop(); Errors.Children.Clear(); };
        undoDeadline.Tick += (_, _) => UpdateUndo();
    }

    private void RequestClose(SessionRow? row, bool forceCheck = false)
    {
        if (host.Closing || closing || row?.Hidden == true) return;
        if (current == null) { Shutdown(); return; }
        closing = true;
        closeTarget = row;
        if (!host.Send("foreground", row?.Id ?? 0, complete: result =>
        {
            if (!closing || closeTarget != row) return;
            var data = result.Field("data");
            string message;
            if (row != null)
            {
                bool lastVisible = sessions.Count(s => !s.Hidden) == 1;
                if ((!forceCheck && !lastVisible && !ask.IsOn) || data.Str("state") == "idle")
                {
                    CommitClose(requireUndo: !forceCheck && !lastVisible);
                    return;
                }
                message = data.Str("state") == "running" && data.Str("program") is { Length: > 0 } program
                    ? Strings.Running(program) : Strings.Unknown;
            }
            else
            {
                int count = data.Int("running");
                bool unknown = !result.Ok() || data.Int("unknown", 1) > 0;
                if (count == 0 && !unknown) { CommitClose(); return; }
                message = count > 0 ? Strings.RunningCount(count) : "";
                if (unknown) message += (count > 0 ? "\n" : "") + Strings.Unknown;
            }
            Question.Text = row == null ? Strings.ConfirmWindow : Strings.ConfirmSession;
            Consequence.Text = message;
            AutomationProperties.SetHelpText(Confirm, Question.Text + " " + message);
            SetFocus(false);
            Shield.Visibility = Visibility.Visible;
            Shield.UpdateLayout();
            Confirm.Focus(FocusState.Programmatic);
        })) CancelClose();
    }

    private void CancelClose()
    {
        Shield.Visibility = Visibility.Collapsed;
        closing = false;
        closeTarget = null;
        if (settings) (ReferenceEquals(options.Content, input) ? inputButton : appearanceButton).Focus(FocusState.Programmatic);
        else FocusTerminal();
    }

    private void CommitClose(bool requireUndo = false)
    {
        var row = closeTarget;
        Shield.Visibility = Visibility.Collapsed;
        if (row == null)
        {
            Shutdown();
            return;
        }
        // A different session can exit between foreground inspection and close.
        var args = requireUndo ? new JsonObject { ["requireUndo"] = true } : null;
        if (!host.Send("close", row.Id, args, result =>
        {
            if (!closing || closeTarget != row) return;
            closing = false;
            closeTarget = null;
            if (result.Ok()) Remove(row, result.Field("data").Flag("undo"));
            else if (requireUndo && result.Str("code") == "last") RequestClose(row, true);
            else { ShowError(result.Str("code")); FocusTerminal(); }
        })) CancelClose();
    }

    private void Remove(SessionRow row, bool canUndo)
    {
        int index = sessions.IndexOf(row);
        if (index < 0) return;
        if (closeTarget == row) CancelClose();
        bool activeRow = row == current;
        row.Visibility = Visibility.Collapsed;
        if (canUndo) undo.Add((row, Environment.TickCount64 + 5000));
        else
        {
            undo.RemoveAll(x => x.Row == row);
            Forget(row);
        }
        if (!activeRow && !settings && !modal) FocusTerminal();
        if (activeRow || current == null)
        {
            current = sessions.Skip(index).FirstOrDefault(r => !r.Hidden) ?? sessions.LastOrDefault(r => !r.Hidden);
            if (current == null) { Shutdown(); return; }
            if (!settings) Switch(current);
        }
        UpdateHeader();
        UpdateUndo();
    }

    private void Forget(SessionRow row)
    {
        sessions.Remove(row);
        Rows.Children.Remove(row);
    }

    private void UpdateUndo()
    {
        undoDeadline.Stop();
        long now = Environment.TickCount64;
        foreach (var entry in undo.Where(t => t.Until <= now && t.Row != restoring).ToArray())
        {
            undo.Remove(entry);
            Forget(entry.Row);
        }
        SideUndo.Children.Clear();
        PaneUndo.Children.Clear();
        if (undo.Count == 0) return;
        var row = undo[^1].Row;
        var parent = compact ? PaneUndo : SideUndo;
        parent.Children.Add(Bar(Strings.Closed(row.Caption), true, (Strings.Undo, () => Undo(row))));
        if (restoring != null) return;
        undoDeadline.Interval = TimeSpan.FromMilliseconds(Math.Max(1, undo[0].Until - now));
        undoDeadline.Start();
    }

    private void Undo(SessionRow row)
    {
        if (restoring != null || closing || host.Closing) return;
        restoring = row;
        if (!host.Send("undo", row.Id, complete: result =>
        {
            restoring = null;
            if (result.Ok() && sessions.Contains(row))
            {
                undo.RemoveAll(t => t.Row == row);
                row.Visibility = Visibility.Visible;
                Switch(row);
            }
            else if (!result.Ok()) ShowError(result.Str("code"));
            UpdateUndo();
        })) restoring = null;
    }

    // Launch failures have an actionable, persistent notice on the affected view.
    private void LaunchResult(SessionRow row, JsonElement result)
    {
        if (result.Ok() || row.Hidden || !sessions.Contains(row)) return;
        var code = result.Str("code");
        if (code is not ("start" or "missing" or "denied" or "blocked")) ShowError(code);
    }

    private void UpdateNotice()
    {
        var row = current;
        string phase = row?.State.Str("phase") ?? "";
        var key = settings || row == null ? "" : $"{row.Id}/{phase}/{row.Fallback}";
        if (key == noticeKey) return;
        noticeKey = key;
        Notices.Children.Clear();
        if (settings || row == null) return;
        string name = row.State.Str("name");
        void Restart(bool clean)
        {
            if (current != row || host.Closing) return;
            FocusTerminal();
            host.Send("restart", row.Id, new() { ["clean"] = clean }, result => LaunchResult(row, result));
        }
        if (phase == "failed")
        {
            var reason = row.State.Str("reason");
            Notices.Children.Add(Bar(Strings.Failed(name, reason), false, (Strings.Retry, () => Restart(false)),
                (Strings.Details, () =>
                {
                    string code = row.State.Field("detailCode").ToString();
                    ShowError("details", code.Length > 0 ? Strings.ErrorNumber(code) : Strings.Help(reason));
                })));
        }
        else if (phase == "ended")
        {
            var bar = row.State.Flag("clean")
                ? Bar(Strings.Ended(name), false, (Strings.Restart, () => Restart(false)), (Strings.Clean, () => Restart(true)))
                : Bar(Strings.Ended(name), false, (Strings.Restart, () => Restart(false)));
            Notices.Children.Add(bar);
        }
        else if (row.Fallback is { } text)
            Notices.Children.Add(Bar(text, false, (Strings.ChangeDefault, () => Settings(true)),
                (Strings.Close, () => { row.Fallback = null; UpdateNotice(); FocusTerminal(); })));
    }

    private void ShowError(string code) => ShowError(code, Strings.Error(code));

    private void ShowError(string code, string message)
    {
        failureCode = code;
        Errors.Children.Clear();
        Errors.Children.Add(Bar(message, false, (Strings.Close, () => { Errors.Children.Clear(); FocusTerminal(); })));
        dismiss.Stop();
        if (code is "no_text" or "clipboard" or "busy" or "changed" or "too_large" or "expired") dismiss.Start();
    }

    private static Grid Bar(string message, bool small, params (string Label, Action Run)[] actions)
    {
        var grid = new Grid
        {
            Style = StyleFor(small ? "UndoStyle" : "BarStyle"),
            ColumnSpacing = 6
        };
        grid.ColumnDefinitions.Add(new ColumnDefinition());
        var text = new TextBlock
        {
            Text = message, FontSize = small ? 12 : 14, VerticalAlignment = VerticalAlignment.Center,
            TextWrapping = small ? TextWrapping.NoWrap : TextWrapping.Wrap, TextTrimming = TextTrimming.CharacterEllipsis
        };
        AutomationProperties.SetLiveSetting(text, AutomationLiveSetting.Assertive);
        text.Loaded += (_, _) =>
        {
            var peer = FrameworkElementAutomationPeer.FromElement(text) ?? FrameworkElementAutomationPeer.CreatePeerForElement(text);
            peer?.RaiseAutomationEvent(AutomationEvents.LiveRegionChanged);
        };
        ToolTipService.SetToolTip(text, message);
        grid.Children.Add(text);
        foreach (var (label, run) in actions)
        {
            bool close = label == Strings.Close;
            var action = new Button { Content = label, MinWidth = 0, MinHeight = 26, Padding = new Thickness(8, 3, 8, 3) };
            if (small || close) action.Style = StyleFor("Quiet");
            if (close)
            {
                action.Content = new FontIcon { Glyph = "\uE711", FontSize = 11 };
                Describe(action, label);
            }
            action.Click += (_, _) => run();
            Grid.SetColumn(action, grid.ColumnDefinitions.Count);
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            grid.Children.Add(action);
        }
        return grid;
    }
}
