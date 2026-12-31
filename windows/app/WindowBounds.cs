// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

namespace MokeTerminal;

internal static unsafe partial class WindowBounds
{
    [LibraryImport("comctl32")]
    private static partial int SetWindowSubclass(nint window, nint callback, nuint id, nuint data);
    [LibraryImport("comctl32")]
    private static partial int RemoveWindowSubclass(nint window, nint callback, nuint id);
    [LibraryImport("comctl32")]
    private static partial nint DefSubclassProc(nint window, uint message, nuint wParam, nint lParam);

    private static nint Callback => (nint)(delegate* unmanaged[Stdcall]<nint, uint, nuint, nint, nuint, nuint, nint>)&Bounds;
    private sealed record Hooks(Action<bool> Changed, Action<bool> Ending, Func<bool> Open);

    // Another start of the app asks whether this window is still open for use.
    internal static readonly uint ShowRequest = Native.RegisterWindowMessage("com.mokelabs.terminal.show");

    internal static void Attach(nint window, Action<bool> systemChanged, Action<bool> ending, Func<bool> open)
    {
        var handle = GCHandle.Alloc(new Hooks(systemChanged, ending, open));
        if (SetWindowSubclass(window, Callback, 1, (nuint)GCHandle.ToIntPtr(handle)) == 0) handle.Free();
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvStdcall)])]
    private static nint Bounds(nint window, uint message, nuint wParam, nint lParam, nuint id, nuint data)
    {
        const uint GetMinMaxInfo = 0x24, NonClientDestroy = 0x82;
        var callback = GCHandle.FromIntPtr((nint)data);
        if (message == NonClientDestroy)
        {
            RemoveWindowSubclass(window, Callback, id);
            callback.Free();
        }
        else if (message is 0x11 or 0x16) // WM_QUERYENDSESSION and WM_ENDSESSION
        {
            try { ((Hooks)callback.Target!).Ending(message == 0x11 || wParam != 0); }
            catch (Exception e) { Native.OutputDebugString($"Session notification {e.HResult}"); }
            if (message == 0x11) return 1;
        }
        // WM_POWERBROADCAST / PBT_APMRESUMEAUTOMATIC also arrives without user input.
        else if (message is 0x15 or 0x1a or 0x7e or 0x31a or 0x2e0 || (message == 0x218 && wParam == 0x12))
        {
            try { ((Hooks)callback.Target!).Changed(message == 0x218); }
            catch (Exception e) { Native.OutputDebugString($"Window change {e.HResult}"); }
        }
        else if (message == ShowRequest) return ((Hooks)callback.Target!).Open() ? 1 : 0;
        nint result = DefSubclassProc(window, message, wParam, lParam);
        if (message == GetMinMaxInfo && lParam != 0)
        {
            var limits = (MinMaxInfo*)lParam;
            int dpi = (int)Native.GetDpiForWindow(window);
            limits->MinTrackWidth = Math.Max(limits->MinTrackWidth, 440 * dpi / 96);
            limits->MinTrackHeight = Math.Max(limits->MinTrackHeight, 360 * dpi / 96);
        }
        return result;
    }
}
