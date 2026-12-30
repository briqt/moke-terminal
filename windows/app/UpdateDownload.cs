// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Runtime.InteropServices;
using System.Text.Json;
using System.Text.Json.Nodes;
using Windows.Networking.Connectivity;
using Windows.Web.Http.Filters;

namespace MokeTerminal;

internal static unsafe partial class Native
{
    [LibraryImport(Dll)] private static partial nint moke_download_begin(byte* data, nuint length);
    [LibraryImport(Dll)] private static partial int moke_download_chunk(nint state, byte* data, nuint length);
    [LibraryImport(Dll)] internal static partial int moke_download_end(nint state);

    internal static nint BeginDownload(byte[] evidence)
    {
        fixed (byte* p = evidence) return moke_download_begin(p, (nuint)evidence.Length);
    }

    internal static bool AcceptDownload(nint state, byte[] buffer, int count)
    {
        fixed (byte* p = buffer) return moke_download_chunk(state, p, (nuint)count) == 0;
    }
}

// Only a verified package with its original, signed evidence may be handed to setup.
internal sealed class UpdateDownload(string path, JsonElement request, byte[] evidence)
{
    internal static readonly string Root = AppContext.BaseDirectory;
    private static readonly string Cache = Path.Combine(Root, "update");
    internal static bool Allowed => !Environment.IsPrivilegedProcess && File.Exists(Path.Combine(Root, "unins000.exe"));
    internal string PathName => path;

    internal static bool Metered()
    {
        try
        {
            var cost = NetworkInformation.GetInternetConnectionProfile()?.GetConnectionCost();
            return cost == null || cost.NetworkCostType != NetworkCostType.Unrestricted ||
                   cost.Roaming || cost.OverDataLimit || cost.ApproachingDataLimit;
        }
        catch (Exception) { return true; }
    }

    internal static async Task<UpdateDownload?> Locate(string tag, string current, CancellationToken stop)
    {
        var question = new JsonObject { ["ask"] = "package", ["tag"] = tag, ["current"] = current };
        var answer = await UpdateClient.Ask(question, false, stop);
        if (answer.Field("transfer") is not { ValueKind: JsonValueKind.Object } transfer) return null;
        return new(Path.Combine(Cache, answer.Str("file")), transfer, System.Text.Encoding.UTF8.GetBytes(question.ToJsonString()));
    }

    private static bool Plain(string file) => (File.GetAttributes(file) & FileAttributes.ReparsePoint) == 0;
    internal static void Clean(string? keep = null)
    {
        try
        {
            if (!Allowed || !Directory.Exists(Cache) || !Plain(Cache)) return;
            foreach (var file in Directory.EnumerateFiles(Cache, "moke-terminal-v*-setup.exe"))
                if (file != keep && Plain(file)) File.Delete(file);
            foreach (var part in Directory.EnumerateFiles(Cache, "*.part"))
                if (Guid.TryParseExact(Path.GetFileNameWithoutExtension(part), "N", out _) && Plain(part))
                    File.Delete(part);
            if (keep == null) Directory.Delete(Cache, false);
        }
        catch (Exception) { } // A running setup can still have the file open.
    }

    internal void Remove()
    {
        try { if (Allowed && Plain(Cache) && File.Exists(path)) File.Delete(path); }
        catch (Exception) { }
    }

    private async Task Verify(Stream input, Stream? output, CancellationToken stop)
    {
        nint state = Native.BeginDownload(evidence);
        if (state == 0) throw new InvalidDataException();
        int result;
        try
        {
            var block = new byte[64 * 1024];
            for (int count; (count = await input.ReadAsync(block, stop)) != 0;)
            {
                if (!Native.AcceptDownload(state, block, count)) throw new InvalidDataException();
                if (output != null) await output.WriteAsync(block.AsMemory(0, count), stop);
            }
        }
        finally { result = Native.moke_download_end(state); }
        if (result != 0) throw new InvalidDataException();
    }

    internal async Task<FileStream> Open(CancellationToken stop)
    {
        if (!Allowed || !Plain(Cache) || !Plain(path)) throw new IOException();
        var file = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read, 65536, true);
        try { await Verify(file, null, stop); return file; }
        catch { file.Dispose(); throw; }
    }

    internal async Task<bool> Cached(CancellationToken stop)
    {
        if (!File.Exists(path)) return false;
        try { using var file = await Open(stop); return true; }
        catch (IOException) { return false; }
        catch (InvalidDataException) { Remove(); return false; }
    }

    internal async Task Fetch(CancellationToken stop)
    {
        stop.ThrowIfCancellationRequested();
        if (!Allowed) throw new UnauthorizedAccessException();
        Directory.CreateDirectory(Cache);
        if (!Plain(Cache)) throw new IOException();
        string part = Path.Combine(Cache, $"{Guid.NewGuid():N}.part");
        try
        {
            using var time = CancellationTokenSource.CreateLinkedTokenSource(stop);
            time.CancelAfter(TimeSpan.FromMinutes(5));
            using var filter = UpdateClient.Filter(true);
            using var client = new Windows.Web.Http.HttpClient(filter);
            using var message = new Windows.Web.Http.HttpRequestMessage(Windows.Web.Http.HttpMethod.Get, new Uri(request.Str("url")));
            message.Headers.UserAgent.TryParseAdd(request.Str("userAgent"));
            using var response = await client.SendRequestAsync(message, Windows.Web.Http.HttpCompletionOption.ResponseHeadersRead).AsTask(time.Token);
            if ((int)response.StatusCode != 200 ||
                response.Content.Headers.ContentLength is ulong length && length != request.Number("limit"))
                throw new InvalidDataException();
            using var input = (await response.Content.ReadAsInputStreamAsync().AsTask(time.Token)).AsStreamForRead();
            using (var output = new FileStream(part, FileMode.CreateNew, FileAccess.Write, FileShare.None, 65536, true))
                await Verify(input, output, time.Token);
            time.Token.ThrowIfCancellationRequested();
            File.Move(part, path, true);
        }
        finally { File.Delete(part); }
    }
}
