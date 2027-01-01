// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Diagnostics;
using Microsoft.Windows.AppLifecycle;

namespace MokeTerminal;

internal static class Program
{
    internal const string ApplicationId = "com.mokelabs.terminal";

    // Longer than a cold start, and than the five seconds a closing window may take.
    private static readonly TimeSpan Patience = TimeSpan.FromSeconds(10);
    // Windows considers a window hung after the same time.
    private const uint HungAfter = 5000;
    internal static string? DirectoryToOpen { get; private set; }

    private static void Unconfirmed()
    {
        Console.Error.WriteLine(Strings.UnconfirmedDirectory);
        Native.OutputDebugString(Strings.UnconfirmedDirectory + "\n");
        Environment.ExitCode = 1;
    }

    [STAThread]
    private static void Main()
    {
        var args = Environment.GetCommandLineArgs();
        if (args.Length > 2 || (args.Length == 2 && string.IsNullOrWhiteSpace(args[1])))
        {
            Console.Error.WriteLine("Usage: MokeTerminal.exe [directory]");
            Environment.ExitCode = 2;
            return;
        }
        if (args.Length == 2 && !args[1].StartsWith("--update-ready=", StringComparison.Ordinal) &&
            !args[1].StartsWith("--update-failed=", StringComparison.Ordinal))
        {
            try
            {
                DirectoryToOpen = Path.GetFullPath(args[1]);
                if (!FolderPath.Accepts(DirectoryToOpen)) { Unconfirmed(); return; }
            }
            catch (Exception) { Unconfirmed(); return; }
        }
        try
        {
            if (ShowRunningWindow()) return;
        }
        catch (Exception e)
        {
            if (DirectoryToOpen != null) { Unconfirmed(); return; }
            Native.OutputDebugString($"Instance lookup {e.HResult}\n");
        }
        // Only a process that starts a window should keep setup waiting.
        Native.CreateMutex(0, 0, ApplicationId + ".running");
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
                else if (Show(Process.GetProcessById((int)owner.ProcessId), waited) is { } shown)
                {
                    if (!shown && DirectoryToOpen != null) { Unconfirmed(); return true; }
                    return shown;
                }
            }
            // The process has exited since. Its key is released a moment later.
            catch (ArgumentException) { Thread.Sleep(50); }
        }
        if (DirectoryToOpen != null) { Unconfirmed(); return true; }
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
                    if (Native.SendMessageTimeout(window, WindowBounds.ShowRequest, 0, 0, 2, HungAfter, out nint open) == 0)
                    {
                        if (Native.IsWindow(window) == 0) continue;
                        return false;
                    }
                    // Closing can start between the two messages. Only retry an explicit
                    // wait response, never a timeout that may already have delivered the folder.
                    if (open > 0 && DirectoryToOpen is { } path &&
                        !WindowBounds.SendDirectory(window, path, HungAfter, out open)) return false;
                    if (open == 0) continue;
                    if (open < 0)
                    {
                        if (DirectoryToOpen != null) Unconfirmed();
                        return true;
                    }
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
