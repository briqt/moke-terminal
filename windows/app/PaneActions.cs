// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Xaml.Controls;

namespace MokeTerminal;

internal static partial class Strings
{
    internal static string SplitTitle => Zh ? "拆分" : "Split";
    internal static string SplitRight => Zh ? "向右拆分" : "Split right";
    internal static string SplitDown => Zh ? "向下拆分" : "Split down";
    internal static string SplitHint => Zh ? "按住 Alt 点击，在右侧拆分。" : "Alt+click to split on the right.";
    internal static string NoSpace => Zh ? "空间不足，无法拆分。" : "Not enough room to split.";
    internal static string PaneChangeFailed => Zh ? "无法更改窗格布局。" : "Couldn’t change the pane layout.";
    internal static string ZoomPane(bool restore) => restore ? (Zh ? "还原窗格" : "Restore pane") : (Zh ? "放大窗格" : "Zoom pane");
    internal static string FoldTab(bool expand) => expand ? (Zh ? "展开标签" : "Expand tab") : (Zh ? "折叠标签" : "Collapse tab");
    internal static string EqualPanes => Zh ? "均分窗格" : "Equalize panes";
    internal static string SeparatePane => Zh ? "拆成独立标签" : "Move to new tab";
    internal static string UndoLayout => Zh ? "撤销上一步布局" : "Undo layout change";
    internal static string UndoClose => Zh ? "撤销关闭" : "Undo close";
    internal static string MovePane => Zh ? "移动窗格" : "Move pane";
    internal static string MergeTab => Zh ? "并入标签" : "Merge tab";
    internal static string PaneSide(string zone) => zone switch
    {
        "left" => Zh ? "左侧" : "Left",
        "right" => Zh ? "右侧" : "Right",
        "top" => Zh ? "上方" : "Above",
        "bottom" => Zh ? "下方" : "Below",
        _ => Zh ? "对调" : "Swap"
    };
    internal static string PaneName(string title, int i, int total) =>
        Zh ? $"{title}，第 {i} 个窗格，共 {total} 个" : $"{title}, pane {i} of {total}";
}

public sealed partial class MainWindow
{
    private bool RejectedSplit(SessionRow row, JsonElement reply)
    {
        if (reply.Ok() || reply.Str("code") is not ("noSpace" or "stale" or "missing" or "invalid" or "unchanged")) return false;
        if (tabs.Get(row.Id) == null && row.State.ValueKind == JsonValueKind.Undefined) Remove(row, false);
        LayoutIssue(reply.Str("code"));
        return true;
    }

    private void LayoutIssue(string code)
    {
        if (code is "unchanged" or "cancelled" or "closed") return;
        Notify(NoticeKind.Failure, "pane", code == "noSpace" ? Strings.NoSpace : Strings.PaneChangeFailed, passes: true);
    }

    private void EditLayout(SessionRow row, string kind, JsonObject? args = null)
    {
        if (!CanArrange || !Alive(row) || tabs.Revision is not { } revision) return;
        long origin = navigationEpoch;
        args ??= new();
        args["kind"] = kind;
        args["revision"] = revision;
        host.Send("layout", row.Id, args, result =>
        {
            if (!result.Ok()) { LayoutIssue(result.Str("code")); return; }
            var data = result.Field("data");
            tabs.Receive(data);
            if (!CanArrange) return;
            if (origin == navigationEpoch && tabs.Revision == data.Number("revision") &&
                FindSession(data.Number("current")) is { Hidden: false } selected && selected != current)
                Switch(selected);
            else ReconcilePanes();
        });
    }

    private void Zoom(SessionRow row)
    {
        if (tabs.Get(row.Id) is { Views.Length: > 1 } tab)
            EditLayout(row, "zoom", new() { ["enabled"] = tab.Zoom != row.Id });
    }

    private Action? PaneShortcut(uint vk, uint mods)
    {
        if (!CanArrange || current is not { } row || expandOnce || paneMenu != null || RowBusy) return null;
        if (vk == 27 && separatorDrag != null) return CancelSeparator;
        if (mods == 20 && view.HasFocus)
        {
            if (vk is 187 or 107) return () => SplitPane(row, "right");
            if (vk is 189 or 109) return () => SplitPane(row, "bottom");
        }
        if (tabs.Get(row.Id) is not { Views.Length: > 1 } || layout is not { } frame) return null;
        if (mods == 12 && vk == 'Z') return () => Zoom(row);
        if (mods is not (16 or 20) || vk is < 37 or > 40) return null;
        string side = vk switch { 37 => "left", 38 => "top", 39 => "right", _ => "bottom" };
        return () =>
        {
            if (mods == 20)
            {
                var args = frame.Measurements();
                args["side"] = side;
                EditLayout(row, "adjust", args);
            }
            else
            {
                var answer = frame.Ask(new() { ["ask"] = "neighbor", ["view"] = row.Id, ["side"] = side });
                if (FindSession(answer.Number("view")) is { } nextRow) Switch(nextRow);
            }
        };
    }

