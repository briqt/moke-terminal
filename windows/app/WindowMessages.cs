// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Runtime.InteropServices;

namespace MokeTerminal;

// Win32 MSG and MINMAXINFO. The host tests compile these same declarations.
[StructLayout(LayoutKind.Sequential)]
internal struct KeyMessage
{
    public nint Window;
    public uint Message;
    public nuint WParam;
    public nint LParam;
    public uint Time;
    public int X, Y;
    public uint Private;
}

[StructLayout(LayoutKind.Sequential)]
internal struct MinMaxInfo
{
    public int ReservedX, ReservedY, MaxWidth, MaxHeight, MaxX, MaxY;
    public int MinTrackWidth, MinTrackHeight, MaxTrackWidth, MaxTrackHeight;
}
