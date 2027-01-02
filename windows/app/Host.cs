// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Buffers;
using System.Text.Json.Nodes;
using System.Text.Json;
using Microsoft.UI.Dispatching;

namespace MokeTerminal;

internal enum ClosePhase
{
    Ready, Checking, Confirming, Removing, Preparing, Saving, Detaching, Stopping, Draining, Finished
}

internal sealed class Host
{
    private readonly AutoResetEvent wake;
    private readonly RegisteredWaitHandle watch;
    private readonly DispatcherQueueTimer fallback;
    private readonly DispatcherQueue queue;
    private byte[] buffer = new byte[4096];
    private int dispatched;
    private ulong serial;
    // Material tokens increase across every panel, including the preview.
    private ulong nextSurface;
    internal ulong NextSurface() => ++nextSurface;
    private nint handle;
    private bool polling;
    private readonly BackupHttp backupHttp = new();
    private readonly DispatcherQueueTimer shutdownTimer;
    private readonly uint shutdownBudget = Native.moke_shutdown_budget_ms();
    private long started;
    private readonly Queue<ulong> detach = new();
    private int writes;
    internal nint Handle => handle;
    internal bool Destroyed { get; private set; }
    internal ClosePhase Phase { get; set; }
    internal bool Closing => Phase >= ClosePhase.Preparing;
    internal Action<bool, Queue<ulong>>? PrepareShutdown { get; set; }
    internal event Action<JsonElement>? Received;
    internal event Action? Stopped;
    // The terminal may have been drawn since, without any message.
    internal event Action? Drained;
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
        shutdownTimer = queue.CreateTimer();
        shutdownTimer.IsRepeating = true;
        shutdownTimer.Interval = TimeSpan.FromMilliseconds(50);
        shutdownTimer.Tick += (_, _) =>
        {
            if (Phase is < ClosePhase.Saving or ClosePhase.Finished || polling) return;
            AdvanceShutdown();
            Drain();
        };
    }

    private void Schedule()
    {
        if (Interlocked.Exchange(ref dispatched, 1) == 0 &&
            !queue.TryEnqueue(Dispatch))
            Interlocked.Exchange(ref dispatched, 0);
    }

    private void Dispatch()
    {
        Interlocked.Exchange(ref dispatched, 0);
        Drain();
    }

    internal bool Check(int result, [System.Runtime.CompilerServices.CallerMemberName] string method = "")
    {
        if (result == 0) return true;
        if (result == Native.Closed) { Shutdown(flush: false); return false; }
        if (result == Native.Busy) { if (!Closing) Failed?.Invoke("busy"); return false; }
        Native.OutputDebugString($"Terminal host {method} failed ({result})\n");
        if (!Closing) Failed?.Invoke("host");
        return false;
    }

    // Results and events borrow the poll buffer. Only retain cloned data.
    private readonly Dictionary<ulong, (bool Write, Action<JsonElement>? Complete)> pending = new();

    internal bool Send(string operation, ulong view = 0, JsonObject? args = null,
        Action<JsonElement>? complete = null)
        => SendTracked(operation, view, args, complete, out _);

    internal bool SendTracked(string operation, ulong view, JsonObject? args,
        Action<JsonElement>? complete, out ulong id)
    {
        id = 0;
        bool write = operation is "set" or "saveHost" or "deleteHost" or "clearFingerprint" or "deleteCrash" or "deleteKey" or "networkDelete" or "networkLogout";
        if (Closing && !(operation == "set" && Phase == ClosePhase.Preparing)) return false;
        args ??= new JsonObject();
        args["op"] = operation;
        if (view != 0) args["view"] = view;
        using var output = new MemoryStream();
        using (var writer = new Utf8JsonWriter(output)) args.WriteTo(writer);
        return Submit(output.GetBuffer().AsSpan(0, (int)output.Length), write, complete, out id, operation is "open" or "restart");
    }

    internal bool SendBackup(string action, JsonObject? fields, string? password, string? passphrase,
        Action<JsonElement> complete, out ulong id)
    {
        id = 0;
        if (Closing) return false;
        using var command = new BackupCommand(action, fields, password, passphrase);
        return Submit(command.Bytes, action is "apply" or "save" or "configure" or "clear" or "delete" or "upload",
            complete, out id);
    }

    internal bool SaveKey(string method, string name, string source, string passphrase, bool remember,
        Action<JsonElement> complete, bool reuse = false)
    {
        if (Closing) return false;
        var bytes = new ArrayBufferWriter<byte>(checked(512 + (name.Length + source.Length + passphrase.Length) * 6));
        try
        {
            using var writer = new Utf8JsonWriter(bytes);
            writer.WriteStartObject();
            writer.WriteString("op", "saveKey");
            writer.WriteString("name", name);
            writer.WriteString("method", method);
            if (method == "file") writer.WriteString("path", source);
            if (method == "import") writer.WriteString("pem", source);
            writer.WriteString("passphrase", passphrase);
            writer.WriteBoolean("remember", remember);
            if (reuse) writer.WriteBoolean("reuse", true);
            writer.WriteEndObject();
            writer.Flush();
            return Submit(bytes.WrittenSpan, true, complete, out _);
        }
        finally { LoginQuestion.Wipe(bytes); }
    }

    internal bool SaveNetwork(JsonObject args, ReadOnlySpan<char> credential, Action<JsonElement> complete) =>
        SendSecret("networkSave", args, "value", credential, complete);

    // Without a password the saved one stays. An empty one clears it.
    internal bool SaveHost(JsonObject args, string? password, Action<JsonElement> complete) => password == null
        ? Send("saveHost", args: args, complete: complete)
        : SendSecret("saveHost", args, "password", password, complete);

    private bool SendSecret(string op, JsonObject args, string name, ReadOnlySpan<char> secret, Action<JsonElement> complete)
    {
        if (Closing) return false;
        // Large enough to never grow, which would leave a copy behind.
        var bytes = new ArrayBufferWriter<byte>(checked(1024 + 6 * (args.ToJsonString().Length + secret.Length)));
        try
        {
            using var writer = new Utf8JsonWriter(bytes);
            writer.WriteStartObject();
            writer.WriteString("op", op);
            foreach (var field in args)
            {
                writer.WritePropertyName(field.Key);
                if (field.Value == null) writer.WriteNullValue();
                else field.Value.WriteTo(writer);
            }
            writer.WriteString(name, secret);
            writer.WriteEndObject();
            writer.Flush();
            return Submit(bytes.WrittenSpan, true, complete, out _);
        }
        finally { LoginQuestion.Wipe(bytes); }
    }

    internal bool SendPassword(ulong view, LoginQuestion question, ReadOnlySpan<char> password, bool save, Action<JsonElement> complete)
    {
        if (Closing) return false;
        var bytes = new ArrayBufferWriter<byte>(checked(512 + password.Length * 6));
        try
        {
            question.WritePassword(bytes, view, password, save);
            return Submit(bytes.WrittenSpan, false, complete, out _);
        }
        finally { LoginQuestion.Wipe(bytes); }
    }

    internal bool Cancel(ulong id)
    {
        if (Closing || id == 0 || !pending.ContainsKey(id)) return false;
        int status = Native.moke_cancel(handle, id);
        // The completion can already be queued for delivery.
        return status != -2 && Check(status);
    }

    private unsafe bool Submit(ReadOnlySpan<byte> bytes, bool write, Action<JsonElement>? complete, out ulong id, bool opening = false)
    {
        id = ++serial;
        int status;
        fixed (byte* ptr = bytes)
            status = Native.moke_command(handle, id, ptr, (nuint)bytes.Length);
        if (opening && status == Native.Busy)
        {
            if (!Closing) Failed?.Invoke("launch.busy");
            return false;
        }
        if (!Check(status)) return false;
        if (write) ++writes;
        if (write || complete != null) pending.Add(id, (write, complete));
        return true;
    }

    internal unsafe bool Text(ulong view, string value)
    {
        if (Closing || value.Length == 0) return false;
        fixed (char* ptr = value)
        {
            int status = Native.moke_text(handle, view, ptr, (nuint)value.Length);
            return status != Native.Pass && Check(status);
        }
    }

    private unsafe void Drain()
    {
        if (polling || handle == 0) return;
        polling = true;
        long start = System.Diagnostics.Stopwatch.GetTimestamp();
        try
        {
            for (int i = 0; i < 128 && handle != 0; ++i)
            {
                int status;
                nuint length;
                fixed (byte* ptr = buffer)
                    status = Native.moke_poll(handle, ptr, (nuint)buffer.Length, out length);
                if (status is Native.Empty or Native.Busy) return;
                if (status == Native.More) { buffer = new byte[checked((int)length)]; continue; }
                if (status != 0)
                {
                    Native.OutputDebugString($"Terminal poll failed ({status})\n");
                    Shutdown(flush: false);
                    return;
                }
                using var doc = JsonDocument.Parse(buffer.AsMemory(0, (int)length));
                var message = doc.RootElement;
                if (message.Str("event") is "backupHttp" or "backupHttpCancel")
                {
                    var requestId = message.Field("value").Number("request");
                    if (message.Str("event") == "backupHttp") backupHttp.Start(this, requestId);
                    else backupHttp.Cancel(requestId);
                    continue;
                }
                if (message.Str("event") == "pasteConfirm")
                {
                    try { if (!Closing) Received?.Invoke(message); }
                    finally { buffer.AsSpan(0, (int)length).Clear(); }
                    continue;
                }
                if (message.Field("data").Field("url").ValueKind == JsonValueKind.String)
                {
                    try
                    {
                        if (pending.Remove(message.Number("id"), out var authorization) && !Closing)
                            authorization.Complete?.Invoke(message);
                    }
                    finally { buffer.AsSpan(0, (int)length).Clear(); }
                    continue;
                }
                if (message.Str("event") == "stopped")
                {
                    Shutdown(flush: false);
                    Finish(drained: true);
                    return;
                }
                if (message.TryGetProperty("id", out var id) && pending.Remove(id.GetUInt64(), out var request))
                {
                    if (request.Write) --writes;
                    if (!Closing) request.Complete?.Invoke(message);
                    if (Phase == ClosePhase.Saving && writes == 0) AdvanceShutdown();
                }
                else if (!Closing) Received?.Invoke(message);
                // Leave time for layout and keyboard input between batches
                // of directory rows, even when the native queue stays full.
                if (message.Str("event") == "files" &&
                    System.Diagnostics.Stopwatch.GetElapsedTime(start).TotalMilliseconds >= 4) break;
            }
            if (handle != 0) Schedule();
        }
        catch (Exception ex)
        {
            Native.OutputDebugString($"Terminal event error {ex.GetType().Name} {ex.HResult}\n");
            Shutdown(flush: false);
        }
        finally
        {
            polling = false;
            if (!Closing) Drained?.Invoke();
        }
    }

    private void Unregister(bool releaseWake)
    {
        var finished = new ManualResetEvent(false);
        if (!watch.Unregister(finished)) { finished.Dispose(); return; }
        ThreadPool.QueueUserWorkItem(_ =>
        {
            using (finished) finished.WaitOne();
            // If native shutdown timed out, keep its borrowed wake handle alive until exit.
            if (releaseWake) wake.Dispose();
        });
    }

    internal void Shutdown(bool flush = true)
    {
        if (Closing) return;
        Phase = ClosePhase.Preparing;
        backupHttp.Stop();
        started = Environment.TickCount64;
        fallback.Stop();
        shutdownTimer.Start();
        try { PrepareShutdown?.Invoke(flush, detach); }
        catch (Exception ex) { Native.OutputDebugString($"Shutdown preparation {ex.HResult}\n"); }
        Phase = flush && writes > 0 ? ClosePhase.Saving : ClosePhase.Detaching;
        AdvanceShutdown();
        Schedule();
    }

    private void AdvanceShutdown()
    {
        long elapsed = Environment.TickCount64 - started;
        if (Phase == ClosePhase.Saving)
        {
            if (writes > 0 && elapsed < 750) return;
            Phase = ClosePhase.Detaching;
        }
        if (Phase == ClosePhase.Detaching)
        {
            while (detach.TryPeek(out var detachView))
            {
                int status = Native.moke_surface(handle, detachView, 0, 0);
                if (status == Native.Busy && elapsed < 1000) return;
                detach.Dequeue();
                if (status is not (0 or Native.Closed))
                    Native.OutputDebugString($"Surface detach failed ({status})\n");
            }
            Phase = ClosePhase.Stopping;
        }
        if (Phase == ClosePhase.Stopping)
        {
            elapsed = Environment.TickCount64 - started;
            int status = Native.moke_shutdown_for(handle, (uint)Math.Max(0L, shutdownBudget - elapsed));
            if (status != Native.Busy) Phase = ClosePhase.Draining;
            if (status is not (0 or Native.Closed or Native.Busy))
                Native.OutputDebugString($"Terminal shutdown failed ({status})\n");
        }
        if (elapsed >= shutdownBudget) Finish(drained: false);
    }

    private void Finish(bool drained)
    {
        if (Phase == ClosePhase.Finished) return;
        Phase = ClosePhase.Finished;
        shutdownTimer.Stop();
        pending.Clear();
        // Destroy can fail after consuming the native allocation. Never reuse its address.
        nint owned = handle;
        handle = 0;
        bool released = false;
        try
        {
            if (drained) released = Native.moke_destroy(owned) == 0;
            if (!released) Native.OutputDebugString("Terminal host cleanup incomplete\n");
        }
        finally
        {
            Destroyed = released;
            Unregister(released);
            Stopped?.Invoke();
        }
    }
}
