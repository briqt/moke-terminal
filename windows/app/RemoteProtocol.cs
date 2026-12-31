// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

#nullable enable
using System.Buffers;
using System.Globalization;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace MokeTerminal;

internal sealed record OpenChoice(string Source, string Key)
{
    internal static OpenChoice Shell(string id) => new("shell", id);
    internal static OpenChoice For(RemoteHost host) => new(host.Source, host.Config ? host.Name : host.Id);
    internal static OpenChoice Read(JsonElement value) =>
        value.Str("sshConfig") is { Length: > 0 } alias ? new("config", alias) :
        value.Str("host") is { Length: > 0 } id ? new("saved", id) :
        Shell(value.ValueKind == JsonValueKind.String ? value.GetString()! : "");

    /// <summary>An alias may be any name of its entry, or stand for a saved host that leads to the same place.</summary>
    internal bool Names(RemoteHost host) => For(host) == this || Source == "config" && host.Aliases.Split(", ").Contains(Key);

    /// <summary>Whether the lists no longer have this host. A list that is null was not read, so nobody knows.</summary>
    internal bool Gone(List<RemoteHost>? saved, List<RemoteHost>? configuration) =>
        Source != "shell" && saved != null && !saved.Exists(Names) &&
        (Source == "saved" || configuration != null && !configuration.Exists(Names));

    internal JsonNode? Patch() => Source switch
    {
        "config" => new JsonObject { ["sshConfig"] = Key },
        "saved" => new JsonObject { ["host"] = Key },
        _ => Key == "" ? null : JsonValue.Create(Key)
    };
}

