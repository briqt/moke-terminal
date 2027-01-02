// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Diagnostics;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace MokeTerminal;

// In here these go before the names that .NET has for its own client.
using Windows.Web.Http;
using Windows.Web.Http.Filters;

// Asks about releases with the HTTP client of the system, which knows its proxy. What to ask, and
// what the answers mean, is up to the library.
internal static class UpdateClient
{
    private static readonly TimeSpan Patience = TimeSpan.FromSeconds(12);

    // Goes on until there is nothing more to ask. All requests share the time, or each has its own.
    internal static async Task<JsonElement> Ask(JsonObject question, bool shared, CancellationToken stop,
        Action<JsonElement>? progress = null)
    {
        var replies = new JsonArray();
        question["replies"] = replies;
        var waited = Stopwatch.StartNew();
        while (true)
        {
            var answer = await Task.Run(() => Native.Update(question), stop);
            if (answer.Field("request") is not { ValueKind: JsonValueKind.Object } request) return answer;
            progress?.Invoke(answer);
            using var time = CancellationTokenSource.CreateLinkedTokenSource(stop);
            var left = shared ? Patience - waited.Elapsed : Patience;
            time.CancelAfter(left > TimeSpan.Zero ? left : TimeSpan.Zero);
            replies.Add((JsonNode)await Fetch(request, time.Token, stop));
        }
    }

    internal static HttpBaseProtocolFilter Filter()
    {
        var filter = new HttpBaseProtocolFilter
        {
            AllowUI = false, AllowAutoRedirect = false, CookieUsageBehavior = HttpCookieUsageBehavior.NoCookies
        };
        filter.CacheControl.ReadBehavior = HttpCacheReadBehavior.NoCache;
        filter.CacheControl.WriteBehavior = HttpCacheWriteBehavior.NoCache;
        return filter;
    }

    internal static async Task<HttpResponseMessage> Send(HttpClient client, JsonElement request, CancellationToken stop)
    {
        var address = new Uri(request.Str("url"));
        int left = request.Int("redirects");
        while (true)
        {
            if (address.Scheme != Uri.UriSchemeHttps || address.UserInfo.Length != 0) throw new InvalidDataException();
            using var message = new HttpRequestMessage(HttpMethod.Get, address);
            message.Headers.UserAgent.TryParseAdd(request.Str("userAgent"));
            if (request.Str("accept") is { Length: > 0 } accept) message.Headers.Accept.TryParseAdd(accept);
            var response = await client.SendRequestAsync(message, HttpCompletionOption.ResponseHeadersRead).AsTask(stop);
            if (!request.Flag("follow") || (int)response.StatusCode is < 300 or >= 400) return response;
            using (response)
            {
                if (left-- <= 0 || response.Headers.Location is not { } to) throw new InvalidDataException();
                address = new Uri(address, to);
            }
        }
    }

    private static async Task<JsonObject> Fetch(JsonElement request, CancellationToken time, CancellationToken stop)
    {
        static JsonObject Missing(string reason) => new() { ["missing"] = reason };
        bool follow = request.Flag("follow");
        try
        {
            // Nothing of it stays on the computer, and nothing is sent that the request does not name.
            using var filter = Filter();
            using var client = new HttpClient(filter);
            var address = new Uri(request.Str("url"));
            using var response = await Send(client, request, time);
            string text = "";
            if (!follow) text = response.Headers.Location is { } to ? new Uri(address, to).AbsoluteUri : "";
            else if (response.IsSuccessStatusCode) text = await Read(response.Content, (long)request.Number("limit"), time);
            return new() { ["status"] = (int)response.StatusCode, ["text"] = text };
        }
        catch (OperationCanceledException)
        {
            stop.ThrowIfCancellationRequested();
            return Missing("timeout");
        }
        catch (Exception e)
        {
            return Missing(unchecked((uint)e.HResult) switch
            {
                0x80072EE2 => "timeout",
                _ when CertificateError(e) => "certificate",
                _ => "network"
            });
        }
    }

    // Certificate date, name, issuer, policy, validity or revocation.
    internal static bool CertificateError(Exception e) => unchecked((uint)e.HResult) is
        0x80072F05 or 0x80072F06 or 0x80072F0D or 0x80072F17 or 0x80072F89 or 0x80072F8A;

    // Empty if there is more than the limit or it is no text.
    private static async Task<string> Read(IHttpContent content, long limit, CancellationToken time)
    {
        if (content.Headers.ContentLength > (ulong)limit) return "";
        using var input = (await content.ReadAsInputStreamAsync().AsTask(time)).AsStreamForRead();
        using var data = new MemoryStream();
        var part = new byte[32 * 1024];
        for (int count; (count = await input.ReadAsync(part, time)) > 0;)
        {
            if (data.Length + count > limit) return "";
            data.Write(part, 0, count);
        }
        try { return new UTF8Encoding(false, true).GetString(data.GetBuffer(), 0, (int)data.Length); }
        catch (DecoderFallbackException) { return ""; }
    }
}
