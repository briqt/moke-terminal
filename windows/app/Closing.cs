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
    private SessionRow? closeTarget;
    private RemoteClose? disconnect;
    private long inspection;
    private readonly DispatcherTimer undoDeadline = new();
    private readonly List<(SessionRow Row, long Until)> undo = [];
    private SessionRow? restoring;
    private readonly DispatcherTimer dismiss = new() { Interval = TimeSpan.FromSeconds(4) };
    private readonly Dictionary<string, Grid> alerts = new();
    private (ulong View, string Phase, string? Fallback, string Reason, bool Clean, string Name, string Code) noticeKey;

    private void SetupClosing()
    {
        Confirm.Content = Strings.Close;
        Cancel.Content = Strings.Cancel;
        Confirm.Click += (_, _) => CommitClose();
        Cancel.Click += (_, _) => CancelClose();
        dismiss.Tick += (_, _) => { dismiss.Stop(); ClearError("temporary"); };
        undoDeadline.Tick += (_, _) => UpdateUndo();
    }

    private void RequestClose(SessionRow? row, bool forceCheck = false)
    {
        if (host.Phase != ClosePhase.Ready || row?.Hidden == true) return;
        if (current == null) { host.Shutdown(); return; }
        if (row?.Remote is { Command: not 0 } connection)
        {
            // Its result may already be queued. Close that row when it settles.
            row.CloseAfterLogin = true;
            if (!connection.Cancelling) CancelConnection(row);
            return;
        }
        disconnect = null;
        var remote = checkDisconnect && row?.Remote is { Target.Tmux: true, Pending: false } candidate ? candidate : null;
        ulong attempt = remote?.Attempt ?? 0;
        bool confirmClose = forceCheck || ask.IsOn || sessions.Count(s => !s.Hidden) == 1;
        host.Phase = ClosePhase.Checking;
        closeTarget = row;
        long ticket = ++inspection;
        void Inspected(JsonElement result)
        {
            if (host.Phase != ClosePhase.Checking || inspection != ticket || closeTarget != row) return;
            var data = result.Field("data");
            string message;
            if (remote != null && row != null)
            {
                if (!result.Ok() || remote.Attempt != attempt || remote.Command != 0 || remote.Pending ||
                    RemoteClose.Read(data, attempt) is not { } proof)
                {
                    CancelClose();
                    ShowError("remoteClose", Strings.StaleSessions);
                    return;
                }
                disconnect = proof;
                if (!proof.Ask)
                {
                    CommitClose(requireUndo: !confirmClose && remote.Stage != "disconnected");
                    return;
                }
                message = Strings.DisconnectNote(remote.Target.GroupLabel(groupNames), proof.Name, proof.Unknown);
            }
            else if (row != null)
            {
                bool lastVisible = sessions.Count(s => !s.Hidden) == 1;
                if ((!forceCheck && !lastVisible && !ask.IsOn) || data.Str("state") == "idle")
                {
                    CommitClose(requireUndo: !forceCheck && !lastVisible);
                    return;
                }
                message = row.Remote is { } direct ? Strings.DisconnectEnds([direct.Target.GroupLabel(groupNames)]) :
                    data.Str("state") == "running" && data.Str("program") is { Length: > 0 } program
                        ? Strings.Running(program) : Strings.Unknown;
            }
            else
            {
                int count = data.Int("running");
                bool unknown = !result.Ok() || data.Int("unknown", 1) > 0;
                var remotes = sessions.Where(s => !s.Hidden && s.Remote?.Stage == "ready")
                    .ToLookup(s => s.Remote!.Persists, s => s.Remote!.Target.GroupLabel(groupNames));
                string[] ends = [.. remotes[false].Distinct()], keeps = [.. remotes[true].Distinct()];
                if (count == 0 && !unknown && ends.Length + keeps.Length == 0) { CommitClose(); return; }
                List<string> notes = [];
                if (count > 0) notes.Add(Strings.RunningCount(count));
                if (unknown) notes.Add(Strings.Unknown);
                if (ends.Length > 0) notes.Add(Strings.DisconnectEnds(ends));
                if (keeps.Length > 0) notes.Add(Strings.DisconnectKeeps(keeps));
                message = string.Join("\n", notes);
            }
            host.Phase = ClosePhase.Confirming;
            Confirm.Content = disconnect != null ? Strings.Disconnect : Strings.Close;
            Question.Text = disconnect != null ? Strings.ConfirmDisconnect :
                row == null ? Strings.ConfirmWindow : Strings.ConfirmSession;
            Consequence.Text = message;
            AutomationProperties.SetHelpText(Confirm, Question.Text + " " + message);
            SetFocus(false);
            Shield.Visibility = Visibility.Visible;
            Shield.UpdateLayout();
            Confirm.Focus(FocusState.Programmatic);
        }
        if (remote != null && row != null)
        {
            if (!host.Send("remoteCloseCheck", row.Id, new()
            {
                ["attempt"] = attempt, ["confirmClose"] = confirmClose
            }, Inspected))
                CancelClose();
            else _ = LimitInspection();
        }
        else if (row?.Remote != null)
        {
            // A direct connection has no local foreground process to inspect.
            if (row.Remote.Pending || row.Remote.Stage == "disconnected") CommitClose();
            else Inspected(default);
        }
        else if (!host.Send("foreground", row?.Id ?? 0, complete: Inspected))
            Inspected(default);
        else
            _ = LimitInspection();

        async Task LimitInspection()
        {
            // A lost reply cannot certify an idle window. Ask before ending its programs.
            await Task.Delay(1500);
            Inspected(default);
        }
    }

    private void CancelClose()
    {
        if (host.Closing) return;
        Shield.Visibility = Visibility.Collapsed;
        host.Phase = ClosePhase.Ready;
        closeTarget = null;
        disconnect = null;
        RestorePageFocus();
    }

    private void RestorePageFocus()
    {
        if (host.Closing || modal) return;
        if (settings) CurrentSettingsButton.Focus(FocusState.Programmatic);
        else if (browsing) FocusHosts();
        else if (current is { } row) Switch(row);
        else Add.Focus(FocusState.Programmatic);
    }

    private void CommitClose(bool requireUndo = false)
    {
        if (host.Phase is not (ClosePhase.Checking or ClosePhase.Confirming)) return;
        host.Phase = ClosePhase.Removing;
        var row = closeTarget;
        Shield.Visibility = Visibility.Collapsed;
        if (row == null)
        {
            host.Shutdown();
            return;
        }
        // A different session can exit between foreground inspection and close.
        var proof = disconnect;
        disconnect = null;
        if (proof != null && (row.Remote?.Attempt != proof.Attempt || row.Remote.Pending || row.Remote.Command != 0))
        {
            CancelClose();
            ShowError("remoteClose", Strings.StaleSessions);
            return;
        }
        var args = proof?.Arguments(requireUndo) ?? (requireUndo ? new JsonObject { ["requireUndo"] = true } : null);
        if (!host.Send("close", row.Id, args, result =>
        {
            if (host.Phase != ClosePhase.Removing || closeTarget != row) return;
            host.Phase = ClosePhase.Ready;
            closeTarget = null;
            if (result.Ok()) Remove(row, result.Field("data").Flag("undo"));
            else if (requireUndo && result.Str("code") == "last") RequestClose(row, true);
            else
            {
                if (proof != null) ShowError("remoteClose", Strings.ManageError(result.Str("code")));
                else ShowError(result.Str("code"));
                RestorePageFocus();
            }
        })) CancelClose();
    }

    private void Remove(SessionRow row, bool canUndo)
    {
        int index = sessions.IndexOf(row);
        if (index < 0) return;
        bool cancelled = closeTarget == row;
        if (cancelled)
        {
            disconnect = null;
            Shield.Visibility = Visibility.Collapsed;
            host.Phase = ClosePhase.Ready;
            closeTarget = null;
        }
        bool activeRow = row == current;
        row.Hidden = true;
        row.Visibility = Visibility.Collapsed;
        if (canUndo) undo.Add((row, Environment.TickCount64 + 5000));
        else
        {
            undo.RemoveAll(x => x.Row == row);
            Forget(row);
        }
        if (!activeRow && (canUndo || cancelled)) RestorePageFocus();
        if (activeRow || current == null)
        {
            current = sessions.Skip(index).FirstOrDefault(r => !r.Hidden) ?? sessions.LastOrDefault(r => !r.Hidden);
            if (WindowLayout.CloseOnExit(current == null, settings, editingHost)) { host.Shutdown(); return; }
            // Switching to a terminal hides the editor but keeps its draft.
            if (current == null && !settings && !browsing && editingHost) ShowHosts();
            else if (!modal && (!offTerminal || cancelled)) RestorePageFocus();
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
        if (restoring != null || host.Phase != ClosePhase.Ready) return;
        restoring = row;
        if (!host.Send("undo", row.Id, complete: result =>
        {
            restoring = null;
            if (result.Ok() && sessions.Contains(row))
            {
                undo.RemoveAll(t => t.Row == row);
                row.Hidden = false;
                row.Visibility = Visibility.Visible;
                if (settings)
                {
                    current ??= row;
                    UpdateHeader();
                }
                else Switch(row);
            }
            else
            {
                if (result.Str("code") == "expired")
                {
                    undo.RemoveAll(t => t.Row == row);
                    if (sessions.Contains(row) && row.Hidden) Forget(row);
                }
                ShowError(result.Str("code"));
                RestorePageFocus();
            }
            UpdateUndo();
        }))
        {
            restoring = null;
            RestorePageFocus();
            UpdateUndo();
        }
    }

    // Launch failures have an actionable, persistent notice on the affected view.
    private void LaunchResult(SessionRow row, JsonElement result, bool duplicate = false)
    {
        if (result.Ok() || row.Hidden || !sessions.Contains(row)) return;
        var code = result.Str("code");
        if (duplicate && code is ("busy" or "missing") && row.State.ValueKind == JsonValueKind.Undefined)
        {
            // A rejection before creation has no session event. Allow queued state to arrive first.
            DispatcherQueue.TryEnqueue(() =>
            {
                if (host.Closing || !sessions.Contains(row) || row.Hidden ||
                    row.State.ValueKind != JsonValueKind.Undefined) return;
                Remove(row, false);
                ShowError(code);
            });
            return;
        }
        if (code is not ("start" or "missing" or "denied" or "blocked")) ShowError(code);
    }

    private void UpdateNotice()
    {
        var row = current;
        string phase = row?.State.Str("phase") ?? "";
        var key = browsing || row == null || row.Remote != null ? default :
            (row.Id, phase, row.Fallback, row.State.Str("reason"), row.State.Flag("clean"),
                row.State.Str("name"), row.State.Field("detailCode").ToString());
        if (key == noticeKey) return;
        noticeKey = key;
        Notices.Children.Clear();
        if (browsing || row == null || row.Remote != null) return;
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
            if (reason == "manual")
            {
                Notices.Children.Add(Bar(Strings.ManualShell, false, (Strings.Restart, () => Restart(false))));
                return;
            }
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
            Notices.Children.Add(Bar(text, false, (Strings.ChangeDefault, () => Settings(input)),
                (Strings.Close, () => { row.Fallback = null; UpdateNotice(); FocusTerminal(); })));
    }

    private void ShowError(string code) => ShowError(code, Strings.Error(code));

    private void ShowError(string code, string message)
    {
        bool transient = code is "no_text" or "path_quoting" or "clipboard" or "busy" or "changed" or "too_large" or "expired";
        string key = transient ? "temporary" : code;
        ClearError(key);
        var bar = Bar(message, false, (Strings.Close, () =>
        {
            ClearError(key);
            RestorePageFocus();
        }));
        alerts.Add(key, bar);
        Errors.Children.Add(bar);
        if (transient)
        {
            dismiss.Stop();
            dismiss.Start();
        }
    }

    private void ClearError(string key)
    {
        if (alerts.Remove(key, out var bar)) Errors.Children.Remove(bar);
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
