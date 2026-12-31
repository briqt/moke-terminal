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

// File-system paths only. Preserve ordinary shares, including distribution
// shares, and extended drive and UNC paths for long names.
internal static class FolderPath
{
    internal static bool Accepts(string path)
    {
        if (!Path.IsPathFullyQualified(path) || path.Contains('\0')) return false;
        string name = path.Replace('/', '\\');
        if (name.StartsWith(@"\\.\", StringComparison.Ordinal) ||
            name.StartsWith(@"\\??\", StringComparison.Ordinal)) return false;
        if (!name.StartsWith(@"\\?\", StringComparison.Ordinal)) return true;
        return name.StartsWith(@"\\?\UNC\", StringComparison.OrdinalIgnoreCase) ||
            (name.Length >= 7 && char.IsAsciiLetter(name[4]) && name[5] == ':' && name[6] == '\\');
    }
}
