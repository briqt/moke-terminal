// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

#nullable enable
using System.Buffers;
using System.Globalization;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace MokeTerminal;

internal sealed record SavedHost(string Id, string Revision, string Name, string Group,
    string Address, int Port, string User, long Last)
{
    internal string Label => Name.Length == 0 ? Address : Name;
    internal string Target => Endpoint(User, Address, Port, false);

    internal static string Endpoint(string user, string address, int port, bool showPort)
    {
        if (address.Contains(':') && !address.StartsWith('[')) address = $"[{address}]";
        return $"{user}@{address}" + (showPort || port != 22 ? $":{port}" : "");
    }

    internal static SavedHost? Read(JsonElement item)
    {
        if (item.Str("source") != "saved" || item.Str("auth") != "password" ||
            item.Str("id").Length == 0 || item.Str("revision").Length == 0 ||
            item.Int("port") is < 1 or > 65535 || item.Str("user").Length == 0 ||
            item.Str("address").Length == 0) return null;
        long last = item.Field("last") is { ValueKind: JsonValueKind.Number } time &&
            time.TryGetInt64(out long value) ? value : 0;
        return new(item.Str("id"), item.Str("revision"), item.Str("name"), item.Str("group"),
            item.Str("address"), item.Int("port"), item.Str("user"), last);
    }

    // A label edit preserves the connection. A new destination with the same ID does not.
    internal bool SameEndpoint(SavedHost? other) => other != null && Id == other.Id &&
        User == other.User && Address == other.Address && Port == other.Port;

    internal JsonObject Reference() => new() { ["source"] = "saved", ["id"] = Id, ["revision"] = Revision };

    // Rust validates the complete record. Catch incomplete fields before sending, especially
    // ports that cannot be represented as a JSON integer.
    internal static string? Draft(SavedHost? original, string name, string group, string user,
        string address, string port, out JsonObject args)
    {
        args = original?.Reference() ?? new();
        user = user.Trim();
        address = address.Trim();
        if (user.Length == 0 || user.Any(char.IsControl)) return "user";
        if (address.Length == 0 || address.Any(c => char.IsWhiteSpace(c) || c is '/' or '\\' or '@' or '\0'))
            return "address";
        if (!ushort.TryParse(port.Trim(), NumberStyles.None, CultureInfo.InvariantCulture, out ushort number)
            || number == 0) return "port";
        args["name"] = name.Trim();
        args["group"] = group.Trim();
        args["user"] = user;
        args["address"] = address;
        args["port"] = (int)number;
        return null;
    }
}

internal sealed record LoginQuestion(ulong Attempt, ulong Ask, bool Trust, string Target,
    string Algorithm, string Fingerprint)
{
    // Write directly into a single caller-owned buffer. No password node, log or callback.
    internal void WritePassword(ArrayBufferWriter<byte> bytes, ulong view, ReadOnlySpan<char> value)
    {
        if (Trust) throw new InvalidOperationException();
        using var writer = new Utf8JsonWriter(bytes);
        writer.WriteStartObject();
        writer.WriteString("op", "answer");
        writer.WriteNumber("view", view);
        writer.WriteNumber("attempt", Attempt);
        writer.WriteNumber("ask", Ask);
        writer.WriteString("value", value);
        writer.WriteEndObject();
        writer.Flush();
    }
}

// One instance per remote view. Command identifies a cancellable open or restart.
// Attempt and ask come from the server-side flow and never double as command IDs.
internal sealed class Connection(SavedHost target)
{
    internal SavedHost Target { get; } = target;
    internal ulong Command { get; private set; }
    internal ulong Attempt { get; private set; }
    internal LoginQuestion? Question { get; private set; }
    internal bool Cancelling { get; private set; }
    internal string Stage { get; private set; } = "connecting";
    internal string Error { get; private set; } = "";
    internal ulong ServerQuestion { get; private set; }
    internal bool AcceptsInput => !Cancelling && Question == null &&
        (Stage == "ready" || (Stage == "asking" && ServerQuestion != 0));

    internal JsonObject PasteTarget() => new() { ["attempt"] = Attempt, ["question"] = ServerQuestion };
    private ulong previous;
    private readonly HashSet<ulong> seenQuestions = [];

    internal void Begin(ulong command)
    {
        Command = command;
        previous = Attempt;
        seenQuestions.Clear();
        ServerQuestion = 0;
        Question = null;
        Cancelling = false;
        Error = "";
        Stage = "connecting";
    }

    internal void Cancel()
    {
        Cancelling = true;
        Question = null;
    }

    internal void Complete(JsonElement result)
    {
        Command = 0;
        Question = null;
        Cancelling = false;
        ServerQuestion = 0;
        if (result.Ok())
        {
            if (Stage == "asking") Stage = "opening";
            return; // Only a ready session snapshot enables ordinary input.
        }
        Stage = "disconnected";
        if (result.Str("status") == "cancelled") Error = "cancelled";
        else if (result.Str("code") is { Length: > 0 } code) Error = code;
        else if (Error.Length == 0) Error = "connect";
    }

    private bool SelectAttempt(ulong attempt)
    {
        if (attempt == 0 || attempt == previous) return false;
        if (attempt == Attempt) return true;
        if (Attempt != previous) return false;
        Attempt = attempt;
        Question = null;
        return true;
    }

    internal bool Snapshot(JsonElement value)
    {
        if (value.Str("source") != "saved" || value.Str("host") != Target.Id ||
            !SelectAttempt(value.Number("attempt"))) return false;
        var stage = value.Str("stage");
        if (value.Str("phase") is "failed" or "ended") stage = "disconnected";
        if (stage == "disconnected")
        {
            if (value.Str("reason") is { Length: > 0 } reason) Error = reason;
            Question = null;
        }
        else if (stage is "ready" or "asking" or "opening") Question = null;
        ServerQuestion = stage == "asking" ? value.Number("question") : 0;
        Stage = stage;
        return true;
    }

    internal bool Prompt(JsonElement value)
    {
        var kind = value.Str("kind");
        ulong ask = value.Number("ask");
        if (Command == 0 || Cancelling || Attempt == previous || value.Number("attempt") != Attempt ||
            Stage is "disconnected" or "ready" || ask == 0 || kind is not ("trust" or "password") ||
            value.Str("address") != Target.Address || value.Int("port") != Target.Port ||
            value.Str("user") != Target.User ||
            (kind == "trust" && (value.Str("algorithm").Length == 0 || value.Str("fingerprint").Length == 0))) return false;
        if (!seenQuestions.Add(ask)) return false;
        Stage = kind == "trust" ? "trust" : "login";
        ServerQuestion = 0;
        Question = new(Attempt, ask, kind == "trust",
            SavedHost.Endpoint(Target.User, Target.Address, Target.Port, true),
            value.Str("algorithm"), value.Str("fingerprint"));
        return true;
    }

    internal bool Dismiss(ulong attempt, ulong ask)
    {
        if (Question == null || Question.Attempt != attempt || Question.Ask != ask) return false;
        Question = null;
        return true;
    }
}
