// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Collections.ObjectModel;
using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Input;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Data;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Windows.System;
using Windows.UI.Core;
using static MokeTerminal.FileListing;

// ISelectionInfo returns this concrete collection across the ABI, including
// when no row is selected. Register its vector view for native builds.
[assembly: WinRT.GeneratedWinRTExposedExternalType(typeof(List<ItemIndexRange>))]

namespace MokeTerminal;

// Exposing a range source lets ListView maintain selection intervals.
// Without it SelectAll builds a WinRT object for every selected item.
internal sealed partial class FileKeys(string[] keys) : ReadOnlyCollection<string>(keys), IItemsRangeInfo, ISelectionInfo
{
    // Rows arrive from the host in directory order, independently of
    // scrolling. The source owns no disk handles or outstanding reads.
    public void RangesChanged(ItemIndexRange visibleRange, IReadOnlyList<ItemIndexRange> trackedItems) { }
    private List<ItemIndexRange> ranges = [];
    public void Dispose() => ranges.Clear();
    public IReadOnlyList<ItemIndexRange> GetSelectedRanges() => ranges;
    public bool IsSelected(int index) => ranges.Any(item => item.FirstIndex <= index && index <= item.LastIndex);

    public void SelectRange(ItemIndexRange itemIndexRange)
    {
        int first = itemIndexRange.FirstIndex, last = itemIndexRange.LastIndex;
        int at = 0;
        while (at < ranges.Count && ranges[at].LastIndex < first - 1) ++at;
        int end = at;
        while (end < ranges.Count && ranges[end].FirstIndex <= last + 1)
        {
            first = Math.Min(first, ranges[end].FirstIndex);
            last = Math.Max(last, ranges[end].LastIndex);
            ++end;
        }
        ranges.RemoveRange(at, end - at);
        ranges.Insert(at, new ItemIndexRange(first, (uint)(last - first + 1)));
    }

    public void DeselectRange(ItemIndexRange itemIndexRange)
    {
        var result = new List<ItemIndexRange>();
        int first = itemIndexRange.FirstIndex, last = itemIndexRange.LastIndex;
        foreach (var range in ranges)
        {
            if (range.LastIndex < first || range.FirstIndex > last) result.Add(range);
            else
            {
                if (range.FirstIndex < first)
                    result.Add(new ItemIndexRange(range.FirstIndex, (uint)(first - range.FirstIndex)));
                if (range.LastIndex > last)
                    result.Add(new ItemIndexRange(last + 1, (uint)(range.LastIndex - last)));
            }
        }
        ranges = result;
    }
}

public sealed partial class FileInspector
{
    private string[] keys = [];
    private bool updating, wide, focusAfterReset;
    private readonly Dictionary<ListViewItem, FileCell> realized = [];
    private ScrollViewer? scroller;
    private readonly DispatcherTimer render = new() { Interval = TimeSpan.FromMilliseconds(30) };
    private readonly DispatcherTimer anchorTimer = new() { Interval = TimeSpan.FromMilliseconds(100) };
    private Change pending;
    private (string Key, int Offset)? anchor;
    private string prefix = "";
    private long lastLetter;
    private int HeaderHeight => Up.Visibility == Visibility.Visible ? 32 : 0;

    private static T? Under<T>(DependencyObject node) where T : DependencyObject
    {
        if (node is T match) return match;
        for (int i = 0; i < VisualTreeHelper.GetChildrenCount(node); ++i)
            if (Under<T>(VisualTreeHelper.GetChild(node, i)) is { } found) return found;
        return null;
    }

