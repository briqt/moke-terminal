// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

namespace MokeTerminal;

internal static class WindowLayout
{
    internal static bool CloseOnExit(bool last, bool settings, bool hosts, bool editingHost) =>
        last && !settings && !hosts && !editingHost;

    // WorkArea is relative to the display. Window positions and the
    // persisted outer bounds use desktop coordinates.
    internal static (int X, int Y, int Width, int Height) Placement(
        (int X, int Y) monitor, (int X, int Y, int Width, int Height) work,
        int width, int height, (int X, int Y)? saved)
    {
        int left = monitor.X + work.X, top = monitor.Y + work.Y;
        width = Math.Min(width, work.Width);
        height = Math.Min(height, work.Height);
        int dx = work.Width - width, dy = work.Height - height;
        int x = saved is { } p ? Math.Clamp(p.X, left, left + dx) : left + dx / 2;
        int y = saved is { } q ? Math.Clamp(q.Y, top, top + dy) : top + dy / 2;
        return (x, y, width, height);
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
