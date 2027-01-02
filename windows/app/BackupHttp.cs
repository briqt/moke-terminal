// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text.Json;

namespace MokeTerminal;

using Windows.Web.Http;

internal static unsafe partial class Native
{
    [LibraryImport(Dll)]
    internal static partial int moke_backup_bytes(nint host, ulong request, uint part, byte* output, nuint capacity, out nuint size);

    [LibraryImport(Dll)]
    internal static partial int moke_backup_reply(nint host, ulong request, byte* json, nuint length, byte* body, nuint bytes);
}

// The native host is apartment-bound. Only buffer exchange and cancellation
// bookkeeping run there. Even a very slow server must leave the window usable.
internal sealed class BackupHttp
{
    private const int Limit = 32 * 1024 * 1024;
    private readonly Dictionary<ulong, CancellationTokenSource> active = [];

    internal void Cancel(ulong id)
    {
        if (active.TryGetValue(id, out var stop)) stop.Cancel();
    }

    internal void Stop()
    {
        foreach (var stop in active.Values) stop.Cancel();
    }

    private static unsafe byte[]? Take(nint host, ulong id, uint part)
    {
        int status = Native.moke_backup_bytes(host, id, part, null, 0, out nuint size);
        if (status == 0 && size == 0) return [];
        if (status != Native.More) return null;
        if (size > Limit) throw new InvalidDataException();
        byte[] data = new byte[(int)size];
        fixed (byte* p = data)
            if (Native.moke_backup_bytes(host, id, part, p, size, out nuint used) == 0 && used == size)
                return data;
        CryptographicOperations.ZeroMemory(data);
        return null;
    }

    private static unsafe void Reply(nint host, ulong id, BackupResponse data)
    {
        fixed (byte* json = data.Metadata.WrittenSpan)
        fixed (byte* body = data.Bytes)
            Native.moke_backup_reply(host, id, json, (nuint)data.Metadata.WrittenCount, body, (nuint)data.Length);
    }

    internal async void Start(Host host, ulong id)
    {
        if (id == 0 || host.Closing || active.ContainsKey(id)) return;
        using var stop = new CancellationTokenSource();
        active.Add(id, stop);
        byte[]? headers = null, body = null;
        using var response = new BackupResponse();
        try
        {
            headers = Take(host.Handle, id, 0);
            if (headers == null) return;
            body = Take(host.Handle, id, 1);
            if (body == null) return;
            await Task.Run(() => Exchange(headers, body, response, stop.Token), stop.Token);
        }
        catch (OperationCanceledException) when (stop.IsCancellationRequested) { return; }
        catch (Exception e) { response.Fail(UpdateClient.CertificateError(e) ? "Certificate" : "Network"); }
        finally
        {
            if (headers != null) CryptographicOperations.ZeroMemory(headers);
            if (body != null) CryptographicOperations.ZeroMemory(body);
            active.Remove(id);
        }
        // An expired request has no other delivery path, even if cancellation
        // and the final network packet became ready together.
        if (!host.Closing && !stop.IsCancellationRequested) Reply(host.Handle, id, response);
    }

    private sealed class Progress(CancellationTokenSource time) : IProgress<HttpProgress>
    {
        private ulong sent, received;
        public void Report(HttpProgress value)
        {
            if (value.Retries != 0) { time.Cancel(); return; }
            if (sent == value.BytesSent && received == value.BytesReceived) return;
            (sent, received) = (value.BytesSent, value.BytesReceived);
            time.CancelAfter(Stall);
        }
    }

    private static readonly TimeSpan Stall = TimeSpan.FromSeconds(60);

    // Keep wire bytes out of command JSON and out of the update client's
    // history of replies. The shared implementation handles every redirect.
    internal static async Task Exchange(byte[] header, byte[] body, BackupResponse reply, CancellationToken stop)
    {
        using var filter = UpdateClient.Filter();
        filter.UseProxy = true;
        using var client = new HttpClient(filter);
        using var time = CancellationTokenSource.CreateLinkedTokenSource(stop);
        using var json = JsonDocument.Parse(header);
        var request = json.RootElement;
        var address = new Uri(request.Str("url"), UriKind.Absolute);
        string method = request.Str("method");
        if (address.Scheme != Uri.UriSchemeHttps || address.UserInfo.Length != 0 ||
            method is not ("GET" or "PROPFIND" or "MKCOL" or "PUT" or "DELETE"))
            throw new InvalidDataException();
        using var message = new HttpRequestMessage(new HttpMethod(method), address);
        using var input = new MemoryStream(body, writable: false);
        if (method is "PUT" or "PROPFIND") message.Content = new HttpStreamContent(input.AsInputStream());
        int limit = (int)Math.Min((ulong)Limit, request.Number("limit"));
        foreach (var field in request.Field("headers").EnumerateObject())
        {
            string name = field.Name;
            string value = field.Value.GetString() ?? throw new InvalidDataException();
            if (value.Contains('\r') || value.Contains('\n')) throw new InvalidDataException();
            bool added = name.Equals("Content-Type", StringComparison.OrdinalIgnoreCase)
                ? message.Content != null && message.Content.Headers.TryAppendWithoutValidation(name, value)
                : message.Headers.TryAppendWithoutValidation(name, value);
            if (!added) throw new InvalidDataException();
        }
        CryptographicOperations.ZeroMemory(header);
        time.CancelAfter(Stall);
        using var response = await client.SendRequestAsync(message, HttpCompletionOption.ResponseHeadersRead)
            .AsTask(time.Token, new Progress(time));
        message.Headers.Clear();
        message.Content?.Headers.Clear();
        int status = (int)response.StatusCode;
        if ((method == "GET" && status == 200) || (method == "PROPFIND" && status == 207))
        {
            var length = response.Content.Headers.ContentLength;
            if (length > (ulong)limit) { reply.Fail("TooLarge"); return; }
            time.CancelAfter(Stall);
            using var stream = (await response.Content.ReadAsInputStreamAsync().AsTask(time.Token)).AsStreamForRead();
            if (!await reply.Read(stream, limit, time, Stall)) { reply.Fail("TooLarge"); return; }
        }
        response.Headers.TryGetValue("ETag", out var tag);
        response.Headers.TryGetValue("Location", out var location);
        reply.Complete(status, tag, location);
    }
}
