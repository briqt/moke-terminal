// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

#nullable enable
using System.Text.Json;
using System.Text.Json.Nodes;

namespace MokeTerminal;

// Shared edges stay in physical pixels until the final XAML placement.
internal readonly record struct PaneRect(int Left, int Top, int Right, int Bottom)
{
    internal int Width => Right - Left;
    internal int Height => Bottom - Top;
    internal static PaneRect Read(JsonElement value) =>
        new(value[0].GetInt32(), value[1].GetInt32(), value[2].GetInt32(), value[3].GetInt32());
}

internal sealed class PaneLayout
{
    internal readonly double Scale;
    internal readonly int Strip, CellWidth, CellHeight, PadWidth, PadHeight;
    internal readonly Dictionary<ulong, PaneRect> Slots = [];
    internal readonly List<(PaneRect Rect, bool Vertical)> Lines = [];
    internal readonly bool Separate, Busy;
    private readonly JsonObject input = new();
    private readonly JsonElement bounds;

    internal PaneLayout(TabList.Tab tab, int width, int height, double scale, uint font, bool covered = false)
    {
        Scale = scale;
        Strip = (int)Math.Round(26 * scale, MidpointRounding.AwayFromZero);
        uint dpi = (uint)Math.Round(96 * scale);
        // Ask the native renderer for its rounded cell advances and padding.
        int first = Native.moke_measure(dpi, 1, 1, font, out var one);
        int second = Native.moke_measure(dpi, 2, 2, font, out var two);
        Busy = first == Native.Busy || second == Native.Busy;
        if (first != 0 || second != 0) return;
        CellWidth = (int)(two.Width - one.Width);
        CellHeight = (int)(two.Height - one.Height);
        PadWidth = (int)one.Width - CellWidth;
        PadHeight = (int)one.Height - CellHeight;
        input = new JsonObject
        {
            ["tree"] = JsonNode.Parse(tab.Tree.GetRawText()),
            ["bounds"] = new JsonArray(0, 0, width, height),
            ["scale"] = scale, ["strip"] = Strip, ["includeCovered"] = covered,
            ["cell"] = new JsonArray(CellWidth, CellHeight),
            ["chrome"] = new JsonArray(PadWidth, PadHeight + Strip)
        };
        var answer = Ask(new() { ["ask"] = "geometry" });
        bounds = answer.Field("bounds");
        if (bounds.ValueKind != JsonValueKind.Array) return;
        Separate = bounds[1].GetInt32() == 0;
        foreach (var pane in answer.Field("panes").EnumerateArray())
            Slots.Add(pane.Number("view"), PaneRect.Read(pane.Field("rect")));
        foreach (var line in answer.Field("dividers").EnumerateArray())
            Lines.Add((PaneRect.Read(line.Field("rect")), line.Str("axis") == "row"));
    }

    internal (int Columns, int Rows) GridSize(PaneRect rect) => (
        Math.Clamp((rect.Width - PadWidth) / CellWidth, 2, 1024),
        Math.Clamp((rect.Height - Strip - PadHeight) / CellHeight, 2, 512));

    internal JsonElement Ask(JsonObject question)
    {
        foreach (var pair in input) question[pair.Key] = pair.Value?.DeepClone();
        return Native.Layout(question);
    }

    internal JsonObject Measurements(JsonElement area = default) => new()
    {
        ["scale"] = Scale,
        ["cell"] = input["cell"]!.DeepClone(),
        ["chrome"] = input["chrome"]!.DeepClone(),
        ["bounds"] = JsonNode.Parse((area.ValueKind == JsonValueKind.Array ? area : bounds).GetRawText())
    };

    internal JsonObject? Place(JsonObject question)
    {
        var result = Ask(question);
        return result.Field("highlight").ValueKind == JsonValueKind.Array ? Measurements(result.Field("bounds")) : null;
    }
}
