// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    // The title names the host of the session in front. Name what failed
    // when it is the hop before it, or when there is no such session.
    internal string LoginError(Connection login, bool jump, bool titled = true)
    {
        if (login.Target.RouteNetwork.Length != 0 && IsNetworkError(login.Error))
            return Strings.NetworkError(login.Error, NetworkName(login.Target.RouteNetwork));
        string message = Strings.HostError(login.Error);
        if (login.Target is { Config: true, Jump: null } || login.Target.Address == "" || login.Error is "" or "cancelled") return message;
        bool via = login.Target.Jump != null &&
            (jump || login.Error is "jumpKeyMissing" or "jumpUnsupported" or "jumpChain" or "jumpCycle");
        if (titled && !via) return message;
        return Strings.Concerning(HopName(login.Target, via), message);
    }

    private static string HopName(RemoteHost target, bool jump) =>
        (jump && target.Jump != null ? Strings.JumpHost + " " : "") + target.Destination(jump);

    internal bool StartConnection(SessionRow row, JsonObject? open = null, string? alternative = null)
    {
        long origin = navigationEpoch;
        var edit = open == null && alternative == null ? row.Remote?.EditedHost : null;
        if (edit is { RouteNetwork.Length: > 0 } && !networkReady)
        {
            EnsureNetwork(ok =>
            {
                if (ok && origin == navigationEpoch && Alive(row) && row.Remote?.EditedHost == edit &&
                    host.Phase == ClosePhase.Ready) StartConnection(row);
            });
            return true;
        }
        // Restored tabs start on selection and do not pass through Open.
        if (!networkReady && row.Remote is { Deferred: true, Target.RouteNetwork.Length: > 0 } restored)
        {
            EnsureNetwork(ok =>
            {
                if (ok && origin == navigationEpoch && current != null && tabs.First(current.Id) == tabs.First(row.Id) && Alive(row) &&
                    host.Phase == ClosePhase.Ready && restored.Deferred && restored.Command == 0)
                    StartConnection(row);
            });
            return true;
        }
        var args = alternative == null ? open : new JsonObject
        {
            [alternative == "shell" ? "useShell" : "useSsh"] = true, ["attempt"] = row.Remote!.Attempt
        };
        if (edit != null) args = new JsonObject { ["host"] = edit.Reference(), ["attempt"] = row.Remote!.Attempt };
        if (!host.SendTracked(open == null ? "restart" : "open", row.Id, args, result =>
        {
            var login = row.Remote!;
            if (!networkReady && current == row && sessions.Contains(row) && login.AwaitNetwork(result))
            {
                UpdateHeader();
                EnsureNetwork(ok =>
                {
                    if (!sessions.Contains(row) || login.Command != 0 || ok && current == row && StartConnection(row)) return;
                    login.Complete(result);
                    row.RefreshState();
                    UpdateHeader();
                });
                return;
            }
            login.Complete(result);
            if (open?["split"] != null && RejectedSplit(row, result)) return;
            if (open != null && login.Target.Tmux && result.Ok() &&
                result.Field("data").Number("view") is var actual && actual != 0 && actual != row.Id)
            {
                var prior = sessions.Find(s => s.Id == actual);
                if (origin == navigationEpoch && !offTerminal && (current == row || open["split"] != null) &&
                    prior?.Remote?.Reopens(login.Target, confirmed: true) == true)
                {
                    if (Switch(prior) && prior.Remote is { Stage: "disconnected", Command: 0 })
                        StartConnection(prior);
                }
                Remove(row, false);
                return;
            }
            if (!sessions.Contains(row))
            {
                // A rejected open may retire its provisional view before the error arrives.
                if (open != null && login.Attempt == 0 && result.Str("status") == "error")
                    Report("login", result.Str("code"), row, LoginError(login, false, titled: false));
                return;
            }
            if (open != null && !result.Ok() && login.Attempt == 0 && login.Target.Lookup == null)
            {
                // A failed snapshot may replace an earlier starting snapshot in the poll queue.
                string code = result.Str("code");
                DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, () =>
                {
                    if (host.Closing || login.Attempt != 0 || login.Command != 0) return;
                    if (sessions.Contains(row)) Remove(row, false);
                    Report("login", code, row, LoginError(login, false, titled: false));
                });
                return;
            }
            if (login is { Attempt: 0, Target.Lookup: not null } && !result.Ok() && current == row)
            {
                // Another default may have been chosen while this one was looked up.
                if (login.Error == "missing" && login.Target.Lookup == defaultId)
                {
                    // Keep one session open so that removing this one leaves the window alone.
                    Open(defaultGone: true);
                    if (current != row)
                    {
                        host.Send("close", row.Id, new() { ["folded"] = FoldedHosts() }, result =>
                        {
                            if (result.Ok()) Remove(row, false, result.Field("data"));
                        });
                        return;
                    }
                }
            }
            row.RefreshState();
            UpdateHeader();
            if (row.CloseAfterLogin)
            {
                row.CloseAfterLogin = false;
                RequestClose(row);
            }
        }, out var id)) return false;
        row.Remote!.Begin(id, edit);
        row.RefreshState();
        UpdateHeader();
        return true;
    }

    internal bool CancelConnection(SessionRow row)
    {
        if (row.Remote is not { Command: not 0, Cancelling: false } login) return false;
        Owner(row.Id)?.ClearPassword(row);
        if (!host.Cancel(login.Command)) return false;
        login.Cancel();
        row.RefreshState();
        UpdateHeader();
        return true;
    }
}
