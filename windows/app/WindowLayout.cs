// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

namespace MokeTerminal;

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
