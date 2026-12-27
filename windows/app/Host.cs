// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text;
using System.Text.Json;
using Microsoft.UI.Dispatching;

namespace MokeTerminal;

internal sealed class Host
{
    private readonly AutoResetEvent wake;
    private readonly RegisteredWaitHandle watch;
    private readonly DispatcherQueueTimer fallback;
    private readonly DispatcherQueue queue;
    private byte[] buffer = new byte[4096];
    private int dispatched;
    private ulong serial;
    private nint handle;
    private bool draining, shutdownPending, stopped;
    internal nint Handle => handle;
    internal bool Closing { get; private set; }
    internal event Action<JsonElement>? Received;
    internal event Action? Stopped;
    internal event Action<string>? Failed;

    internal static Host? Create(DispatcherQueue dispatcher)
    {
        var wake = new AutoResetEvent(false);
        int status = Native.moke_create(Native.Abi, wake.SafeWaitHandle.DangerousGetHandle(), out var handle);
        if (status != 0)
        {
            wake.Dispose();
            Native.OutputDebugString($"Terminal host creation failed ({status})\n");
            return null;
        }
        return new Host(dispatcher, wake, handle);
    }

    private Host(DispatcherQueue dispatcher, AutoResetEvent signal, nint instance)
    {
        queue = dispatcher;
        wake = signal;
        handle = instance;
        watch = ThreadPool.RegisterWaitForSingleObject(wake, (_, _) => Schedule(), null, Timeout.Infinite, false);
        fallback = queue.CreateTimer();
        fallback.Interval = TimeSpan.FromSeconds(2);
        fallback.Tick += (_, _) => Drain();
        fallback.Start();
    }

    private void Schedule()
    {
        if (Interlocked.Exchange(ref dispatched, 1) == 0 && !queue.TryEnqueue(Drain))
            Interlocked.Exchange(ref dispatched, 0);
    }

    internal bool Check(int result, [System.Runtime.CompilerServices.CallerMemberName] string method = "")
    {
        if (result == 0) return true;
        if (result == Native.Closed) { Shutdown(); return false; }
        if (result == Native.Busy) { if (!Closing) Failed?.Invoke("busy"); return false; }
        Native.OutputDebugString($"Terminal host {method} failed ({result})\n");
        if (!Closing) Failed?.Invoke("host");
        return false;
    }

    internal unsafe ulong Send(string operation, ulong view)
    {
        if (Closing) return 0;
        var data = Encoding.UTF8.GetBytes($"{{\"op\":\"{operation}\",\"view\":{view}}}");
        fixed (byte* ptr = data)
            return Check(Native.moke_command(handle, ++serial, ptr, (nuint)data.Length)) ? serial : 0;
    }

    internal unsafe void Text(ulong view, string value)
    {
        if (Closing) return;
        fixed (char* ptr = value)
        {
            int status = Native.moke_text(handle, view, ptr, (nuint)value.Length);
            if (status != Native.Pass) Check(status);
        }
    }

    private unsafe void Drain()
    {
        Interlocked.Exchange(ref dispatched, 0);
        if (draining || handle == 0) return;
        draining = true;
        try
        {
            if (shutdownPending) RequestShutdown();
            for (int i = 0; i < 128; ++i)
            {
                if (stopped)
                {
                    int close = Native.moke_destroy(handle);
                    if (close == Native.Busy) { Schedule(); return; }
                    if (!Check(close)) return;
                    handle = 0;
                    fallback.Stop();
                    Unregister();
                    Stopped?.Invoke();
                    return;
                }
                int status;
                nuint length;
                fixed (byte* ptr = buffer)
                    status = Native.moke_poll(handle, ptr, (nuint)buffer.Length, out length);
                if (status == Native.Empty) return;
                if (status == Native.Busy) { Schedule(); return; }
                if (status == Native.More) { buffer = new byte[checked((int)length)]; continue; }
                if (!Check(status)) return;
                using var doc = JsonDocument.Parse(buffer.AsMemory(0, (int)length));
                var message = doc.RootElement;
                if (message.TryGetProperty("event", out var kind) && kind.GetString() == "stopped")
                {
                    Closing = stopped = true;
                    continue;
                }
                Received?.Invoke(message);
            }
            Schedule();
        }
        catch (Exception ex)
        {
            Native.OutputDebugString($"Terminal event error {ex.GetType().Name} {ex.HResult}\n");
            Shutdown();
        }
        finally { draining = false; }
    }

    private void Unregister()
    {
        var finished = new ManualResetEvent(false);
        if (!watch.Unregister(finished)) { finished.Dispose(); return; }
        ThreadPool.QueueUserWorkItem(_ =>
        {
            using (finished) finished.WaitOne();
            wake.Dispose();
        });
    }

    internal void Shutdown()
    {
        if (Closing) return;
        Closing = true;
        RequestShutdown();
        Schedule();
    }

    private void RequestShutdown()
    {
        int status = Native.moke_shutdown(handle);
        shutdownPending = status == Native.Busy;
        if (shutdownPending) Schedule();
        else if (status != Native.Closed) Check(status);
    }
}
