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
    private sealed record Hooks(Action<bool> Changed, Action<bool> Ending, Func<string?, nint> Activate);

    // Another start of the app asks whether this window is still open for use.
    internal static readonly uint ShowRequest = Native.RegisterWindowMessage(Program.ApplicationId + ".show");

    internal static void Attach(nint window, Action<bool> systemChanged, Action<bool> ending, Func<string?, nint> activate)
    {
        var handle = GCHandle.Alloc(new Hooks(systemChanged, ending, activate));
        if (SetWindowSubclass(window, Callback, 1, (nuint)GCHandle.ToIntPtr(handle)) == 0) handle.Free();
    }

    private const uint CopyData = 0x4A;
    private const uint Folder = 0x4D4B4449;

    [StructLayout(LayoutKind.Sequential)]
    private struct Transfer { public nuint Kind; public uint Size; public char* Text; }

    internal static bool SendDirectory(nint window, string path, uint timeout, out nint result)
    {
        fixed (char* text = path)
        {
            Transfer copy = new() { Kind = Folder, Size = checked((uint)path.Length * 2), Text = text };
            if (Native.SendMessageTimeout(window, CopyData, 0, (nint)(&copy), 2, timeout, out result) != 0)
                return true;
            // The window went away between lookup and delivery. No message was sent.
            const int InvalidWindowHandle = 1400;
            if (Marshal.GetLastPInvokeError() != InvalidWindowHandle) return false;
            result = 0;
            return true;
        }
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
        else if (message == CopyData && lParam != 0 && ((Transfer*)lParam)->Kind == Folder)
        {
            var copy = (Transfer*)lParam;
            if (copy->Text == null || copy->Size is 0 or > 65534 || copy->Size % 2 != 0) return 0;
            try
            {
                // The source buffer belongs to the message only.
                var path = new string(copy->Text, 0, (int)copy->Size / 2);
                return FolderPath.Accepts(path) ? ((Hooks)callback.Target!).Activate(path) : 0;
            }
            catch (Exception) { return 0; }
        }
        else if (message == ShowRequest) return ((Hooks)callback.Target!).Activate(null);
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
