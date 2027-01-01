// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using System.Text.Json.Nodes;

namespace MokeTerminal;

// Presentation of the last accepted snapshot. The native host owns the trees.
internal sealed class TabList
{
    private ulong? revision;
    private Dictionary<ulong, (ulong First, ulong Zoom)> members = [];

    internal void Receive(JsonElement snapshot)
    {
        if (snapshot.Field("revision") is not { ValueKind: JsonValueKind.Number } rev ||
            !rev.TryGetUInt64(out var number) || number <= revision ||
            snapshot.Field("tabs") is not { ValueKind: JsonValueKind.Array } trees) return;
        var answer = Native.Layout(new JsonObject { ["ask"] = "members", ["tabs"] = JsonNode.Parse(trees.GetRawText()) });
        if (answer.Field("tabs") is not { ValueKind: JsonValueKind.Array } tabs) return;
        var next = new Dictionary<ulong, (ulong, ulong)>();
        foreach (var tab in tabs.EnumerateArray())
        {
            var views = tab.Field("views");
            ulong first = views[0].GetUInt64(), zoom = tab.Number("zoom");
            foreach (var view in views.EnumerateArray()) next.Add(view.GetUInt64(), (first, zoom));
        }
        members = next;
        revision = number;
    }

    internal ulong First(ulong view) => members.TryGetValue(view, out var tab) ? tab.First : view;
    internal ulong Visible(ulong view) => members.TryGetValue(view, out var tab) && tab.Zoom != 0 ? tab.Zoom : view;

    internal ulong Neighbor(IEnumerable<(ulong View, string Host, bool Folded)> rows, ulong gone, JsonElement change)
    {
        if (change.Field("tabClosed").ValueKind == JsonValueKind.False)
        {
            var recipients = change.Field("recipients");
            return recipients.ValueKind == JsonValueKind.Array && recipients.GetArrayLength() > 0
                ? recipients[0].GetUInt64() : change.Number("current");
        }
        // An earlier exit may already have taken the first row before the
        // next snapshot arrives. Count each remaining tab exactly once.
        var places = rows.DistinctBy(r => First(r.View)).ToList();
        var next = Native.Neighbor(places, gone);
        if (next == 0) return change.Number("current");
        var zoom = Visible(next);
        return rows.Any(r => r.View == zoom && r.View != gone) ? zoom : next;
    }
}

internal static class WindowLayout
{
    internal static bool CloseOnExit(bool last, bool settings, bool hosts, bool editingHost) =>
        last && !settings && !hosts && !editingHost;

    // Both rectangles are in physical pixels on the virtual desktop.
    internal static (int X, int Y, int Width, int Height) Placement(
        (int X, int Y, int Width, int Height) work,
        int width, int height, (int X, int Y)? saved, uint dpi)
    {
        int Px(int dip) => (int)((dip * dpi + 48) / 96);
        width = Math.Min(Math.Max(Px(440), width), work.Width);
        height = Math.Min(Math.Max(Px(360), height), work.Height);
        int dx = work.Width - width, dy = work.Height - height;
        int x = saved is { } p ? Math.Clamp(p.X, work.X, work.X + dx) : work.X + dx / 2;
        int y = saved is { } q ? Math.Clamp(q.Y, work.Y, work.Y + dy) : work.Y + dy / 2;
        return (x, y, width, height);
    }

    // The system may scale the frame during the move. Apply the saved physical
    // bounds again using the minimum size on the destination monitor.
    internal static void Restore((int X, int Y, int Width, int Height) work,
        (int X, int Y, int Width, int Height) saved, uint dpi,
        Func<(int X, int Y, int Width, int Height), uint> move)
    {
        uint Fit(uint atDpi) => move(Placement(work, saved.Width, saved.Height, (saved.X, saved.Y), atDpi));
        uint movedDpi = Fit(dpi);
        if (movedDpi != dpi) Fit(movedDpi);
    }

    // The title bar can report zero before the first layout.
    internal static int CaptionPixels(int height, double scale) =>
        height > 0 ? height : (int)Math.Round(32 * scale);

    // Measure the actual 80-column grid first. Its cells are rounded independently at each DPI.
    internal static int SidebarLimit(double width, double scale, uint gridPixels) =>
        (int)Math.Floor(width - 1 - gridPixels / scale);

    // Round the edges, not the width. Adjacent buttons must share one physical boundary.
    internal static (int X, int Y, int Width, int Height) Hit(
        double x, double y, double width, double height, double scale)
    {
        int Px(double dip) => (int)Math.Round(dip * scale);
        return (Px(x), Px(y), Px(x + width) - Px(x), Px(y + height) - Px(y));
    }
}