internal sealed record RemoteHost(string Id, string Revision, string Name, string Group,
    string Address, int Port, string User, long Last)
{
    internal string Source { get; init; } = "saved";
    internal OpenChoice? Lookup { get; init; }
    internal string Route { get; init; } = "";
    internal string Mode { get; init; } = "native";
    internal string Reason { get; init; } = "";
    internal string ReasonFile { get; init; } = "";
    internal string ReasonJump { get; init; } = "";
    internal string Aliases { get; init; } = "";
    internal string Unused { get; init; } = "";
    internal string File { get; init; } = "";
    internal int Line { get; init; }
    internal bool SystemGroup { get; init; }
    internal bool Hidden { get; init; }
    internal bool Tmux { get; init; }
    internal string Auth { get; init; } = "password";
    internal bool PasswordSaved { get; init; }
    internal string KeyId { get; init; } = "";
    internal string Startup { get; init; } = "";
    internal string Protocol { get; init; } = "ssh";
    internal bool Telnet => Protocol == "telnet";
    internal string Charset { get; init; } = "UTF_8";
    internal string Backspace { get; init; } = "DEL";
    internal string Login { get; init; } = "";
    internal string Forwards { get; init; } = "";
    internal string JumpId { get; init; } = "";
    internal string NetworkId { get; init; } = "";
    internal string RouteNetwork => JumpId == "" ? NetworkId : Jump?.NetworkId ?? "";
    // Only the first hop is reached through the network.
    internal string HopNetwork(bool via) => via || JumpId == "" ? RouteNetwork : "";
    internal JumpHost? Jump { get; init; }
    internal string Destination(bool via) => via && Jump != null ? Jump.Target : Endpoint(User, Address, Port, true, Telnet);
    internal bool Config => Source == "config";
    internal bool CanConnect => Mode == "native";
    internal string Label => Name.Length == 0 ? Address : Name;
    internal string Target => Address == "" ? "" : Endpoint(User, Address, Port, false, Telnet);

    internal string GroupLabel(IReadOnlyDictionary<string, string> names) =>
        names.GetValueOrDefault(Id) is { Length: > 0 } name ? name : Label;

    internal static string Endpoint(string user, string address, int port, bool showPort, bool telnet = false)
    {
        if (address.Contains(':') && !address.StartsWith('[')) address = $"[{address}]";
        return (telnet ? address : $"{user}@{address}") + (showPort || port != (telnet ? 23 : 22) ? $":{port}" : "");
    }

    internal static RemoteHost? Read(JsonElement item)
    {
        string source = item.Str("source");
        bool config = source == "config";
        string mode = config ? item.Str("mode") : "native";
        string protocol = item.Str("protocol") is { Length: > 0 } name ? name : "ssh";
        bool telnet = protocol == "telnet";
        if (protocol is not ("ssh" or "mosh" or "telnet") || (config && protocol != "ssh")) return null;
        if ((!config && (source != "saved" || (telnet ? item.Str("auth") != "none" :
            item.Str("auth") is not ("password" or "key" or "agent")))) ||
            mode is not ("native" or "local" or "blocked") ||
            item.Str("id").Length == 0 || item.Str("revision").Length == 0) return null;
        if (config && (item.Str("name").Length == 0 || item.Str("file").Length == 0 ||
            item.Int("line") < 1 || item.Str("route").Length == 0)) return null;
        if (mode == "native" && (item.Int("port") is < 1 or > 65535 ||
            (!telnet && item.Str("user").Length == 0) || item.Str("address").Length == 0)) return null;
        static string Names(JsonElement list) => list.ValueKind == JsonValueKind.Array
            ? string.Join(", ", list.EnumerateArray().Where(e => e.ValueKind == JsonValueKind.String).Select(e => e.GetString()))
            : "";
        long last = item.Field("last") is { ValueKind: JsonValueKind.Number } time &&
            time.TryGetInt64(out long value) ? value : 0;
        var jump = item.Field("jump");
        string jumpId = item.Str("jumpHostId");
        return new(item.Str("id"), item.Str("revision"), item.Str("name"), item.Str("group"),
            item.Str("address"), item.Int("port"), item.Str("user"), last)
        {
            Source = source, Mode = mode, Reason = item.Str("reason"), ReasonFile = item.Str("reasonFile"),
            ReasonJump = item.Str("reasonJump"), Route = item.Str("route"),
            Protocol = protocol, Charset = item.Str("telnetCharset"), Backspace = item.Str("telnetBackspace"),
            Login = item.Str("loginCommand"), Forwards = item.Str("forwardPorts"),
            Auth = item.Str("auth"), PasswordSaved = !config && item.Flag("passwordSaved"), KeyId = item.Str("keyId"),
            Startup = item.Str("startupCommand"), NetworkId = item.Str("networkId"), JumpId = jumpId,
            Jump = jumpId != "" && jump.Str("id") == jumpId ?
                new JumpHost(jump.Str("user"), jump.Str("address"), jump.Int("port"), jump.Str("networkId"))
                { Name = jump.Str("name") } : null,
            Tmux = !config && !telnet && item.Flag("tmux"),
            File = item.Str("file"), Line = item.Int("line"), Aliases = Names(item.Field("aliases")),
            Unused = Names(item.Field("unused")), SystemGroup = item.Flag("system"), Hidden = item.Flag("hidden")
        };
    }

    // A label edit preserves the connection. A new destination with the same ID does not.
    internal bool SameEndpoint(RemoteHost? other) => other != null && Source == other.Source && Id == other.Id && Route == other.Route &&
        Protocol == other.Protocol && User == other.User && Address == other.Address && Port == other.Port &&
        RouteNetwork == other.RouteNetwork;

    /// <summary>Whether the lists still lead to the same place, also through the saved host listed instead of an entry.</summary>
    internal bool ListedIn(List<RemoteHost> saved, List<RemoteHost> configuration) =>
        (Config ? configuration : saved).Exists(SameEndpoint) || Config && saved.Exists(h =>
            OpenChoice.For(this).Names(h) && h is { Protocol: "ssh", RouteNetwork: "" } &&
            (h.User, h.Address, h.Port) == (User, Address, Port) &&
            (h.JumpId == "") == (JumpId == "") && h.Jump?.Target == Jump?.Target);

    internal bool NeedsEndpoint(List<RemoteHost> saved, List<RemoteHost> configuration,
        bool shown, IEnumerable<RemoteHost> sessions)
    {
        if (Config || saved.Exists(h => h.Id == Id)) return !ListedIn(saved, configuration);
        // Deletion must not hide a known mismatch, including when the last
        // directory change was missed but both destinations are still open.
        return shown || sessions.Any(h => h.Source == Source && h.Id == Id && !SameEndpoint(h));
    }

    internal JsonObject Reference() => Lookup is { } choice
        ? new() { ["source"] = Source, ["id"] = Id, ["name"] = Label, ["default"] = choice.Patch() }
        : new() { ["source"] = Source, ["id"] = Id, ["revision"] = Revision };

    // Rust validates the complete record. Catch incomplete fields before sending, especially
    // ports that cannot be represented as a JSON integer.
    internal static string? Draft(RemoteHost? original, string name, string group, string user,
        string address, string port, out JsonObject args, bool? tmux = null, bool telnet = false)
    {
        args = original?.Reference() ?? new();
        if (original?.Config == true || (original?.Tmux == true && tmux == null)) return "unsupported";
        user = telnet ? "" : user.Trim();
        address = address.Trim();
        if (!telnet && (user.Length == 0 || user.Any(char.IsControl))) return "user";
        if (address.Length == 0 || address.Any(c => char.IsWhiteSpace(c) || c is '/' or '\\' or '@' or '\0'))
            return "address";
        if (!ushort.TryParse(port.Trim(), NumberStyles.None, CultureInfo.InvariantCulture, out ushort number)
            || number == 0) return "port";
        args["name"] = name.Trim();
        args["group"] = group.Trim();
        args["user"] = user;
        args["address"] = address;
        args["port"] = (int)number;
        if (tmux.HasValue) args["tmux"] = tmux.Value;
        return null;
    }
}

