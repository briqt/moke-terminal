// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System;
using System.Runtime.InteropServices;
using System.Threading;
using Microsoft.Win32.SafeHandles;

// A windowless helper can attach to the test shell without disconnecting the
// build log. This path exercises the shell and child lifetime on an inactive desktop.
internal static class ShellInput
{
    [StructLayout(LayoutKind.Explicit, Size = 20)]
    private struct InputRecord
    {
        [FieldOffset(0)] public ushort EventType;
        [FieldOffset(4)] public int KeyDown;
        [FieldOffset(8)] public ushort Repeat;
        [FieldOffset(10)] public ushort Key;
        [FieldOffset(14)] public ushort Character;
        [FieldOffset(16)] public uint Modifiers;
    }

    private const int GeneralFailure = 31;

    [DllImport("kernel32", SetLastError = true)]
    private static extern bool AttachConsole(uint pid);
    [DllImport("kernel32", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern SafeFileHandle CreateFile(string name, uint access, uint share,
        IntPtr security, uint disposition, uint flags, IntPtr template);
    [DllImport("kernel32", EntryPoint = "WriteConsoleInputW", SetLastError = true)]
    private static extern bool WriteConsoleInput(SafeFileHandle input, InputRecord[] data, int count, out int written);
    [DllImport("user32", CharSet = CharSet.Unicode)]
    private static extern short VkKeyScan(char c);

    public static int Main(string[] args)
    {
        string command = args[1] + "\r";
        var records = new InputRecord[command.Length * 2];
        int n = 0;
        foreach (char c in command)
        {
            short key = VkKeyScan(c);
            if (key == -1) return 1;
            var record = new InputRecord { EventType = 1, Repeat = 1, KeyDown = 1,
                Key = (ushort)(key & 255), Character = c, Modifiers = (key & 256) != 0 ? 16u : 0 };
            records[n++] = record;
            record.KeyDown = 0;
            records[n++] = record;
        }
        // A shell that has only just started may not have connected to its console.
        // Nothing has been typed at this point, so attaching can be tried again.
        // Stay within the time the caller allows this helper.
        uint shell = uint.Parse(args[0]);
        for (int tries = 60; !AttachConsole(shell); tries--)
        {
            int error = Marshal.GetLastWin32Error();
            if (error != GeneralFailure || tries == 0) return error;
            Thread.Sleep(50);
        }
        using (var input = CreateFile("CONIN$", 0xC0000000, 3, IntPtr.Zero, 3, 0, IntPtr.Zero))
        {
            int written;
            if (input.IsInvalid || !WriteConsoleInput(input, records, n, out written))
                return Marshal.GetLastWin32Error();
            return written == n ? 0 : 1;
        }
    }
}
