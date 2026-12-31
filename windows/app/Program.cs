// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Diagnostics;
using Microsoft.Windows.AppLifecycle;

namespace MokeTerminal;

internal static class Program
{
    // Longer than a cold start, and than the five seconds a closing window may take.
    private static readonly TimeSpan Patience = TimeSpan.FromSeconds(10);
    // Windows considers a window hung after the same time.
    private const uint HungAfter = 5000;

    [STAThread]
    private static void Main()
    {
        // Setup checks for this object. Each instance keeps a handle until process exit.
        Native.CreateMutex(0, 0, "com.mokelabs.terminal.running");
        try
        {
            if (ShowRunningWindow()) return;
        }
        catch (Exception e) { Native.OutputDebugString($"Instance lookup {e.HResult}\n"); }
        XamlGeneratedProgram.XamlGeneratedMain();
    }

    // A completed redirection only proves that the other process exists. Its window
    // may be closing or hung, so ask the window itself and open a new one otherwise.
    private static bool ShowRunningWindow()
    {
        var waited = Stopwatch.StartNew();
        // An elevated window has its own sessions and saved layout.
        string key = Environment.IsPrivilegedProcess ? "administrator" : "user";
        while (waited.Elapsed < Patience)
        {
            var owner = AppInstance.FindOrRegisterForKey(key);
            if (owner?.IsCurrent == true) return false;
            try
            {
                // A process that is exiting can hold the key without being listed.
                if (owner == null) Thread.Sleep(50);
                else if (Show(Process.GetProcessById((int)owner.ProcessId), waited) is { } shown) return shown;
            }
            // The process has exited since. Its key is released a moment later.
            catch (ArgumentException) { Thread.Sleep(50); }
        }
        return false;
    }

    // True once the window is in front, false if it does not respond, null after the process exits.
    private static bool? Show(Process owner, Stopwatch waited)
    {
        using (owner)
        {
            do
            {
                // Its main window is not always the only one. Only the main window answers the request.
                for (nint window = 0; (window = Native.FindWindowEx(0, window, null, null)) != 0;)
                {
                    if (Native.IsWindowVisible(window) == 0 ||
                        Native.GetWindowThreadProcessId(window, out uint id) == 0 || id != owner.Id) continue;
                    if (Native.SendMessageTimeout(window, WindowBounds.ShowRequest, 0, 0, 2, HungAfter, out nint open) == 0 &&
                        Native.IsWindow(window) != 0) return false;
                    if (open == 0) continue;
                    if (Native.IsIconic(window) != 0) Native.ShowWindow(window, 9); // SW_RESTORE
                    Native.SetForegroundWindow(window);
                    return true;
                }
                // No window yet, or one that is closing.
                if (owner.WaitForExit(50)) return null;
            } while (waited.Elapsed < Patience);
            return false;
        }
    }
}