internal sealed record RemoteItem(string Token, string Name, string Doing, int Windows, int Elsewhere,
    bool OwnClientsExcluded, bool Here, bool Front, bool Selected, ulong Landing, bool CanManage = false);

internal sealed record RemoteCatalog(string State, ulong Generation, bool Busy, bool Shell, bool Ended, RemoteItem[] Items)
{
    internal bool CanCreate { get; init; }
    internal string DefaultName { get; init; } = "";
    internal ulong Landing { get; init; }
    internal string OwnToken { get; init; } = "";
    internal RemoteItem? Managed(string token) => State == "known" && !Busy
        ? Array.Find(Items, item => item.CanManage && item.Token == token) : null;

    internal static readonly RemoteCatalog Checking = new("checking", 0, false, false, false, []);

    internal static RemoteCatalog Read(JsonElement value)
    {
        string state = value.Str("state");
        var items = new List<RemoteItem>();
        var generation = value.Number("generation");
        if (state == "known")
        {
            if (generation == 0 || value.Field("items") is not { ValueKind: JsonValueKind.Array } list)
                state = "unreadable";
            else
            {
                var seen = new HashSet<string>();
                foreach (var item in list.EnumerateArray())
                {
                    string token = item.Str("token"), name = item.Str("name");
                    if (token.Length == 0 || name.Length == 0 || !seen.Add(token) ||
                        item.Field("landing") is not { ValueKind: JsonValueKind.Number } target ||
                        !target.TryGetUInt64(out ulong landing))
                    {
                        items.Clear();
                        state = "unreadable";
                        break;
                    }
                    items.Add(new(token, name, item.Str("doing"), item.Int("windows"), item.Int("elsewhere"),
                        item.Flag("ownClientsExcluded"), item.Flag("here"), item.Flag("front"),
                        item.Flag("selected") && !value.Flag("ended"), landing, item.Flag("canManage")));
                }
            }
        }
        return new(state, generation, value.Flag("busy"), value.Flag("shell"), value.Flag("ended"), items.ToArray())
        {
            CanCreate = state == "known" && value.Flag("canCreate") &&
                value.Field("landing") is { ValueKind: JsonValueKind.Number } next && next.TryGetUInt64(out _),
            Landing = value.Number("landing"), DefaultName = value.Str("defaultName"), OwnToken = value.Str("ownToken")
        };
    }
}

internal sealed record JumpHost(string User, string Address, int Port, string NetworkId = "")
{
    internal string Target => RemoteHost.Endpoint(User, Address, Port, true);
    /// <summary>As the SSH configuration writes it. A saved host is named by its record.</summary>
    internal string Name { get; init; } = "";
}

