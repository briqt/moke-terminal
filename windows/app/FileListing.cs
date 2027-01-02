// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

#nullable enable
using System.Text.Json;

namespace MokeTerminal;

// Display names are lossy. The exact UTF-16 key is used for identity,
// selection and scroll anchors, including names with unpaired surrogates.
internal sealed class FileListing
{
    // The polling buffer is reused. Retaining even one JsonElement would
    // keep its entire directory batch alive, including replaced metadata.
    internal sealed class Entry(string key, JsonElement value)
    {
        internal readonly string Name = value.Field("name").ValueEquals(key) ? key : value.Str("name");
        internal readonly string Icon = value.Field("icon") is { ValueKind: JsonValueKind.String } icon
            ? icon.ValueEquals("folder") ? "folder" : icon.ValueEquals("image") ? "image" : "file" : "file";
        internal readonly bool Link = value.Field("type") is { ValueKind: JsonValueKind.String } type && type.ValueEquals("link");
        internal readonly bool Directory = value.Flag("directory");
        internal readonly bool Hidden = value.Flag("hidden");
        internal readonly bool Insertable = value.Flag("insertable");
        internal readonly bool Offline = value.Field("detail").Flag("offline");
        internal readonly int Mode = value.Field("detail").Int("mode", -1);
        internal readonly string Size = value.Field("detail").Str("sizeLabel");
        internal readonly long? Modified = value.Field("detail").Field("modified") is { ValueKind: JsonValueKind.Number } time &&
            time.TryGetInt64(out long seconds) ? seconds : null;
    }

    internal sealed class Item(string key, JsonElement data)
    {
        internal readonly string Key = key;
        internal Entry Data = new(key, data);
        internal int Position;
    }

    [Flags]
    internal enum Change { None = 0, Header = 1, Rows = 2, Detail = 4, Selection = 8, Status = 16, End = 32 }

    internal ulong Revision { get; private set; }
    internal ulong Latest { get; private set; }
    internal JsonElement Location { get; private set; }
    internal JsonElement Status { get; private set; }
    internal JsonElement Error { get; set; }
    internal bool Complete { get; private set; }
    internal bool Disconnected => Status.Str("code") == "files.disconnected";
    internal List<Item> Rows { get; private set; } = [];
    internal readonly Dictionary<string, Item> Items = new(StringComparer.Ordinal);
    private List<Item> order = [];
    private readonly HashSet<string> exceptions = new(StringComparer.Ordinal);
    internal bool All { get; private set; }
    internal int SelectedCount => All ? Items.Count - exceptions.Count : exceptions.Count;
    internal bool Selected(string key) => All != exceptions.Contains(key);
    internal IEnumerable<Item> Selection => Rows.Where(r => Selected(r.Key));

    private long sequence, selecting;
    private bool replay;

    internal long BeginSelection() => selecting = ++sequence;

    internal bool ReplaySelection(Change change)
    {
        // A new ItemsSource never inherits the previous range selection.
        // Restore it immediately, even while the user command is pending.
        if (change.HasFlag(Change.Rows)) return true;
        if ((change & (Change.Selection | Change.End)) == 0) return false;
        if (selecting == 0) return true;
        replay = true;
        return false;
    }

    internal bool FinishSelection(long request, out bool refresh)
    {
        refresh = false;
        if (selecting != request) return false;
        selecting = 0;
        refresh = replay;
        replay = false;
        return true;
    }

    internal void SelectAll(bool selected)
    {
        All = selected;
        exceptions.Clear();
    }

    internal bool Select(string key, bool selected)
    {
        if (!Items.ContainsKey(key)) return false;
        return All == selected ? exceptions.Remove(key) : exceptions.Add(key);
    }

