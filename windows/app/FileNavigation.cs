// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Windows.Foundation;
using Windows.System;
using static MokeTerminal.MainWindow;

namespace MokeTerminal;

public sealed partial class FileInspector
{
    private void Navigate(string action, JsonObject? args = null)
    {
        SaveAnchor();
        CancelSubmission();
        listing.Error = default;
        Status();
        FocusList();
        Command(action, args);
    }

    private void CancelSubmission()
    {
        ++submission;
        accepted = false;
        destination = null;
    }

    private void EditPath()
    {
        if (listing.Disconnected || view == 0 || menu != null) return;
        var location = listing.Location.Field("location");
        syncing = true;
        PathBox.Text = location.Field("path").ValueKind == JsonValueKind.String
            ? location.Str("path") : location.Str("display");
        syncing = false;
        PathBox.Visibility = Visibility.Visible;
        Trail.Visibility = Tools.Visibility = Visibility.Collapsed;
        PathBox.Focus(FocusState.Programmatic);
        PathBox.SelectAll();
    }

    private void EndPath()
    {
        CancelSubmission();
        bool focus = ContainsFocus(PathBox);
        PathBox.Visibility = Visibility.Collapsed;
        Trail.Visibility = Tools.Visibility = Visibility.Visible;
        listing.Error = default;
        DrawPath();
        Status();
        if (focus) FocusList();
    }

    private void SubmitPath()
    {
        SaveAnchor();
        CancelSubmission();
        long request = submission;
        listing.Error = default;
        Status();
        Command("navigate", new() { ["typed"] = true, ["path"] = PathBox.Text }, reply =>
        {
            if (request != submission) return;
            accepted = reply.Ok();
            if (!accepted)
            {
                listing.Error = reply.Clone();
                MessageText.Text = Native.Message(reply.Str("code"), Strings.Language == "zh") ?? "";
                MessageArea.Visibility = Visibility.Visible;
                Retry.Visibility = Visibility.Collapsed;
            }
        });
    }

    private void ShowFilter(bool show)
    {
        if (show)
        {
            Filter.Visibility = Visibility.Visible;
            Filter.Focus(FocusState.Programmatic);
            Filter.SelectAll();
        }
        else
        {
            bool focus = ContainsFocus(Filter);
            Filter.Text = "";
            Filter.Visibility = Visibility.Collapsed;
            if (focus) FocusList();
        }
    }

    private void EditKey(object sender, KeyRoutedEventArgs e)
    {
        if (composing || e.Handled || e.OriginalKey == (VirtualKey)0xE5) return;
        if (e.Key is not (VirtualKey.Enter or VirtualKey.Escape)) return;
        e.Handled = true;
        window.ClaimShortcut((uint)e.Key);
        if (e.KeyStatus.WasKeyDown) return;
        if (ReferenceEquals(sender, PathBox))
        {
            if (e.Key == VirtualKey.Enter) SubmitPath();
            else EndPath();
        }
        else if (e.Key == VirtualKey.Escape) ShowFilter(false);
        else FocusList();
    }

    private void Configure(string? sort = null, bool? hidden = null)
    {
        var loc = listing.Location;
        string current = loc.Str("sort");
        if (current.Length == 0 || listing.Disconnected) return;
        Command("view", new()
        {
            ["sort"] = sort ?? current,
            ["reverse"] = sort == null ? loc.Flag("reverse") : sort == current && !loc.Flag("reverse"),
            ["filter"] = Filter.Text, ["hidden"] = hidden ?? loc.Flag("hidden")
        });
    }

    private static JsonObject Query(string kind) => new()
    {
        ["ask"] = "files", ["zh"] = Strings.Language == "zh", ["kind"] = kind
    };

    private (double Width, string Host, string Parts, bool Disabled) oldTrail;

    private void DrawPath()
    {
        if (session == null || menu != null || PathBox.Visibility == Visibility.Visible || Trail.ActualWidth <= 0) return;
        var loc = listing.Location;
        bool remote = session.Remote != null;
        string label = remote ? loc.Str("host") : Word("local");
        if (label.Length == 0) label = session.Remote?.Target.Label ?? "";
        var signature = (Trail.ActualWidth, label, loc.Field("segments").ToString(), listing.Disconnected);
        if (signature == oldTrail) return;
        oldTrail = signature;
        if (ContainsFocus(Crumbs)) FocusList();
        Crumbs.Children.Clear();
        double width = Math.Max(0, Trail.ActualWidth - 12);
        Button Part(string name, double limit, bool header = false)
        {
            var line = new StackPanel { Spacing = 5, Orientation = Orientation.Horizontal };
            if (header)
                line.Children.Add(new ContentControl { Style = StyleFor(remote ? "HostIcon" : "ConsoleIcon"), Width = 15, Height = 15 });
            else
                Crumbs.Children.Add(new TextBlock { Text = "›", Style = StyleFor("Subtle"), Margin = new Thickness(2, 0, 2, 0) });
            line.Children.Add(new TextBlock
            {
                Text = name, FontSize = 12, TextTrimming = TextTrimming.CharacterEllipsis,
                VerticalAlignment = VerticalAlignment.Center, MaxWidth = Math.Max(0, limit - (header ? 28 : 8))
            });
            var button = new Button
            {
                Content = line, Style = StyleFor("Quiet"), Height = 28, Padding = new Thickness(4, 0, 4, 0),
                IsEnabled = !listing.Disconnected
            };
            Describe(button, name);
            Crumbs.Children.Add(button);
            return button;
        }
        var owner = Part(label, Math.Max(56, width * 0.42), true);
        owner.Click += (_, _) =>
        {
            if (remote) Navigate("navigate", new() { ["path"] = "/" });
            else ShowPlaces(owner);
        };
        if (loc.Field("segments") is not { ValueKind: JsonValueKind.Array } segments || segments.GetArrayLength() == 0) return;
        static double Measure(FrameworkElement content)
        {
            content.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
            return content.DesiredSize.Width;
        }
        double available = width - Measure(owner);
        double Required(JsonElement part) => 18 + Measure(new TextBlock { Text = part.Str("title"), FontSize = 12 });
        var parts = segments.EnumerateArray().ToArray();
        int start = 0;
        if (parts.Sum(Required) > available && parts.Length > 1)
        {
            var hidden = Part("…", 26);
            Describe(hidden, Word("path"));
            available -= 10 + Measure(hidden);
            start = parts.Length - 1;
            var room = available - Required(parts[start]);
            while (start > 1 && room >= Required(parts[start - 1])) room -= Required(parts[--start]);
            hidden.Click += (_, _) => PlaceMenu(hidden, parts.Take(start));
        }
        foreach (var part in parts.Skip(start))
        {
            var entry = Part(part.Str("title"), available - 10);
            entry.Click += (_, _) => Go(part);
            available -= 10 + Measure(entry);
        }
    }