internal sealed record LoginQuestion(ulong Attempt, ulong Ask, bool Trust, string Target,
    string Algorithm, string Fingerprint)
{
    internal bool Passphrase { get; init; }
    internal bool Jump { get; init; }
    // The server refused the last password and still takes another one.
    internal bool Again { get; init; }
    // Tells the login of a control connection or of a remote command from others.
    internal ulong Command { get; init; }

    internal static LoginQuestion? Read(JsonElement value, RemoteHost host)
    {
        string kind = value.Str("kind");
        bool via = value.Flag("jump");
        if (!via && host.Telnet) return null;
        var jump = via ? host.Jump : null;
        if (via && jump == null) return null;
        if (value.Number("attempt") == 0 || value.Number("ask") == 0 || kind is not ("trust" or "password" or "passphrase") ||
            value.Str("address") != (jump?.Address ?? host.Address) || value.Int("port") != (jump?.Port ?? host.Port) ||
            value.Str("user") != (jump?.User ?? host.User) ||
            (kind == "trust" && (value.Str("algorithm").Length == 0 || value.Str("fingerprint").Length == 0))) return null;
        return new(value.Number("attempt"), value.Number("ask"), kind == "trust",
            host.Destination(via), value.Str("algorithm"), value.Str("fingerprint"))
        {
            Jump = via, Passphrase = kind == "passphrase", Command = value.Number("command"),
            Again = kind == "password" && value.Flag("again")
        };
    }

    internal static void Wipe(ArrayBufferWriter<byte> bytes)
    {
        // Include bytes written before an interrupted writer could advance.
        bytes.ResetWrittenCount();
        System.Security.Cryptography.CryptographicOperations.ZeroMemory(bytes.GetSpan());
    }

    // Write directly into a single caller-owned buffer. No password node, log or callback.
    internal void WritePassword(ArrayBufferWriter<byte> bytes, ulong view, ReadOnlySpan<char> value, bool save)
    {
        if (Trust) throw new InvalidOperationException();
        using var writer = new Utf8JsonWriter(bytes);
        writer.WriteStartObject();
        writer.WriteString("op", "answer");
        writer.WriteNumber("view", view);
        writer.WriteNumber("attempt", Attempt);
        writer.WriteNumber("ask", Ask);
        if (save && !Passphrase) writer.WriteBoolean("save", true);
        writer.WriteString("value", value);
        writer.WriteEndObject();
        writer.Flush();
    }
}

// A management login authorizes one command. It never owns terminal input.
internal sealed class ManagementLogin(ulong command, ulong ownerAttempt, bool create, string name)
{
    internal ulong Command { get; } = command;
    internal ulong OwnerAttempt { get; } = ownerAttempt;
    internal bool Create { get; } = create;
    internal string Name { get; } = name;
    internal LoginQuestion? Question { get; private set; }
    private ulong attempt;
    private readonly HashSet<ulong> seen = [];

    internal bool Matches(JsonElement value)
    {
        ulong number = value.Number("attempt");
        return value.Number("command") == Command && number != 0 && number != OwnerAttempt &&
            value.Field("ownerAttempt") is { ValueKind: JsonValueKind.Number } owner &&
            owner.TryGetUInt64(out ulong id) && id == OwnerAttempt && (attempt == 0 || number == attempt);
    }

    internal bool Receive(JsonElement value, RemoteHost host, bool dismiss)
    {
        ulong number = value.Number("attempt"), ask = value.Number("ask");
        if (ask == 0 || !Matches(value)) return false;
        if (dismiss)
        {
            // A delayed delivery of a withdrawn question cannot reopen it.
            seen.Add(ask);
            return Dismiss(number, ask);
        }
        if (LoginQuestion.Read(value, host) is not { } question || !seen.Add(ask)) return false;
        attempt = number;
        Question = question;
        return true;
    }

    internal bool Dismiss(ulong number, ulong ask)
    {
        if (Question == null || number != attempt || ask != Question.Ask) return false;
        Question = null;
        return true;
    }
}

// A stale result alone cannot tell whether the server received a write.
internal sealed record RejectedName(ulong Attempt, RemoteItem? Item, string Text)
{
    internal static RejectedName? Read(JsonElement result, ulong attempt, RemoteItem? item, string text) =>
        result.Str("status") == "error" && result.Flag("notApplied") &&
        result.Str("code") is ("stale" or "exists" or "invalid" or "busy")
            ? new(attempt, item, text) : null;

