// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

#nullable enable

using System.Diagnostics;
using System.Runtime.InteropServices;

namespace MokeTerminal;

internal static unsafe partial class CrashHandling
{
    internal static readonly Version Version = typeof(CrashHandling).Assembly.GetName().Version!;
    internal static string Architecture => RuntimeInformation.ProcessArchitecture.ToString().ToLowerInvariant();
    private static nint image;

    [LibraryImport("kernel32", EntryPoint = "GetModuleHandleW")]
    private static partial nint GetModuleHandle(nint name);
    [DefaultDllImportSearchPaths(DllImportSearchPath.ApplicationDirectory | DllImportSearchPath.System32)]
    [LibraryImport("moke_win.dll")]
    private static partial int moke_diagnostics_start(uint abi, ulong version, ulong os, uint debug);
    [DefaultDllImportSearchPaths(DllImportSearchPath.ApplicationDirectory | DllImportSearchPath.System32)]
    [LibraryImport("moke_win.dll")]
    private static partial int moke_managed_failure(uint kind, uint code, uint* frames, nuint count);

    internal static bool Install()
    {
        static ulong Pack(Version v) => ((ulong)(ushort)v.Major << 32) |
            ((ulong)(ushort)v.Minor << 16) | (ushort)v.Build;
#if DEBUG
        const uint debug = 1;
#else
        const uint debug = 0;
#endif
        try
        {
            image = GetModuleHandle(0);
            if (moke_diagnostics_start(Native.Abi, (Pack(Version) << 16) | (ushort)Version.Revision,
                Pack(Environment.OSVersion.Version), debug) != 0) return false;
            AppDomain.CurrentDomain.UnhandledException += (_, e) => Record(e.ExceptionObject as Exception);
            return true;
        }
        catch (Exception) { return false; }
    }

    // Neither Exception.Message nor a formatted stack is safe here. Even
    // type names can come from arbitrary code. Do not handle the exception.
    internal static void Record(Exception? error)
    {
        uint kind = error switch
        {
            OutOfMemoryException => 1,
            InvalidOperationException => 2,
            NullReferenceException => 3,
            IndexOutOfRangeException => 4,
            ArgumentException => 5,
            IOException => 6,
            _ => 0
        };
        uint* frames = stackalloc uint[32];
        int count = 0;
        if (error != null && kind != 1 && image != 0)
        {
            try
            {
                var stack = new StackTrace(error, false);
                for (int i = 0; i < stack.FrameCount && count < 32; i++)
                {
                    var frame = stack.GetFrame(i);
                    if (frame == null || frame.GetNativeImageBase() != image) continue;
                    long offset = frame.GetNativeIP() - image;
                    if (offset is > 0 and <= uint.MaxValue) frames[count++] = (uint)offset;
                }
            }
            catch (Exception) { /* Preserve the exception code if unwinding failed. */ }
        }
        moke_managed_failure(kind, unchecked((uint)(error?.HResult ?? 0)), frames, (nuint)count);
    }
}
