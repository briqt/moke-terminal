// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Runtime.InteropServices;

[assembly: DefaultDllImportSearchPaths(DllImportSearchPath.System32)]

namespace MokeTerminal;

internal static unsafe partial class Native
{
    internal const uint Abi = 3;
    internal const ulong Preview = long.MaxValue;
    internal const int Closed = -3, Busy = -4;
    internal const int Empty = 1, More = 2, Pass = 3;
    // The search path also applies to the libraries this one depends on.
    private const string Dll = "moke_win.dll";

    [StructLayout(LayoutKind.Sequential)]
    internal struct Size { public int X, Y; public uint Width, Height, Dpi, Light, Font; }
    [StructLayout(LayoutKind.Sequential)]
    internal struct Key { public uint Message, Vk, Flags, Modifiers; }
    [StructLayout(LayoutKind.Sequential)]
    internal struct Pointer { public int X, Y, Delta; public uint Action, Button, Modifiers, Clicks; }

    [DefaultDllImportSearchPaths(DllImportSearchPath.ApplicationDirectory | DllImportSearchPath.System32)]
    [LibraryImport(Dll)] internal static partial int moke_create(uint abi, nint wake, out nint host);
    [DefaultDllImportSearchPaths(DllImportSearchPath.ApplicationDirectory | DllImportSearchPath.System32)]
    [LibraryImport(Dll)] internal static partial int moke_surface(nint host, ulong view, nint window, nint panel);
    [DefaultDllImportSearchPaths(DllImportSearchPath.ApplicationDirectory | DllImportSearchPath.System32)]
    [LibraryImport(Dll)] internal static partial int moke_resize(nint host, ulong view, in Size size);
    [DefaultDllImportSearchPaths(DllImportSearchPath.ApplicationDirectory | DllImportSearchPath.System32)]
    [LibraryImport(Dll)] internal static partial int moke_material_device(out nint device);
    [DefaultDllImportSearchPaths(DllImportSearchPath.ApplicationDirectory | DllImportSearchPath.System32)]
    [LibraryImport(Dll)] internal static partial int moke_material_resize(nint host, ulong view, in Size size,
        nint surface, uint opacity, ulong token);
    [DefaultDllImportSearchPaths(DllImportSearchPath.ApplicationDirectory | DllImportSearchPath.System32)]
    [LibraryImport(Dll)] internal static partial int moke_focus(nint host, ulong view, nint input);
    [DefaultDllImportSearchPaths(DllImportSearchPath.ApplicationDirectory | DllImportSearchPath.System32)]
    [LibraryImport(Dll)] internal static partial int moke_shortcut(nint host, in Key key);
    [DefaultDllImportSearchPaths(DllImportSearchPath.ApplicationDirectory | DllImportSearchPath.System32)]
    [LibraryImport(Dll)] internal static partial int moke_key(nint host, ulong view, in Key key);
    [DefaultDllImportSearchPaths(DllImportSearchPath.ApplicationDirectory | DllImportSearchPath.System32)]
    [LibraryImport(Dll)] internal static partial int moke_text(nint host, ulong view, char* text, nuint units);
    [DefaultDllImportSearchPaths(DllImportSearchPath.ApplicationDirectory | DllImportSearchPath.System32)]
    [LibraryImport(Dll)] internal static partial int moke_pointer(nint host, ulong view, in Pointer pointer);
    [DefaultDllImportSearchPaths(DllImportSearchPath.ApplicationDirectory | DllImportSearchPath.System32)]
    [LibraryImport(Dll)] internal static partial int moke_command(nint host, ulong id, byte* json, nuint size);
    [DefaultDllImportSearchPaths(DllImportSearchPath.ApplicationDirectory | DllImportSearchPath.System32)]
    [LibraryImport(Dll)] internal static partial int moke_cancel(nint host, ulong id);
    [DefaultDllImportSearchPaths(DllImportSearchPath.ApplicationDirectory | DllImportSearchPath.System32)]
    [LibraryImport(Dll)] internal static partial int moke_poll(nint host, byte* buffer, nuint capacity, out nuint size);
    [DefaultDllImportSearchPaths(DllImportSearchPath.ApplicationDirectory | DllImportSearchPath.System32)]
    [LibraryImport(Dll)] internal static partial int moke_shutdown(nint host);
    [DefaultDllImportSearchPaths(DllImportSearchPath.ApplicationDirectory | DllImportSearchPath.System32)]
    [LibraryImport(Dll)] internal static partial int moke_destroy(nint host);
    [DefaultDllImportSearchPaths(DllImportSearchPath.ApplicationDirectory | DllImportSearchPath.System32)]
    [LibraryImport(Dll)] internal static partial int moke_measure(uint dpi, uint cols, uint rows, uint font, out Size result);
    [LibraryImport("kernel32", EntryPoint = "OutputDebugStringW", StringMarshalling = StringMarshalling.Utf16)]
    internal static partial void OutputDebugString(string message);
    [LibraryImport("kernel32", EntryPoint = "CreateMutexW", StringMarshalling = StringMarshalling.Utf16)]
    internal static partial nint CreateMutex(nint attributes, int initialOwner, string name);
    [LibraryImport("user32")] internal static partial uint GetDoubleClickTime();
    [LibraryImport("user32")] internal static partial int GetSystemMetrics(int index);
    [LibraryImport("user32")] internal static partial int GetSystemMetricsForDpi(int index, uint dpi);
    [LibraryImport("user32")] internal static partial int IsChild(nint parent, nint child);
    [LibraryImport("user32")] internal static partial uint GetDpiForWindow(nint window);
    [LibraryImport("user32")] internal static partial nint GetFocus();
    [LibraryImport("user32")] internal static partial int IsIconic(nint window);
    [LibraryImport("shell32", StringMarshalling = StringMarshalling.Utf16)]
    internal static partial int SetCurrentProcessExplicitAppUserModelID(string id);
}