    internal bool Matches(Connection login) =>
        login.Command == 0 && login.HasList(Attempt) && !login.Catalog.Busy &&
        (Item == null ? login.Catalog.CanCreate : login.Catalog.Managed(Item.Token)?.Name == Item.Name);
}

internal sealed record RemoteClose(ulong Attempt, string Token, string Name, bool Ask, bool Unknown)
{
    internal JsonObject Arguments(bool requireUndo)
    {
        var args = new JsonObject { ["attempt"] = Attempt, ["closeToken"] = Token };
        if (requireUndo) args["requireUndo"] = true;
        return args;
    }

    internal static RemoteClose? Read(JsonElement data, ulong attempt)
    {
        if (attempt == 0 || data.Str("closeToken").Length == 0 || data.Str("action") is not ("close" or "ask") ||
            data.Field("unknown").ValueKind is not (JsonValueKind.True or JsonValueKind.False)) return null;
        return new(attempt, data.Str("closeToken"), data.Str("name"), data.Str("action") == "ask", data.Flag("unknown"));
    }
}

// One instance per remote view. Command identifies a cancellable open or restart.
// Attempt and ask come from the server-side flow and never double as command IDs.
internal sealed class Connection(RemoteHost target)
{
    internal RemoteHost Target { get; private set; } = target;
    internal bool Deferred { get; private set; }

    internal void Defer()
    {
        Deferred = true;
        Stage = "disconnected";
    }
    /// <summary>The built-in network that a default host turned out to need is starting.</summary>
    internal bool AwaitingNetwork { get; private set; }
    internal ulong Command { get; private set; }
    internal JsonElement FingerprintNotice { get; set; }
    internal ulong ClearedFingerprint { get; set; }
    internal ulong Attempt { get; private set; }
    internal LoginQuestion? Question { get; private set; }
    internal bool Cancelling { get; private set; }
    // The last question that was answered with a password to save.
    private LoginQuestion? saves;
    internal void Answered(LoginQuestion question, bool save) => saves = save ? question : null;
    // The choice only carries over to the next try for the same password.
    internal bool SavesAgain(LoginQuestion question) => question.Again && saves is { } last &&
        (last.Attempt, last.Command, last.Jump) == (question.Attempt, question.Command, question.Jump);
    // The passwords may be written after the login or the remote command is done.
    internal bool SaveNotice(JsonElement value) => Attempt != 0 &&
        (value.Number("ownerAttempt") is > 0 and var owner ? owner : value.Number("attempt")) == Attempt;
    internal string Stage { get; private set; } = "connecting";
    internal string Error { get; private set; } = "";
    internal bool Pending { get; private set; } = target.Tmux;
    internal RemoteCatalog Catalog { get; private set; } = RemoteCatalog.Checking;
    private JsonElement lastCatalog;
    internal ManagementLogin? Management { get; private set; }
    internal LoginQuestion? ActiveQuestion => Management?.Question ?? Question;
    internal bool ManageEvent(JsonElement value, bool dismiss) =>
        !Cancelling && Management is { } auth && auth.Command == Command && auth.OwnerAttempt == Attempt &&
        auth.Receive(value, Target, dismiss);

    internal bool ControlRequired { get; private set; }
    internal bool ControlChallenge { get; private set; }
    internal bool ControlPending { get; private set; }
    // Why the last attempt to log in again failed.
    internal string ControlIssue { get; private set; } = "";
    internal bool RequireControl(ulong attempt, bool challenge = false)
    {
        if (attempt == 0 || attempt != Attempt || Target.Protocol != "mosh" || Stage == "disconnected") return false;
        ControlChallenge = challenge;
        ControlRequired = !challenge;
        return true;
    }
    internal void BeginControl(ulong command)
    {
        Command = command;
        ControlPending = true;
        ControlIssue = "";
    }
    internal void EndControl(bool restored, string issue = "")
    {
        if (!ControlPending) return;
        ControlIssue = restored ? "" : issue;
        ControlPending = false;
        Command = 0;
        Question = null;
        Cancelling = false;
        if (restored) ControlRequired = false;
    }
    internal bool TrustNotice(JsonElement value) =>
        !Cancelling && (Management is { } auth
            ? auth.Command == Command && auth.OwnerAttempt == Attempt && auth.Matches(value)
            : Attempt != 0 && value.Number("attempt") == Attempt && value.Number("command") == 0);