    private void SetupTable()
    {
        render.Tick += (_, _) => RenderTable();
        anchorTimer.Tick += (_, _) => SaveAnchor();
        Files.Loaded += (_, _) =>
        {
            if (scroller != null || Under<ScrollViewer>(Files) is not { } found) return;
            scroller = found;
            found.ViewChanged += (_, _) =>
            {
                if (view != 0 && !updating && !anchorTimer.IsEnabled) anchorTimer.Start();
            };
        };
        Files.ContainerContentChanging += (_, e) =>
        {
            if (e.ItemContainer is not ListViewItem container) return;
            if (e.InRecycleQueue) { realized.Remove(container); return; }
            if (container.ContentTemplateRoot is not FileCell cell || e.Item is not string key ||
                !listing.Items.TryGetValue(key, out var item)) return;
            realized[container] = cell;
            cell.Present(container, item, wide);
            e.Handled = true;
        };
        SizeChanged += (_, e) =>
        {
            bool time = e.NewSize.Width >= 420;
            if (wide == time) return;
            wide = time;
            RefreshCells();
        };
        SetupPointerSelection();
        Files.SelectionChanged += Selected;
        Files.PreviewKeyDown += ListKey;
        Files.CharacterReceived += Jump;
        Files.AddHandler(DoubleTappedEvent, new DoubleTappedEventHandler((_, e) =>
        {
            if (Hit(e.OriginalSource) is not { } item) return;
            e.Handled = true;
            OpenItem(item);
        }), true);
        Files.RightTapped += (_, e) =>
        {
            e.Handled = true;
            var row = Hit(e.OriginalSource);
            if (row != null && !listing.Selected(row.Key)) Files.SelectedItem = row.Key;
            ShowActions(Files, row != null, e.GetPosition(Files));
        };
    }

    private ListViewItem? Container(object? source)
    {
        for (var at = source as DependencyObject; at != null && at != Files; at = VisualTreeHelper.GetParent(at))
            if (at is ListViewItem row) return row;
        return null;
    }

    private Item? Hit(object source) =>
        Container(source) is { } row && Files.ItemFromContainer(row) is string key
            ? listing.Items.GetValueOrDefault(key) : null;

    private void RestoreCursor(int index, string key, FocusState state)
    {
        var expected = keys;
        DispatcherQueue.TryEnqueue(() =>
        {
            if (keys != expected || XamlRoot == null || !ContainsFocus(Files)) return;
            int at = listing.Items.GetValueOrDefault(key)?.Position ?? Math.Min(index, keys.Length - 1);
            if (at >= 0 && Files.ContainerFromIndex(at) is ListViewItem row) row.Focus(state);
        });
    }

    private void RefreshCells()
    {
        foreach (var (container, cell) in realized)
            if (Files.ItemFromContainer(container) is string key && listing.Items.TryGetValue(key, out var row))
                cell.Present(container, row, wide);
    }

    private (string Key, int Offset)? Top()
    {
        int y = (int)Math.Round(scroller?.VerticalOffset ?? 0) - HeaderHeight;
        return y >= 0 && y / 32 < keys.Length ? (keys[y / 32], y % 32) : null;
    }

    private void SaveAnchor()
    {
        anchorTimer.Stop();
        if (view == 0 || listing.Revision == 0 || keys.Length == 0 || updating) return;
        var top = Top();
        Command("anchor", new() { ["key"] = top is { } item ? Native.FileKey(item.Key) : null, ["offset"] = top?.Offset ?? 0 });
    }

    private void ResetTable()
    {
        EndPointerSelection();
        render.Stop();
        anchorTimer.Stop();
        pending = Change.None;
        anchor = null;
        prefix = "";
        // A disappearing item must not move keyboard focus into a sibling
        // terminal. Keep it on a stable control until the new list arrives.
        if (view == 0) focusAfterReset = false;
        else if (ContainsFocus(Files))
        {
            focusAfterReset = true;
            FilterButton.Focus(FocusState.Programmatic);
        }
        updating = true;
        keys = [];
        Files.ItemsSource = null;
        realized.Clear();
        updating = false;
    }

    private void UpdateTable(Change change, JsonElement data)
    {
        if ((change & (Change.Rows | Change.Detail | Change.End | Change.Selection)) == 0) return;
        pending |= change;
        if (change.HasFlag(Change.End) && data.Field("anchor") is { ValueKind: JsonValueKind.Object } saved)
            anchor = (Native.FileName(saved.Field("key")), saved.Int("offset"));
        if (change.HasFlag(Change.End) || keys.Length == 0 && listing.Rows.Count != 0) RenderTable();
        else if (!render.IsEnabled) render.Start();
    }

