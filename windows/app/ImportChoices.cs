// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

#nullable enable annotations

using System.Text.Json;
using System.Text.Json.Nodes;

namespace MokeTerminal;

internal sealed record ImportChange(string Field, string From, string To);

internal sealed record ImportRow(uint Id, string Name, string Address, int Port, string User, string Via,
    string Status, bool Checked, string[] Actions, uint? Brings, uint? WaitsFor, string SavedName,
    ImportChange[] Changes, JsonElement Problem)
{
    internal string Target => (User.Length == 0 ? "" : User + "@") +
        (Port == 22 ? Address : Address.Contains(':') ? $"[{Address}]:{Port}" : $"{Address}:{Port}");

    internal static ImportRow Read(JsonElement row)
    {
        static uint? Row(JsonElement value) => value.ValueKind == JsonValueKind.Number ? value.GetUInt32() : null;
        static T[] List<T>(JsonElement value, Func<JsonElement, T> read) =>
            value.ValueKind == JsonValueKind.Array ? value.EnumerateArray().Select(read).ToArray() : [];
        return new((uint)row.Number("id"), row.Str("name"), row.Str("address"), row.Int("port"), row.Str("user"),
            string.Join(" · ", List(row.Field("via"), v => v.GetString())), row.Str("status"), row.Flag("checked"),
            List(row.Field("actions"), v => v.GetString()!), Row(row.Field("brings")), Row(row.Field("waitsFor")),
            row.Str("savedName"), List(row.Field("changes"), c => new ImportChange(c.Str("field"), c.Str("from"), c.Str("to"))),
            row.Field("problem").ValueKind == JsonValueKind.Object ? row.Field("problem").Clone() : default);
    }
}

internal sealed record ImportGroup(string Name, bool System, ImportRow[] Rows)
{
    internal static ImportRow[] Read(JsonElement rows) => rows.ValueKind == JsonValueKind.Array
        ? rows.EnumerateArray().Select(ImportRow.Read).ToArray() : [];
}

/// <summary>What the user chose in the list the kernel made. What can be chosen, and what comes along with it,
/// the list says itself.</summary>
internal sealed class ImportChoices
{
    internal string Revision { get; }
    internal ImportGroup[] Groups { get; }
    private readonly Dictionary<uint, ImportRow> rows;
    private readonly HashSet<uint> wanted;
    private readonly Dictionary<uint, string> actions = [];

    /// <summary>With a name only that host is chosen, also when it is one of those that are not listed.</summary>
    internal ImportChoices(JsonElement preview, string? only = null)
    {
        Revision = preview.Str("revision");
        var groups = preview.Field("groups").EnumerateArray()
            .Select(g => new ImportGroup(g.Str("name"), g.Flag("system"), ImportGroup.Read(g.Field("rows")))).ToList();
        var hidden = new ImportGroup("", false, ImportGroup.Read(preview.Field("codeHosts")));
        // A jump host can be among those that are not listed. It comes along all the same.
        rows = groups.SelectMany(g => g.Rows).Concat(hidden.Rows).ToDictionary(r => r.Id);
        if (Array.Find(hidden.Rows, r => r.Name == only) is { } asked) groups.Add(new ImportGroup("", false, [asked]));
        Groups = [.. groups];
        wanted = [.. groups.SelectMany(g => g.Rows)
            .Where(r => only == null ? r.Checked : r.Name == only && r.Actions.Length > 0).Select(r => r.Id)];
    }

    internal ImportRow Row(uint id) => rows[id];

    /// <summary>Whether it can be chosen. With a jump host that is still to be decided on, not yet.</summary>
    internal bool Open(ImportRow row) => row.Actions.Length > 0 && (row.WaitsFor is not { } jump || wanted.Contains(jump));

    private IEnumerable<uint> Own => wanted.Where(id => Open(rows[id]));

    /// <summary>It comes along with a host that needs it, so it cannot be left out.</summary>
    internal bool Held(ImportRow row) => Own.Any(id => rows[id].Brings == row.Id);

    internal bool Takes(ImportRow row) => wanted.Contains(row.Id) && Open(row) || Held(row);

    /// <summary>The rows that will be imported.</summary>
    internal IEnumerable<ImportRow> Taken => rows.Values.Where(Takes);

    internal string Action(ImportRow row) => actions.GetValueOrDefault(row.Id, row.Actions[0]);

    /// <summary>Null when some are chosen. No group is shown with a box if nothing in it can be.</summary>
    internal bool? State(ImportGroup group)
    {
        var open = group.Rows.Where(Open).ToList();
        int taken = open.Count(Takes);
        return taken == 0 ? false : taken == open.Count ? true : null;
    }

    internal void Set(ImportRow row, bool on)
    {
        if (on) wanted.Add(row.Id);
        else wanted.Remove(row.Id);
    }

    internal void Set(ImportGroup group, bool on)
    {
        foreach (var row in group.Rows.Where(r => r.Actions.Length > 0)) Set(row, on);
    }

    /// <summary>Saying what to do with a host says that it is wanted.</summary>
    internal void Pick(ImportRow row, string action)
    {
        actions[row.Id] = action;
        wanted.Add(row.Id);
    }

    /// <summary>The same choices in a list that was made anew, for the hosts it says the same of.</summary>
    internal ImportChoices On(JsonElement preview)
    {
        var next = new ImportChoices(preview);
        foreach (var row in next.Groups.SelectMany(g => g.Rows))
        {
            if (rows.Values.FirstOrDefault(r => r.Name == row.Name && r.Status == row.Status) is not { } old) continue;
            next.Set(row, wanted.Contains(old.Id));
            if (actions.TryGetValue(old.Id, out var action)) next.actions[row.Id] = action;
        }
        return next;
    }

    internal JsonArray Request() => new([.. Taken.OrderBy(r => r.Id).Select(r =>
        (JsonNode)new JsonObject { ["row"] = r.Id, ["action"] = Action(r) })]);
}
