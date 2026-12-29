// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

#nullable enable
using System.Text.Json;

namespace MokeTerminal;

internal static class Protocol
{
    internal static JsonElement Field(this JsonElement item, string key)
        => item.ValueKind == JsonValueKind.Object && item.TryGetProperty(key, out var value) ? value : default;
    internal static string Str(this JsonElement item, string key)
        => item.Field(key) is { ValueKind: JsonValueKind.String } value ? value.GetString()! : "";
    internal static int Int(this JsonElement item, string key, int fallback = 0)
        => item.Field(key) is { ValueKind: JsonValueKind.Number } value && value.TryGetInt32(out int n) ? n : fallback;
    internal static ulong Number(this JsonElement item, string key)
        => item.Field(key) is { ValueKind: JsonValueKind.Number } value && value.TryGetUInt64(out ulong n) ? n : 0;
    internal static bool Flag(this JsonElement item, string key)
        => item.Field(key).ValueKind == JsonValueKind.True;
    internal static bool Ok(this JsonElement result) => result.Str("status") == "ok";

    // A drop can lose its target while the worker is preparing the paths.
    internal static string? FileDropError(this JsonElement result)
    {
        if (result.Str("status") != "error") return null;
        var code = result.Str("code");
        return code is "stale" or "missing" ? null : code;
    }
}