    internal bool Choosing => Management == null && !ControlPending && Stage == "selecting" && Pending && !Cancelling && Question == null;
    // Only a native reuse result can confirm a changed card still has the same route.
    internal bool Reopens(RemoteHost host, bool confirmed = false) => !Deferred && Pending && host.Tmux &&
        host.SameEndpoint(Target) && (confirmed || Target.Revision == host.Revision);
    internal bool ReuseOnly => !Pending && Stage != "disconnected";
    internal bool CanRefresh(ulong attempt) => Target.Tmux && attempt != 0 && Attempt == attempt &&
        Stage is ("ready" or "selecting") && Catalog.State is ("known" or "unreadable" or "idle");
    internal bool HasList(ulong attempt) => CanRefresh(attempt) && Catalog.State == "known";
    internal ulong ServerQuestion { get; private set; }
    internal ulong PaneSample { get; private set; }
    internal bool AcceptsInput => Management == null && !ControlPending && !Cancelling && Question == null &&
        ((Stage == "ready" && !Pending) || (Stage == "asking" && ServerQuestion != 0));

    internal JsonObject PasteTarget() => new()
    {
        ["attempt"] = Attempt, ["question"] = ServerQuestion, ["paneSample"] = PaneSample
    };
    private ulong previous;
    private ulong? choosingFrom;
    private readonly HashSet<ulong> seenQuestions = [];

    internal void Begin(ulong command)
    {
        Deferred = AwaitingNetwork = false;
        Management = null;
        choosingFrom = null;
        Command = command;
        previous = Attempt;
        seenQuestions.Clear();
        saves = null;
        ServerQuestion = 0;
        Question = null;
        Cancelling = false;
        Error = "";
        Stage = "connecting";
        Catalog = RemoteCatalog.Checking;
        lastCatalog = default;
    }

    // A selection can reuse the current connection or start a new login. Keep the
    // original view intact until the first snapshot of that login actually arrives.
    internal void BeginSelection(ulong command, ManagementLogin? management = null)
    {
        Management = management;
        Command = command;
        choosingFrom = Attempt;
    }

    internal void FinishSelection(JsonElement result)
    {
        Management = null;
        if (choosingFrom != Attempt) Complete(result);
        else
        {
            Command = 0;
            Cancelling = false;
        }
        choosingFrom = null;
    }

    internal void Cancel()
    {
        Management = null;
        Cancelling = true;
        Question = null;
    }

    /// <summary>Only the resolved host says that it needs the network. That is no failure until the network has started.</summary>
    internal bool AwaitNetwork(JsonElement result)
    {
        if (Attempt != 0 || Target.Lookup == null || result.Str("code") != "NOT_INITIALIZED") return false;
        Command = 0;
        return AwaitingNetwork = true;
    }

    internal void Complete(JsonElement result)
    {
        AwaitingNetwork = false;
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
        if (result.Str("status") == "cancelled") { Error = "cancelled"; return; }
        if (Attempt == previous)
        {
            // Nothing has been told of another attempt. What was found out before says nothing about this.
            ClearedFingerprint = 0;
            FingerprintNotice = default;
        }
        if (result.Str("code") is { Length: > 0 } code) Error = code;
        else if (Error.Length == 0) Error = "connect";
    }

    private bool SelectAttempt(ulong attempt)
    {
        // Nothing is heard of the attempt before while another one is asked for. If that never begins, the one before
        // is told again, without what it found out. Whoever gives up is told that instead.
        if (attempt == 0 || attempt == previous && (Attempt != previous || Command != 0 || Error == "cancelled")) return false;
        if (attempt == Attempt) return true;
        if (choosingFrom == Attempt)
        {
            previous = Attempt;
            seenQuestions.Clear();
            Error = "";
        }
        else if (Attempt != previous) return false;
        Management = null;
        Attempt = attempt;
        ControlRequired = ControlChallenge = false;
        ControlIssue = "";
        Question = null;
        return true;
    }

