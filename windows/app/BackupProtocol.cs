// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

#nullable enable
using System.Buffers;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace MokeTerminal;

// Never put a password in a JSON node. Allocate once so that growing a
// writer cannot leave a second buffer containing the credential.
internal sealed class BackupCommand : IDisposable
{
    private readonly ArrayBufferWriter<byte> bytes;
    internal ReadOnlySpan<byte> Bytes => bytes.WrittenSpan;
    internal static bool LongEnough(string value) => value.EnumerateRunes().Count() >= 8;

    internal BackupCommand(string action, JsonObject? fields, string? password, string? passphrase)
    {
        bytes = new ArrayBufferWriter<byte>(checked(1024 + 6 * ((fields?.ToJsonString().Length ?? 0)
            + (password?.Length ?? 0) + (passphrase?.Length ?? 0))));
        try
        {
            using var writer = new Utf8JsonWriter(bytes);
            writer.WriteStartObject();
            writer.WriteString("op", "backup");
            writer.WriteString("action", action);
            writer.WriteBoolean("zh", Strings.Language == "zh");
            if (fields != null)
                foreach (var field in fields)
                {
                    writer.WritePropertyName(field.Key);
                    if (field.Value == null) writer.WriteNullValue();
                    else field.Value.WriteTo(writer);
                }
            if (password != null) writer.WriteString("password", password.AsSpan());
            if (passphrase != null) writer.WriteString("passphrase", passphrase.AsSpan());
            writer.WriteEndObject();
            writer.Flush();
        }
        catch
        {
            Dispose();
            throw;
        }
    }

    public void Dispose() => LoginQuestion.Wipe(bytes);
}

internal sealed class BackupResponse : IDisposable
{
    internal ArrayBufferWriter<byte> Metadata { get; private set; } = new(64);
    internal byte[] Bytes { get; private set; } = [];
    internal int Length { get; private set; }

    internal async Task<bool> Read(Stream stream, int limit, CancellationTokenSource time, TimeSpan stall)
    {
        while (true)
        {
            if (Bytes.Length == Length)
            {
                // One byte beyond the cap distinguishes a full reply from an oversized one.
                int capacity = Math.Min(limit + 1, Math.Max(32 * 1024, Length * 2));
                var next = new byte[capacity];
                Bytes.CopyTo(next, 0);
                CryptographicOperations.ZeroMemory(Bytes);
                Bytes = next;
            }
            time.CancelAfter(stall);
            int count = await stream.ReadAsync(Bytes.AsMemory(Length), time.Token);
            if (count == 0) return true;
            Length += count;
            if (Length > limit) return false;
        }
    }

    internal void Complete(int status, string? tag, string? location)
    {
        Metadata = new(checked(512 + 6 * ((tag?.Length ?? 0) + (location?.Length ?? 0))));
        using var writer = new Utf8JsonWriter(Metadata);
        writer.WriteStartObject();
        writer.WriteNumber("status", status);
        if (!string.IsNullOrEmpty(tag)) writer.WriteString("etag", tag);
        if (!string.IsNullOrEmpty(location)) writer.WriteString("location", location);
        writer.WriteEndObject();
        writer.Flush();
        if (Metadata.WrittenCount > 65536) throw new InvalidDataException();
    }

    internal void Fail(string error)
    {
        Dispose();
        Metadata = new(512);
        using var writer = new Utf8JsonWriter(Metadata);
        writer.WriteStartObject();
        writer.WriteString("error", error);
        writer.WriteEndObject();
    }

    public void Dispose()
    {
        LoginQuestion.Wipe(Metadata);
        CryptographicOperations.ZeroMemory(Bytes);
        Bytes = [];
        Length = 0;
    }
}
