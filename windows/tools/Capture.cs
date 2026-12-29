// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using System;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;

[assembly: DefaultDllImportSearchPaths(DllImportSearchPath.System32)]

public static class TestWindow
{
    [StructLayout(LayoutKind.Sequential)] struct LastInput { public uint size, tick; }
    [StructLayout(LayoutKind.Sequential)] struct Rect { public int left, top, right, bottom; }

    [DllImport("user32")] static extern bool GetLastInputInfo(ref LastInput info);
    [DllImport("kernel32")] static extern uint GetTickCount();
    [DllImport("user32")] static extern bool GetWindowRect(IntPtr hwnd, out Rect rect);
    [DllImport("user32")] static extern bool PrintWindow(IntPtr hwnd, IntPtr dc, uint flags);
    [DllImport("user32")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint owner);
    [DllImport("user32")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);

    public static uint Idle()
    {
        var input = new LastInput { size = 8 };
        if (!GetLastInputInfo(ref input)) throw new InvalidOperationException("Cannot measure idle time");
        return unchecked(GetTickCount() - input.tick);
    }

    public static void Capture(IntPtr hwnd, uint pid, string path)
    {
        SetThreadDpiAwarenessContext(new IntPtr(-4));
        Rect rect;
        uint owner;
        if (!GetWindowRect(hwnd, out rect) || GetWindowThreadProcessId(hwnd, out owner) == 0 || owner != pid)
            throw new InvalidOperationException("Wrong window");
        using (var bitmap = new Bitmap(rect.right - rect.left, rect.bottom - rect.top, PixelFormat.Format24bppRgb))
        {
            using (var g = Graphics.FromImage(bitmap))
            {
                var dc = g.GetHdc();
                try
                {
                    if (!PrintWindow(hwnd, dc, 2)) throw new InvalidOperationException("Capture failed");
                }
                finally { g.ReleaseHdc(dc); }
            }
            bitmap.Save(path, ImageFormat.Png);
        }
    }
}