    private void RenderTable()
    {
        render.Stop();
        var change = pending;
        pending = Change.None;
        updating = true;
        try
        {
            if (change.HasFlag(Change.Rows))
            {
                anchor ??= Top();
                var focused = XamlRoot == null ? null : Container(FocusManager.GetFocusedElement(XamlRoot));
                int cursor = focused == null ? -1 : Files.IndexFromContainer(focused);
                var state = focused?.FocusState ?? FocusState.Unfocused;
                string? key = cursor >= 0 && cursor < keys.Length ? keys[cursor] : null;
                var next = new string[listing.Rows.Count];
                for (int i = 0; i < next.Length; ++i) next[i] = listing.Rows[i].Key;
                keys = next;
                Files.ItemsSource = new FileKeys(keys);
                if (key != null) RestoreCursor(cursor, key, state);
            }
            else if (change.HasFlag(Change.Detail)) RefreshCells();
            if (listing.ReplaySelection(change)) ApplySelection();
            if (focusAfterReset)
            {
                focusAfterReset = false;
                var expected = listing;
                DispatcherQueue.TryEnqueue(() =>
                {
                    if (listing == expected && !window.OffTerminal && !window.Modal &&
                        (ContainsFocus(FilterButton) || ContainsFocus(Files))) FocusList();
                });
            }
            if (anchor is { } at && listing.Items.TryGetValue(at.Key, out var row))
            {
                var expected = listing;
                double offset = HeaderHeight + row.Position * 32.0 + at.Offset;
                DispatcherQueue.TryEnqueue(() =>
                {
                    if (listing == expected) scroller?.ChangeView(null, offset, null, true);
                });
            }
            anchor = null;
        }
        finally { updating = false; }
    }

    private void ApplySelection()
    {
        if (keys.Length == 0) return;
        if (listing.SelectedCount == keys.Length) { Files.SelectRange(EntireList()); return; }
        if (Files.SelectedRanges.Count != 0) Files.DeselectRange(EntireList());
        if (listing.SelectedCount == 0) return;
        int first = -1;
        for (int i = 0; i <= keys.Length; i++)
        {
            if (i < keys.Length && listing.Selected(keys[i]))
            {
                if (first < 0) first = i;
            }
            else if (first >= 0)
            {
                Files.SelectRange(new ItemIndexRange(first, (uint)(i - first)));
                first = -1;
            }
        }
    }

    private void Selected(object sender, SelectionChangedEventArgs args)
    {
        foreach (var (container, cell) in realized) cell.Highlight(container.IsSelected);
        if (updating || syncing || view == 0) return;
        var ranges = Files.SelectedRanges.Select(r => (First: r.FirstIndex, Last: r.LastIndex)).ToArray();
        int count = ranges.Sum(r => r.Last - r.First + 1);
        if (listing.Complete && keys.Length != 0 && keys.Length == listing.Rows.Count)
        {
            if (count == keys.Length) { SendAll(true); return; }
            if (count == 0 || (listing.All && count < keys.Length / 2)) SendAll(false);
            if (count == 0) return;
        }
        var add = new List<string>();
        var remove = new List<string>();
        int interval = 0;
        for (int i = 0; i < keys.Length; ++i)
        {
            while (interval < ranges.Length && i > ranges[interval].Last) ++interval;
            bool on = interval < ranges.Length && i >= ranges[interval].First;
            if (listing.Select(keys[i], on)) (on ? add : remove).Add(keys[i]);
        }
        foreach (var chunk in remove.Chunk(2000)) SelectionCommand("select", new() { ["selected"] = false, ["keys"] = Keys(chunk) });
        foreach (var chunk in add.Chunk(2000)) SelectionCommand("select", new() { ["selected"] = true, ["keys"] = Keys(chunk) });
    }

    private void SelectionCommand(string action, JsonObject args)
    {
        var source = listing;
        long request = source.BeginSelection();
        void Complete(JsonElement reply)
        {
            if (source != listing || !source.FinishSelection(request, out bool replay)) return;
            if (!reply.Ok()) Command("show");
            if (replay) UpdateTable(Change.Selection, default);
        }
        if (!Command(action, args, Complete)) Complete(default);
    }

    private static JsonArray Keys(IEnumerable<string> names) => new([.. names.Select(Native.FileKey)]);

    private ItemIndexRange EntireList() => new(0, (uint)keys.Length);

    private void SelectEverything()
    {
        if (keys.Length > 0) Files.SelectRange(EntireList());
    }

    private void SendAll(bool selected)
    {
        var loc = listing.Location;
        listing.SelectAll(selected);
        SelectionCommand("selectAll", new()
        {
            ["selected"] = selected, ["count"] = keys.Length, ["hidden"] = loc.Flag("hidden"), ["filter"] = loc.Str("filter")
        });
    }

