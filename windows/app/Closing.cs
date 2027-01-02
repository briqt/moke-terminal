// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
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

    private void SetupClosing()
    {
        Confirm.Content = Strings.Close;
        Cancel.Content = Strings.Cancel;
        Confirm.Click += (_, _) => CommitClose();
        Cancel.Click += (_, _) => CancelClose();
        undoDeadline.Tick += (_, _) => UpdateUndo();
    }

    // What closing them ends, in the words of every desktop app. Empty if nothing is lost.
    private string CloseNote(IEnumerable<SessionRow> closing, string? key = null, JsonElement answer = default)
    {
        var hosts = new JsonArray();
        foreach (var row in closing)
            if (row.Remote is { } remote)
                hosts.Add((JsonNode)new JsonObject
                {
                    ["name"] = remote.Target.GroupLabel(groupNames), ["stage"] = remote.Pending ? "selecting" : remote.Stage,
                    ["destination"] = row.State.Str("destination"), ["moshWait"] = row.State.Str("moshWait")
                });
        var question = new JsonObject { ["hosts"] = hosts };
        // No answer is told apart from no question.
        if (key != null) question[key] = answer.ValueKind == JsonValueKind.Undefined ? null : JsonNode.Parse(answer.GetRawText());
        return Strings.CloseNote(question);
    }

    internal void RequestClose(SessionRow? row, bool forceCheck = false)
    {
        if (host.Phase != ClosePhase.Ready || row?.Hidden == true) return;
        if (row == null && DeferHostLeave(() => RequestClose(null, forceCheck))) return;
        if (current == null) { if (restartRequested) PrepareUpdate(); else host.Shutdown(); return; }
        // The question is in the window itself, below any dialog.
        CancelSeparator();
        updatePanel?.Hide();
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
                    Report("disconnect", result.Str("code") is { Length: > 0 } code ? code : "stale", row);
                    return;
                }
                disconnect = proof;
                message = CloseNote([row], "check", data);
                if (!proof.Ask || message == "")
                {
                    CommitClose(requireUndo: !confirmClose && remote.Stage != "disconnected");
                    return;
                }
            }
            else if (row != null)
            {
                bool lastVisible = sessions.Count(s => !s.Hidden) == 1;
                message = CloseNote([row], row.Remote == null ? "local" : null, data);
                if ((!forceCheck && !lastVisible && !ask.IsOn) || message == "")
                {
                    CommitClose(requireUndo: !forceCheck && !lastVisible);
                    return;
                }
            }
            else
            {
                message = CloseNote(sessions.Where(s => !s.Hidden), "local", result.Ok() ? data : default);
                if (message == "") { CommitClose(); return; }
            }
            host.Phase = ClosePhase.Confirming;
            Confirm.Content = disconnect != null ? Strings.Disconnect : Strings.Close;
            Question.Text = disconnect != null ? Strings.ConfirmDisconnect :
                row == null ? Strings.ConfirmWindow : Strings.ConfirmSession;
            Consequence.Text = message;
            AutomationProperties.SetHelpText(Confirm, Question.Text + " " + message);
            view.RefusePaste();
            view.SetFocus(false);
            Shield.Visibility = Visibility.Visible;
            Shield.UpdateLayout();
            Cancel.Focus(FocusState.Keyboard);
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
            if (CloseNote([row]) == "") CommitClose();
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
        restartRequested = false;
        Shield.Visibility = Visibility.Collapsed;
        host.Phase = ClosePhase.Ready;
        closeTarget = null;
        disconnect = null;
        RestorePageFocus();
    }

    internal void RestorePageFocus()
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
            if (restartRequested) PrepareUpdate();
            else host.Shutdown();
            return;
        }
        // A different session can exit between foreground inspection and close.
        var proof = disconnect;
        disconnect = null;
        if (proof != null && (row.Remote?.Attempt != proof.Attempt || row.Remote.Pending || row.Remote.Command != 0))
        {
            CancelClose();
            Report("disconnect", "stale", row);
            return;
        }
        var args = proof?.Arguments(requireUndo) ?? new JsonObject { ["requireUndo"] = requireUndo };
        args["folded"] = FoldedHosts();
        if (!host.Send("close", row.Id, args, result =>
        {
            if (host.Phase != ClosePhase.Removing || closeTarget != row) return;
            host.Phase = ClosePhase.Ready;
            closeTarget = null;
            if (result.Ok())
            {
                bool other = current != row;
                Remove(row, result.Field("data").Flag("undo"), result.Field("data"));
                if (Splits && other && CanArrange) { ReconcilePanes(); FocusTerminal(); }
            }
            else if (requireUndo && result.Str("code") == "last") RequestClose(row, true);
            else
            {
                Report(proof != null ? "disconnect" : "close", result.Str("code"), row);
                RestorePageFocus();
            }
        })) CancelClose();
    }

    private JsonArray FoldedHosts() => new([.. folded.Select(id => (JsonNode)JsonValue.Create(id)!)]);

    private void Remove(SessionRow row, bool canUndo, JsonElement change = default)
    {
        if (!sessions.Contains(row)) return;
        ulong next = row.Hidden ? 0 : tabs.Neighbor(sessions.Where(r => !r.Hidden)
            .Select(r => (r.Id, r.GroupId, folded.Contains(SectionOf(r)))), row.Id, change);
        bool cancelled = closeTarget == row;
        if (cancelled)
        {
            disconnect = null;
            Shield.Visibility = Visibility.Collapsed;
            host.Phase = ClosePhase.Ready;
            closeTarget = null;
        }
        if (waitingForPane?.Row == row) waitingForPane = null;
        if (revealing?.Row == row) revealing = null;
        bool activeRow = row == current;
        row.Hidden = true;
        row.Visibility = Visibility.Collapsed;
        if (canUndo) undo.Add((row, Environment.TickCount64 + 5000));
        else
        {
            undo.RemoveAll(x => x.Row == row);
            Forget(row);
        }
        if (!activeRow && (canUndo && !Splits || cancelled)) RestorePageFocus();
        if (activeRow || current == null)
        {
            current = sessions.Find(r => r.Id == next && !r.Hidden) ?? sessions.Find(r => !r.Hidden);
            if (WindowLayout.CloseOnExit(current == null, settings, browsing, editingHost)) { host.Shutdown(); return; }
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
            // The worker can already have reopened this tab. Only its exit
            // event retires the row, even if the UI timer happens to fire first.
            undo.Remove(entry);
        SideUndo.Children.Clear();
        if (undo.Count == 0) { Withdraw("undo"); return; }
        var row = undo[^1].Row;
        string text = Strings.Closed(row.Caption);
        // Without the sidebar its line goes over the terminal, for the same time.
        if (compact) Notify(NoticeKind.Undo, "undo", text, actions: (Strings.Undo, () => Undo(row)));
        else
        {
            Withdraw("undo");
            SideUndo.Children.Add(Bar(text, true, (Strings.Undo, () => Undo(row))));
        }
        if (restoring != null) return;
        undoDeadline.Interval = TimeSpan.FromMilliseconds(Math.Max(1, undo[0].Until - now));
        undoDeadline.Start();
    }

    private void Reopened(SessionRow row)
    {
        if (!row.Hidden) return;
        undo.RemoveAll(t => t.Row == row);
        row.Hidden = false;
        row.Visibility = Visibility.Visible;
        current ??= row;
        UpdateUndo();
        UpdateHeader();
    }

    private void Undo(SessionRow row)
    {
        if (restoring != null || host.Phase != ClosePhase.Ready) return;
        long origin = navigationEpoch;
        restoring = row;
        if (!host.Send("undo", row.Id, complete: result =>
        {
            restoring = null;
            if (result.Ok() && sessions.Contains(row))
            {
                if (!settings && !browsing && origin == navigationEpoch)
                {
                    if (Splits && tabs.Get(row.Id) == null) waitingForPane = (row, navigationEpoch);
                    else Switch(row);
                }
            }
            else if (row.Hidden)
            {
                if (result.Str("code") == "expired") undo.RemoveAll(t => t.Row == row);
                Report("undo", result.Str("code"));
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

    // With `again` the command was to create the session.
    internal void LaunchResult(SessionRow row, JsonElement result, bool duplicate = false, Action? again = null)
    {
        if (result.Ok() || !Alive(row)) return;
        var code = result.Str("code");
        void Settle()
        {
            if (host.Closing || !Alive(row)) return;
            // A session which failed to start says so itself, but a refused
            // command changes no session.
            string place = duplicate ? "duplicate" : "launch";
            if (again == null || row.State.ValueKind != JsonValueKind.Undefined)
            {
                Report(place, code, inPlace: _ => { }, attached: row.State.Str("phase") == "failed");
                return;
            }
            // Nothing was created. The window closes with its last session, so
            // that one stays and offers another try.
            if (sessions.Any(s => s != row && !s.Hidden))
            {
                Remove(row, false);
                Report(place, code, attached: false);
            }
            else Notify(NoticeKind.Session, "session", Strings.Notice(place, code), row, actions: (Strings.Retry, () =>
            {
                again();
                if (current != row) Remove(row, false);
            }));
        }
        // Allow queued state to arrive first.
        if (row.State.ValueKind == JsonValueKind.Undefined) DispatcherQueue.TryEnqueue(Settle);
        else Settle();
    }
}
