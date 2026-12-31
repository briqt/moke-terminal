// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

#nullable enable annotations

using System.Runtime.InteropServices;
using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.Win32.SafeHandles;

namespace MokeTerminal;

internal sealed record ImportRow(uint Id, string Name, string Target, string[] Actions);
internal sealed record ImportGroup(uint Id, string Name, bool System, ImportRow[] Rows);
internal sealed record ImportKey(string Name, string Path);

/// <summary>One native selection per panel. Controls keep row IDs across edits.</summary>
internal sealed class ImportChoices
{
    private sealed class ListHandle : SafeHandleZeroOrMinusOneIsInvalid
    {
        internal ListHandle() : base(true) => SetHandle(Native.moke_import_list());
        protected override bool ReleaseHandle()
        {
            Native.moke_import_release(handle);
            return true;
        }
    }

    private readonly ListHandle list = new();
    private readonly string? only;
    private readonly Dictionary<uint, ImportRow> rows = [];
    private readonly Dictionary<uint, JsonElement> state = [];
    private JsonElement snapshot;
    internal string Revision { get; private set; } = "";
    internal ImportGroup[] Groups { get; private set; } = [];

    internal ImportChoices(JsonElement preview, string? only = null)
    {
        this.only = only;
        On(preview);
    }

    private unsafe void Change(JsonObject edit)
    {
        byte[] data = System.Text.Encoding.UTF8.GetBytes(edit.ToJsonString());
        string json;
        fixed (byte* bytes = data)
        {
            nint result = Native.moke_import_edit(list.DangerousGetHandle(), bytes, (nuint)data.Length);
            json = Marshal.PtrToStringUTF8(result) ?? throw new InvalidOperationException();
            GC.KeepAlive(list);
        }
        using var document = JsonDocument.Parse(json);
        snapshot = document.RootElement.Clone();
        state.Clear();
        foreach (var item in snapshot.Field("rows").EnumerateArray()) state[(uint)item.Number("id")] = item;
    }

    internal ImportChoices On(JsonElement preview)
    {
        Change(new() { ["preview"] = JsonNode.Parse(preview.GetRawText()), ["only"] = only, ["chinese"] = Strings.Language == "zh" });
        Revision = preview.Str("revision");
        rows.Clear();
        foreach (var (id, item) in state)
            rows[id] = new(id, item.Str("name"), item.Str("target"),
                item.Field("actions").ValueKind == JsonValueKind.Array ?
                    [.. item.Field("actions").EnumerateArray().Select(a => a.GetString()!)] : []);
        Groups = [.. snapshot.Field("groups").EnumerateArray().Select(g =>
            new ImportGroup((uint)g.Number("id"), g.Str("name"), g.Flag("system"),
                [.. g.Field("rows").EnumerateArray().Select(i => Row(i.GetUInt32()))]))];
        return this;
    }

    internal ImportRow Row(uint id) => rows[id];
    internal bool Open(ImportRow row) => state[row.Id].Flag("open");
    internal bool Held(ImportRow row) => state[row.Id].Flag("held");
    internal bool Takes(ImportRow row) => state[row.Id].Flag("on");
    internal IEnumerable<ImportRow> Taken => rows.Values.Where(Takes);
    internal string Action(ImportRow row) => state[row.Id].Str("action");
    internal IEnumerable<string> Notes => snapshot.Field("notes").EnumerateArray().Select(v => v.GetString()!);
    internal string Note(ImportRow row) => state[row.Id].Str("note");
    internal IEnumerable<string> Extras(ImportRow row) =>
        state[row.Id].Field("extras").EnumerateArray().Select(v => v.GetString()!);
    internal ImportKey[] Keys => [.. snapshot.Field("keys").EnumerateArray().Select(k => new ImportKey(k.Str("name"), k.Str("path")))];
    internal HashSet<string> KeysToRead => [.. snapshot.Field("agreed").EnumerateArray().Select(k => k.GetString()!)];
    internal bool WithKeys
    {
        get => snapshot.Field("agreed").GetArrayLength() > 0;
        set => Change(new() { ["withKeys"] = value });
    }
    internal bool? State(ImportGroup group)
    {
        var value = snapshot.Field("groups")[(int)group.Id].Field("on");
        return value.ValueKind == JsonValueKind.Null ? null : value.GetBoolean();
    }
    internal void Set(ImportRow row, bool on) => Change(new() { ["row"] = row.Id, ["on"] = on });
    internal void Set(ImportGroup group, bool on) => Change(new() { ["group"] = group.Id, ["on"] = on });
    internal void Pick(ImportRow row, string action) => Change(new() { ["row"] = row.Id, ["action"] = action });
    internal JsonArray Request() => new([.. snapshot.Field("choices").EnumerateArray().Select(r =>
        (JsonNode)new JsonObject { ["row"] = r.Number("row"), ["action"] = r.Str("action") })]);
}