    private async void ShowPlaces(Button button)
    {
        var expected = listing;
        var query = Query("places");
        var volumes = new JsonArray();
        try
        {
            foreach (string path in await Task.Run(Environment.GetLogicalDrives))
                volumes.Add((JsonNode)new JsonObject { ["path"] = Native.FileKey(path) });
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or System.Security.SecurityException) { }
        if (listing != expected || !button.IsLoaded || view == 0) return;
        query["volumes"] = volumes;
        if (Native.Layout(query).Field("items") is { ValueKind: JsonValueKind.Array } places)
            PlaceMenu(button, places.EnumerateArray());
    }

    private void Go(JsonElement item)
    {
        if (item.Str("action") == "home") Navigate("home");
        else Navigate("navigate", new() { ["path"] = Native.FileKey(Native.FileName(item.Field("path"))) });
    }

    private void PlaceMenu(Button anchor, IEnumerable<JsonElement> items)
    {
        var flyout = new MenuFlyout();
        foreach (var part in items)
        {
            var entry = new MenuFlyoutItem { Text = part.Str("title") };
            entry.Click += (_, _) => Go(part);
            flyout.Items.Add(entry);
        }
        Present(flyout, anchor);
    }

    private void Present(MenuFlyout flyout, FrameworkElement owner, Point? at = null)
    {
        if (menu != null || flyout.Items.Count == 0 || view == 0) return;
        var id = view;
        menu = flyout;
        Command("interaction", new() { ["active"] = true, ["reason"] = "menu" });
        flyout.Closed += (_, _) =>
        {
            if (menu != flyout) return;
            menu = null;
            Send(id, "interaction", new() { ["active"] = false, ["reason"] = "menu" });
            if (id == view && !window.Modal && !window.OffTerminal) { DrawPath(); FocusList(); }
        };
        if (at is { } point) flyout.ShowAt(owner, point);
        else flyout.ShowAt(owner);
    }

    private void ShowActions(FrameworkElement owner, bool rows, Point? at = null)
    {
        var expected = listing;
        var loc = listing.Location;
        var query = Query("menu");
        query["menu"] = rows ? "rows" : "more";
        query["source"] = loc.Str("source") is { Length: > 0 } source ? source : "unknown";
        query["disconnected"] = listing.Disconnected;
        query["writable"] = loc.Flag("writable");
        query["hasPath"] = loc.Field("location").ValueKind == JsonValueKind.Object;
        query["count"] = listing.SelectedCount;
        query["folders"] = listing.Selection.Count(item => item.Data.Directory);
        query["insertable"] = loc.Flag("insertable") && listing.Selection.All(item => item.Data.Insertable);
        query["sort"] = loc.Str("sort");
        query["reverse"] = loc.Flag("reverse");
        query["hidden"] = loc.Flag("hidden");
        if (Native.Layout(query).Field("items") is not { ValueKind: JsonValueKind.Array } items) return;
        ulong revision = listing.Revision;
        MenuFlyoutItemBase Build(JsonElement item)
        {
            string id = item.Str("id"), title = item.Str("title");
            if (id == "separator") return new MenuFlyoutSeparator();
            if (item.Field("items") is { ValueKind: JsonValueKind.Array } children)
            {
                var group = new MenuFlyoutSubItem { Text = title, IsEnabled = item.Flag("enabled") };
                foreach (var part in children.EnumerateArray()) group.Items.Add(Build(part));
                return group;
            }
            if (item.Str("direction") is { Length: > 0 } direction) title += direction == "up" ? " ↑" : " ↓";
            MenuFlyoutItem entry = item.Field("checked").ValueKind != JsonValueKind.Undefined
                ? new ToggleMenuFlyoutItem { IsChecked = item.Flag("checked") } : new MenuFlyoutItem();
            entry.Text = title;
            entry.IsEnabled = item.Flag("enabled") && id is "name" or "time" or "size" or "hidden" or "copy" or "copyFolder" or "open";
            entry.Click += (_, _) =>
            {
                if (expected != listing || revision != listing.Revision) return;
                switch (id)
                {
                    case "name" or "time" or "size": Configure(id); break;
                    case "hidden": Configure(hidden: !loc.Flag("hidden")); break;
                    case "copy": CopyPaths(); break;
                    case "copyFolder": Command("copyPath", new() { ["keys"] = new JsonArray() }); break;
                    case "open": if (listing.Selection.FirstOrDefault() is { } row) OpenItem(row); break;
                }
            };
            return entry;
        }
        var flyout = new MenuFlyout();
        foreach (var item in items.EnumerateArray()) flyout.Items.Add(Build(item));
        Present(flyout, owner, at);
    }
}