    // Menus outlive their layout snapshot. Validate the owner and ask for
    // fresh measurements before placing a session in a different slot.
    internal void PaneActions(MenuFlyout menu, SessionRow row, Action<Action> choose, bool splitOnly = false)
    {
        if (!CanArrange || tabs.Get(row.Id) is not { } tab) return;
        var revision = tabs.Revision;
        var attempt = row.Remote?.Attempt;
        MenuFlyoutItem Item(string text, bool enabled, Action run, string keys = "")
        {
            var item = new MenuFlyoutItem { Text = text, IsEnabled = enabled, KeyboardAcceleratorTextOverride = keys };
            item.Click += (_, _) => choose(() =>
            {
                if (CanArrange && Alive(row) && row.Remote?.Attempt == attempt && revision == tabs.Revision) run();
            });
            return item;
        }
        if (menu.Items.Count > 0) menu.Items.Add(new MenuFlyoutSeparator());
        menu.Items.Add(Item(Strings.SplitRight, SplitPlacement(row, "right") != null, () => SplitPane(row, "right"), "Alt+Shift++"));
        menu.Items.Add(Item(Strings.SplitDown, SplitPlacement(row, "bottom") != null, () => SplitPane(row, "bottom"), "Alt+Shift+-"));
        if (splitOnly) return;
        bool multiple = tab.Views.Length > 1;
        if (multiple)
        {
            menu.Items.Add(Item(Strings.ZoomPane(tab.Zoom == row.Id), true, () => Zoom(row), "Ctrl+Shift+Z"));
            menu.Items.Add(Item(Strings.FoldTab(foldedTabs.Contains(tab.First)), true, () => ToggleTab(tab.First)));
            menu.Items.Add(Item(Strings.EqualPanes, true, () => EditLayout(row, "equalize")));
            menu.Items.Add(Item(Strings.SeparatePane, true, () => EditLayout(row, "detach", new() { ["at"] = tab.Index + 1 })));
        }
        if (tabs.CanUndo) menu.Items.Add(Item(Strings.UndoLayout, true, () => EditLayout(row, "undo")));
        if (undo.Count != 0)
        {
            var closed = undo[^1].Row;
            menu.Items.Add(Item(Strings.UndoClose, restoring == null, () => { if (closed.Hidden) Undo(closed); }));
        }
        foreach (bool whole in new[] { false, true })
        {
            if (whole && !multiple) continue;
            var targets = new MenuFlyoutSubItem { Text = whole ? Strings.MergeTab : Strings.MovePane };
            foreach (var target in sessions)
            {
                if (target.Hidden || row == target || tabs.Get(target.Id) is not { } to || (whole && tab == to)) continue;
                if (MeasurePanes(to) is not { } frame) continue;
                var sides = new MenuFlyoutSubItem { Text = target.Caption };
                foreach (string side in new[] { "left", "right", "top", "bottom", "center" })
                {
                    bool swap = side == "center";
                    if (swap && (whole || !multiple)) continue;
                    JsonObject? Place(PaneLayout? area)
                    {
                        var question = new JsonObject
                        {
                            ["ask"] = "place", ["view"] = row.Id, ["target"] = target.Id,
                            ["drag"] = whole ? "tab" : "pane", ["zone"] = side
                        };
                        if (tab != to) question["source"] = JsonNode.Parse(tab.Tree.GetRawText());
                        return area?.Place(question);
                    }
                    sides.Items.Add(Item(Strings.PaneSide(side), Place(frame) != null, () =>
                    {
                        if (!Alive(target) || Place(MeasurePanes(to)) is not { } args) return;
                        args["target"] = target.Id;
                        args["side"] = side;
                        EditLayout(row, swap ? "swap" : whole ? "merge" : "move", args);
                    }));
                }
                targets.Items.Add(sides);
            }
            if (targets.Items.Count != 0) menu.Items.Add(targets);
        }
    }
}
