// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text;
using System.Text.Json;
using MokeTerminal;
using System.Diagnostics;

// Run beside the debug native library. No application window or shell is needed.
internal static unsafe class Program
{
    private static void Expect(int actual, int expected = 0)
    {
        if (actual != expected) throw new Exception($"Expected {expected}, got {actual}");
    }

    private static int Send(nint host, ulong id, string operation)
    {
        var data = Encoding.UTF8.GetBytes(operation == "info" ? "{\"op\":\"info\"}" : $"{{\"op\":\"{operation}\",\"view\":1}}");
        fixed (byte* p = data) return Native.moke_command(host, id, p, (nuint)data.Length);
    }

    private static void Run(bool panic, bool immediate = false)
    {
        using var wake = new AutoResetEvent(false);
        var signal = wake.SafeWaitHandle.DangerousGetHandle();
        Expect(Native.moke_create(Native.Abi + 1, signal, out var host), -1);
        if (host != 0) throw new Exception("Started incompatible host");
        Expect(Native.moke_create(Native.Abi, signal, out host));
        Expect(Native.moke_create(Native.Abi, signal, out _), -4);
        Expect(Native.moke_destroy(host), -4);
        Expect(Native.moke_cancel(host, 1000), -2);
        Expect(Send(host, 1, "invalid"), -2);
        Expect(Send(host, 0, "copy"), -2);
        bool info = !panic && !immediate;
        if (info)
        {
            Expect(Send(host, 1, "info"));
            if (!wake.WaitOne(TimeSpan.FromSeconds(10))) throw new TimeoutException("Host info");
        }
        int count = panic ? 1 : 128;
        for (ulong i = info ? 2UL : 1UL; i <= (ulong)count; i++)
        {
            Expect(Send(host, i, panic ? "debug.panic" : "copy"));
            if (!panic)
            {
                int cancel = Native.moke_cancel(host, i);
                if (cancel != 0 && cancel != -2) throw new Exception("Invalid cancellation status");
            }
        }
        if (!panic)
        {
            Expect(Send(host, 1, "copy"), -2);
            if (!immediate && !wake.WaitOne(TimeSpan.FromSeconds(10)))
                throw new TimeoutException("No wake after cancellation");
            Expect(Native.moke_shutdown(host));
            Expect(Send(host, (ulong)count + 1, "copy"), -3);
        }
        var seen = new HashSet<ulong>();
        var statuses = new Dictionary<string, int>();
        var timer = Stopwatch.StartNew();
        while (true)
        {
            if (timer.Elapsed > TimeSpan.FromSeconds(15)) throw new TimeoutException();
            int status = Native.moke_poll(host, null, 0, out var len);
            if (status == Native.Empty) { wake.WaitOne(100); continue; }
            Expect(status, Native.More);
            var data = new byte[checked((int)len)];
            fixed (byte* p = data) Expect(Native.moke_poll(host, p, len, out len));
            using var doc = JsonDocument.Parse(data);
            var e = doc.RootElement;
            if (e.TryGetProperty("event", out var ev))
            {
                if (ev.GetString() == "stopped") break;
                continue;
            }
            var id = e.GetProperty("id").GetUInt64();
            if (!seen.Add(id) || id == 0 || id > (ulong)count) throw new Exception("Unexpected result");
            var value = e.GetProperty("status").GetString()!;
            if (panic ? (value != "error" || e.GetProperty("code").GetString() != "panic")
                      : value is not ("closed" or "cancelled" or "ok")) throw new Exception(value);
            if (info && id == 1 && (value != "ok" || e.GetProperty("data").GetProperty("abi").GetUInt32() != Native.Abi))
                throw new Exception("Host info mismatch");
            statuses[value] = statuses.GetValueOrDefault(value) + 1;
        }
        Expect(seen.Count, count);
        Expect(Native.moke_shutdown(host), Native.Closed);
        Expect(Native.moke_destroy(host));
        Console.WriteLine($"panic={panic}, results={count}, {string.Join(", ", statuses)}");
    }
    public static void Main()
    {
        Expect(Native.moke_measure(96, 120, 30, 21, out var normal));
        Expect(Native.moke_measure(192, 120, 30, 21, out var large));
        Expect((int)large.Width, (int)normal.Width * 2);
        Expect((int)large.Height, (int)normal.Height * 2);
        Expect(Native.moke_measure(0, 120, 30, 21, out _), -2);
        Run(false);
        Run(false, true);
        Run(true);
    }
}