    internal Change Apply(JsonElement value)
    {
        var revision = value.Number("revision");
        if (revision != 0 && revision < Latest) return Change.None;
        string kind = value.Str("kind");
        if (revision != 0)
        {
            if (revision != Latest) order.Clear();
            Latest = revision;
            // A refresh can announce the destination before its replacement
            // rows arrive. Gestures on the old list keep the old revision.
            if (Rows.Count == 0 || kind is "reset" or "end" or "navigationError" or "status")
                Revision = revision;
        }
        switch (kind)
        {
            case "reset":
                Items.Clear();
                Rows.Clear();
                order.Clear();
                SelectAll(false);
                selecting = 0;
                replay = false;
                Complete = false;
                // A failed navigation replays the previous directory. Keep
                // the error until a different location or a new user action.
                Status = default;
                return Change.Rows | Change.Status;
            case "location":
                if (Location.ValueKind != JsonValueKind.Object || !JsonElement.DeepEquals(Location.Field("location"), value.Field("location")))
                    Status = Error = default;
                Location = value.Clone();
                return Change.Header | Change.Status;
            case "end":
                Complete = true;
                return Change.End | Change.Status;
            case "navigationError":
                Error = value.Field("reason").Clone();
                return Change.Status;
            case "status":
                Status = value.Field("reason").Clone();
                return Change.Status;
            case "rows": return ApplyBlock(value.Field("block"));
            default: return Change.None;
        }
    }

    private Change ApplyBlock(JsonElement block)
    {
        int from = 0;
        if (block.Field("insert") is { ValueKind: JsonValueKind.Array } insert)
        {
            if (insert.GetArrayLength() == 0) return Change.None;
            // The offsets are in the merged list. Move each existing item
            // only once, and avoid a copy for append-only batches.
            from = insert[0][0].GetInt32();
            var previous = Rows;
            if (from < previous.Count) Rows = new(previous.Count + insert.GetArrayLength());
            int i = 0;
            foreach (var pair in insert.EnumerateArray())
            {
                int at = pair[0].GetInt32();
                if (previous != Rows)
                    while (Rows.Count < at && i < previous.Count) Rows.Add(previous[i++]);
                var data = pair[1];
                string key = Native.FileName(data.Field("key"));
                var row = new Item(key, data);
                if (!Items.TryAdd(key, row)) continue;
                Rows.Add(row);
                if (All) exceptions.Add(key);
            }
            if (previous != Rows)
                while (i < previous.Count) Rows.Add(previous[i++]);
        }
        else if (block.Field("update") is { ValueKind: JsonValueKind.Array } update)
        {
            foreach (var data in update.EnumerateArray())
                if (Items.TryGetValue(Native.FileName(data.Field("key")), out var row)) row.Data = new(row.Key, data);
            return Change.Detail;
        }
        else if (block.Field("remove") is { ValueKind: JsonValueKind.Array } remove)
        {
            foreach (var name in remove.EnumerateArray())
            {
                string key = Native.FileName(name);
                Items.Remove(key);
                exceptions.Remove(key);
            }
            Rows.RemoveAll(row => !Items.ContainsKey(row.Key));
        }
        else if (block.Field("order") is { ValueKind: JsonValueKind.Array } names)
        {
            int start = block.Int("start");
            if (start == 0) order.Clear();
            if (order.Count != start) return Change.None;
            foreach (var name in names.EnumerateArray())
            {
                if (!Items.TryGetValue(Native.FileName(name), out var row)) return Change.None;
                order.Add(row);
            }
            if (order.Count != Rows.Count) return Change.None;
            (Rows, order) = (order, Rows);
            order.Clear();
        }
        else
        {
            if (block.Field("all").ValueKind is JsonValueKind.True or JsonValueKind.False)
                SelectAll(block.Flag("all"));
            else if (block.Field("keys") is { ValueKind: JsonValueKind.Array } keys)
                foreach (var key in keys.EnumerateArray()) Select(Native.FileName(key), block.Flag("selected"));
            else return Change.None;
            return Change.Selection;
        }
        for (int i = from; i < Rows.Count; ++i) Rows[i].Position = i;
        return Change.Rows;
    }
}
