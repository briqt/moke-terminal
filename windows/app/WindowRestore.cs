// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private bool endingSession;
    private SessionRow? restoredSelection;
    private readonly List<SessionRow> restoredSiblings = [];
    private List<SessionRow>? initialPanes;

    // Launch only the rows requested by the restore plan. In a split
    // window bind all visible panels before the first restart so a shell
    // can read its own grid immediately.
    private void StartRestoredPanes()
    {
        if (!themed || !CanArrange || initialPanes is not { } pending ||
            restoredSelection is not { } selected || tabs.Get(selected.Id) == null) return;
        if (current == null && !Switch(selected, opening: true)) return;
        restoredSelection = null;
        initialPanes = null;
        foreach (var row in pending)
        {
            if (!Alive(row)) continue;
            if (row.Remote is { Deferred: true }) StartConnection(row);
            else if (row.Remote == null) host.Send("restart", row.Id, complete: result => LaunchResult(row, result));
        }
        FocusTerminal();
    }

    private void EndingSession(bool ending)
    {
        endingSession = ending;
        Native.moke_session_ending(ending ? 1 : 0);
    }

    private void LoadWindow()
    {
        void Loaded(JsonElement result)
        {
            if (host.Closing) return;
            var data = result.Field("data");
            if (result.Ok() && data.Field("tabs") is { ValueKind: JsonValueKind.Array } tabs)
            {
                int activeIndex = data.Int("active");
                if (Splits && activeIndex >= 0 && activeIndex < tabs.GetArrayLength()) initialPanes = [];
                var launches = new List<SessionRow>();
                foreach (var entry in tabs.EnumerateArray()) Attempt(() =>
                {
                    var reference = entry.Field("host");
                    RemoteHost? remote = null;
                    if (reference.ValueKind == JsonValueKind.Object)
                    {
                        remote = RemoteHost.Read(reference) ?? new RemoteHost(reference.Str("id"), "",
                            Strings.UnavailableHost, "", "", 0, "", 0) { Source = reference.Str("source") };
                    }
                    var row = InsertRow(remote, entry.Number("view"));
                    if (sessions.Count - 1 == activeIndex) restoredSelection = row;
                    if (entry.Flag("manual")) return;
                    if (initialPanes != null)
                    {
                        row.Remote?.Defer();
                        if (entry.Flag("start")) initialPanes.Add(row);
                        return;
                    }
                    if (row.Remote != null)
                    {
                        row.Remote.Defer();
                        if (entry.Flag("start") && restoredSelection != row) restoredSiblings.Add(row);
                    }
                    else if (entry.Flag("start")) launches.Add(row);
                });
                foreach (var row in launches)
                    host.Send("restart", row.Id, complete: result => LaunchResult(row, result));
            }
            else Report("layout", result.Str("code") is "" or "busy" or "closed" or "cancelled" ? "" : "read");
            RefreshShells();
            bool maximize = maximized;
            Activate();
            if (maximize) Native.ShowWindow(hwnd, 3); // SW_MAXIMIZE
        }
        if (!host.Send("restoreWindow", complete: Loaded)) Loaded(default);
    }
}