    internal bool Snapshot(JsonElement value)
    {
        if (value.Flag("restored") && value.Number("attempt") == 0) return Attempt == 0;
        if (Target.Lookup is { } lookup)
        {
            var card = value.Field("card");
            if (Attempt != 0 || value.Number("attempt") == 0 || lookup != OpenChoice.Read(card.Field("default")) ||
                RemoteHost.Read(card) is not { } found ||
                found.Id != value.Str("host") || found.Source != value.Str("source") ||
                // An alias can also be answered by the saved host that leads to the same place.
                (found.Config ? lookup.Source != "config" || found.Route != value.Str("route") :
                    lookup.Source == "saved" && found.Id != lookup.Key)) return false;
            Target = found;
            Pending = found.Tmux;
        }
        if (value.Str("source") != Target.Source || value.Str("host") != Target.Id ||
            (Target.Config && Target.Route != "" && value.Str("route") != Target.Route)) return false;
        var stage = value.Str("stage");
        if (value.Str("phase") is "failed" or "ended") stage = "disconnected";
        ulong attempt = value.Number("attempt");
        ulong from = value.Number("rollbackFrom");
        if (attempt != Attempt && from != 0)
        {
            // A cancelled replacement can restore only its own disconnected predecessor.
            if (from != Attempt || attempt != previous || attempt == 0 || stage != "disconnected" ||
                Question != null || (Command != 0 && !Cancelling)) return false;
            previous = Attempt;
            Attempt = attempt;
        }
        else if (!SelectAttempt(attempt)) return false;
        if (value.Flag("restored") && RemoteHost.Read(value.Field("card")) is { } resolved &&
            resolved.Id == Target.Id && resolved.Source == Target.Source)
            Target = resolved;
        if (Target.Tmux && value.Flag("tmux"))
        {
            if (value.Str("destination") == "pending") Pending = true;
            else if (value.Str("destination") is "remote" or "shell") Pending = false;
        }
        if (Target.Tmux && value.Flag("tmux") && stage is ("selecting" or "ready") &&
            value.Field("remoteList") is { ValueKind: JsonValueKind.Object } list)
        {
            if (lastCatalog.ValueKind == JsonValueKind.Undefined || !JsonElement.DeepEquals(lastCatalog, list))
            {
                bool sameItems = Catalog.State == "known" && list.Str("state") == "known" &&
                    list.Number("generation") != 0 && Catalog.Ended == list.Flag("ended") &&
                    list.Field("items").ValueKind == JsonValueKind.Array &&
                    JsonElement.DeepEquals(lastCatalog.Field("items"), list.Field("items"));
                lastCatalog = list.Clone();
                Catalog = sameItems ? Catalog with
                {
                    Generation = list.Number("generation"), Busy = list.Flag("busy"), Shell = list.Flag("shell"),
                    CanCreate = list.Flag("canCreate") && list.Field("landing") is { ValueKind: JsonValueKind.Number } next &&
                        next.TryGetUInt64(out _),
                    DefaultName = list.Str("defaultName"), Landing = list.Number("landing"), OwnToken = list.Str("ownToken")
                } : RemoteCatalog.Read(list);
            }
        }
        else
        {
            Catalog = RemoteCatalog.Checking;
            lastCatalog = default;
        }
        if (stage == "disconnected")
        {
            ControlRequired = ControlChallenge = false;
            if (value.Str("reason") is { Length: > 0 } reason) Error = reason;
            Question = null;
        }
        else if (!ControlPending && stage is ("ready" or "asking" or "opening" or "selecting")) Question = null;
        PaneSample = value.Number("paneSample");
        ServerQuestion = stage == "asking" ? value.Number("question") : 0;
        Stage = stage;
        return true;
    }

    internal bool Prompt(JsonElement value)
    {
        if (Command == 0 || Cancelling || Management != null || Attempt == previous || value.Number("attempt") != Attempt ||
            Stage == "disconnected" || (ControlPending ? value.Number("command") != Command :
                value.Number("command") != 0 || Stage is "ready" or "selecting") ||
            LoginQuestion.Read(value, Target) is not { } question || !seenQuestions.Add(question.Ask)) return false;
        if (!ControlPending) Stage = question.Trust ? "trust" : "login";
        ServerQuestion = 0;
        Question = question;
        return true;
    }

    internal bool Dismiss(ulong attempt, ulong ask)
    {
        if (Question == null || Question.Attempt != attempt || Question.Ask != ask) return false;
        Question = null;
        return true;
    }
}