    private void CopyPaths()
    {
        if (listing.SelectedCount > 2000) Command("copySelection", new() { ["count"] = listing.SelectedCount });
        else if (listing.SelectedCount != 0)
            Command("copyPath", new() { ["keys"] = Keys(listing.Selection.Select(r => r.Key)) });
    }

    private void OpenItem(Item item)
    {
        if (listing.Disconnected || Editing) return;
        if (item.Data.Directory) Navigate("enter", new() { ["key"] = Native.FileKey(item.Key) });
        else Command("preview", new() { ["key"] = Native.FileKey(item.Key) });
    }

    private static bool Down(VirtualKey key) =>
        (InputKeyboardSource.GetKeyStateForCurrentThread(key) & CoreVirtualKeyStates.Down) != 0;

    private void Jump(UIElement sender, CharacterReceivedRoutedEventArgs e)
    {
        if (Busy || char.IsControl(e.Character) || Down(VirtualKey.Control) || Down(VirtualKey.Menu)) return;
        long now = Environment.TickCount64;
        string letter = e.Character.ToString();
        bool cycle = now - lastLetter <= 900 && prefix.Equals(letter, StringComparison.CurrentCultureIgnoreCase);
        prefix = cycle || now - lastLetter > 900 ? letter : prefix + letter;
        lastLetter = now;
        int start = cycle ? Files.SelectedIndex + 1 : 0;
        for (int i = 0; i < keys.Length; ++i)
        {
            int index = (start + i) % keys.Length;
            if (!listing.Items.TryGetValue(keys[index], out var item) ||
                !item.Data.Name.StartsWith(prefix, StringComparison.CurrentCultureIgnoreCase)) continue;
            e.Handled = true;
            Files.SelectedItem = item.Key;
            Files.ScrollIntoView(item.Key);
            RestoreCursor(index, item.Key, FocusState.Keyboard);
            break;
        }
    }

    private void ListKey(object sender, KeyRoutedEventArgs e)
    {
        if (e.Handled || Busy || window.Modal || !ContainsFocus(Files) || e.OriginalKey == (VirtualKey)0xE5) return;
        if (press != null)
        {
            EndPointerSelection();
            if (e.Key == VirtualKey.Escape) { e.Handled = true; return; }
        }
        var key = e.Key;
        var cursor = Hit(e.OriginalSource) ?? (Files.SelectedItem is string name ? listing.Items.GetValueOrDefault(name) : null);
        bool ctrl = Down(VirtualKey.Control), shift = Down(VirtualKey.Shift), alt = Down(VirtualKey.Menu);
        Action? run = (ctrl, shift, alt, key) switch
        {
            (false, false, false, VirtualKey.F2) when listing.Location.Flag("writable") && listing.SelectedCount == 1 &&
                !listing.Disconnected => () => Command("rename", new() { ["key"] = Native.FileKey(listing.Selection.First().Key) }),
            (false, false, false, VirtualKey.Delete) when listing.Location.Flag("writable") && listing.SelectedCount != 0 &&
                !listing.Disconnected => () => Command("delete", new() { ["keys"] = Keys(listing.Selection.Select(row => row.Key)) }),
            (false, false, false, VirtualKey.Space) when cursor != null && !cursor.Data.Directory => () => OpenItem(cursor),
            (true, false, false, VirtualKey.A) => SelectEverything,
            (true, true, false, VirtualKey.C) => CopyPaths,
            (true, false, false, VirtualKey.L) when !listing.Disconnected => EditPath,
            (true, false, false, VirtualKey.F) when !listing.Disconnected => () => ShowFilter(true),
            (false, false, false, VirtualKey.F5) when !listing.Disconnected => () => Navigate("refresh"),
            (false, false, false, VirtualKey.Escape) => window.LeaveFileList,
            (false, false, true, VirtualKey.Up) or (false, false, false, VirtualKey.Back)
                when Up.Visibility == Visibility.Visible => () => Navigate("parent"),
            (false, false, false, VirtualKey.Enter) when cursor != null => () => OpenItem(cursor),
            (false, false, false, VirtualKey.Application) or (false, true, false, VirtualKey.F10) =>
                () => ShowActions(Files, listing.SelectedCount > 0),
            _ => null
        };
        if (run == null) return;
        e.Handled = true;
        window.ClaimShortcut((uint)key);
        if (!e.KeyStatus.WasKeyDown) run();
    }
}
