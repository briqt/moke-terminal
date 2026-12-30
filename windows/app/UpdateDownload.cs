// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Runtime.InteropServices;
using System.Text.Json;
using System.Text.Json.Nodes;
using Windows.Networking.Connectivity;
using Microsoft.Win32;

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
internal sealed class UpdateDownload(string name, JsonElement request, byte[] evidence)
{
    private const string Registration = @"Software\Microsoft\Windows\CurrentVersion\Uninstall\com.mokelabs.terminal_is1";
    internal static readonly string Root = Path.TrimEndingDirectorySeparator(AppContext.BaseDirectory);
    private static readonly string Cache = Path.Combine(Root, "update");
    private static readonly string RetryCache = Path.Combine(Root, "update-cache");
    private string folder = Cache;
    internal string PathName => Path.Combine(folder, name);

    private static bool Registered()
    {
        try
        {
            using var key = Registry.CurrentUser.OpenSubKey(Registration);
            return key?.GetValue("InstallLocation") is string location && Path.IsPathFullyQualified(location) &&
                string.Equals(Path.TrimEndingDirectorySeparator(Path.GetFullPath(location)), Root,
                              StringComparison.OrdinalIgnoreCase) && File.Exists(Path.Combine(Root, "moke.files"));
        }
        catch (Exception) { return false; }
    }

    internal static bool Allowed => !Environment.IsPrivilegedProcess && Registered() &&
        File.Exists(Path.Combine(Root, "unins000.exe"));

    // A shortcut can open the first ready window just as setup starts its own child.
    // The staged version and ticket identify the exchange, regardless of the command line.
    internal static void Ready(string version)
    {
        try
        {
            var marker = Path.Combine(Root, "update.pending");
            var old = Path.Combine(Root, "old");
            var stage = Path.Combine(Root, "new");
            if (!File.Exists(marker) || !Registered() || !Plain(marker) || new FileInfo(marker).Length > 256 ||
                !Directory.Exists(old) || !Plain(old) || File.Exists(Path.Combine(stage, "MokeTerminal.exe"))) return;
            var lines = File.ReadAllLines(marker);
            if (lines.Length != 2 || lines[0] != version || !Guid.TryParseExact(lines[1], "N", out var ticket)) return;
            if (EventWaitHandle.TryOpenExisting($"com.mokelabs.terminal.update.{ticket:N}.ready", out var ready))
            {
                using (ready) ready.Set();
            }

            // With no installer present the exchange completed but registration or cleanup
            // was interrupted. Hold the setup mutex until both are done.
            using var setup = new Mutex(false, "com.mokelabs.terminal.setup", out bool alone);
            if (!alone || Environment.IsPrivilegedProcess || !File.Exists(marker) || !Registered()) return;
            if (Directory.Exists(stage) && !Plain(stage)) return;
            using var key = Registry.CurrentUser.OpenSubKey(Registration, true);
            if (key == null) return;
            key.SetValue("DisplayVersion", version, RegistryValueKind.String);
            Directory.Delete(old, true);
            if (Directory.Exists(stage)) Directory.Delete(stage, true);
            File.Delete(marker);
        }
        catch (Exception) { } // A later launch can retry while the marker remains.
    }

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
        return new(answer.Str("file"), transfer, System.Text.Encoding.UTF8.GetBytes(question.ToJsonString()));
    }

    internal sealed class CacheConflict : IOException { }

    // A foreign file or a non-empty directory is not ours to remove. A manual retry
    // can use the secondary cache without overwriting it.
    private bool Blocked()
    {
        if (File.Exists(folder) || (Directory.Exists(folder) && !Plain(folder))) return true;
        if (File.Exists(PathName) && !Plain(PathName)) return true;
        if (!Directory.Exists(PathName)) return false;
        try { if (Plain(PathName)) Directory.Delete(PathName, false); }
        catch (IOException) { }
        return true;
    }

    internal void SelectCache(bool retry)
    {
        if (!Blocked()) return;
        if (!retry) throw new CacheConflict();
        folder = RetryCache;
        if (Blocked()) throw new CacheConflict();
    }

    private static bool Plain(string file) => (File.GetAttributes(file) & FileAttributes.ReparsePoint) == 0;

    internal static void Clean(string? keep = null)
    {
        if (!Allowed) return;
        foreach (var directory in new[] { Cache, RetryCache })
        {
            try
            {
                if (!Directory.Exists(directory) || !Plain(directory)) continue;
                foreach (var file in Directory.EnumerateFiles(directory))
                {
                    try
                    {
                        string leaf = Path.GetFileName(file);
                        if (file != keep && Plain(file) &&
                            ((leaf.StartsWith("moke-terminal-v", StringComparison.OrdinalIgnoreCase) &&
                              leaf.EndsWith("-setup.exe", StringComparison.OrdinalIgnoreCase)) ||
                             (leaf.EndsWith(".part", StringComparison.OrdinalIgnoreCase) &&
                              Guid.TryParseExact(Path.GetFileNameWithoutExtension(leaf), "N", out _))))
                            File.Delete(file);
                    }
                    catch (Exception) { } // One open file must not prevent the other removals.
                }
                if (keep == null) Directory.Delete(directory, false);
            }
            catch (Exception) { } // The next timer tick tries again.
        }
    }

    internal void Remove()
    {
        try { if (Allowed && Plain(folder) && File.Exists(PathName)) File.Delete(PathName); }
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
        if (!Allowed || !Plain(folder) || !Plain(PathName)) throw new IOException();
        var file = new FileStream(PathName, FileMode.Open, FileAccess.Read, FileShare.Read, 65536, true);
        try { await Verify(file, null, stop); return file; }
        catch { file.Dispose(); throw; }
    }

    internal async Task<bool> Cached(CancellationToken stop)
    {
        if (!File.Exists(PathName)) return false;
        try { using var file = await Open(stop); return true; }
        catch (IOException) { return false; }
        catch (InvalidDataException) { Remove(); return false; }
    }

    internal async Task Fetch(CancellationToken stop)
    {
        stop.ThrowIfCancellationRequested();
        if (!Allowed) throw new UnauthorizedAccessException();
        Directory.CreateDirectory(folder);
        if (!Plain(folder)) throw new IOException();
        string part = Path.Combine(folder, $"{Guid.NewGuid():N}.part");
        try
        {
            using var time = CancellationTokenSource.CreateLinkedTokenSource(stop);
            time.CancelAfter(TimeSpan.FromMinutes(5));
            using var filter = UpdateClient.Filter();
            using var client = new Windows.Web.Http.HttpClient(filter);
            using var response = await UpdateClient.Send(client, request, time.Token);
            if ((int)response.StatusCode != 200 ||
                response.Content.Headers.ContentLength is ulong length && length != request.Number("limit"))
                throw new InvalidDataException();
            using var input = (await response.Content.ReadAsInputStreamAsync().AsTask(time.Token)).AsStreamForRead();
            using (var output = new FileStream(part, FileMode.CreateNew, FileAccess.Write, FileShare.None, 65536, true))
                await Verify(input, output, time.Token);
            time.Token.ThrowIfCancellationRequested();
            File.Move(part, PathName, true);
        }
        finally { File.Delete(part); }
    }
}
