// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using Microsoft.UI.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Windows.System;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private bool browsing => HostPage.Visibility == Visibility.Visible;
    private bool editingHost => HostEditor.Visibility == Visibility.Visible;
    private bool remoteEnabled, hostWrite;
    private long hostRead;
    private int cardColumns;
    private List<SavedHost>? savedHosts;
    private string listError = "";
    private readonly List<Action> cardUpdates = [];

    private void SetupHostPage()
    {
        HostsLabel.Text = HostsTitle.Text = Strings.Hosts;
        AddHostLabel.Text = Strings.AddHost;
        HostSearch.PlaceholderText = Strings.SearchHosts;
        AutomationProperties.SetName(HostSearch, Strings.SearchHosts);
        AutomationProperties.SetName(HostsButton, Strings.Hosts);
        AutomationProperties.SetAcceleratorKey(HostsButton, "Ctrl+Shift+H");
        HostsButton.Click += (_, _) => ShowHosts();
        AddHost.Click += (_, _) => EditHost(null);
        HostSearch.TextChanged += (_, _) => DrawCards();
        HostPage.SizeChanged += (_, e) =>
        {
            double width = e.NewSize.Width;
            bool narrowTools = width < 560;
            HostBody.Padding = width < 400 ? new Thickness(12, 16, 12, 16) : new Thickness(28, 16, 28, 24);
            Grid.SetRow(HostSearch, narrowTools ? 1 : 0);
            Grid.SetColumn(HostSearch, narrowTools ? 0 : 1);
            Grid.SetColumnSpan(HostSearch, narrowTools ? 3 : 1);
            HostSearch.Width = narrowTools ? double.NaN : 280;
            int columns = width >= 912 ? 3 : width >= 624 ? 2 : 1;
            if (columns == cardColumns) return;
            cardColumns = columns;
            DrawCards();
        };
        HostPage.KeyDown += (_, e) =>
        {
            if (e.Handled || hostWrite || modal || e.Key != VirtualKey.Escape) return;
            e.Handled = true;
            if (editingHost) ShowList();
            else if (HostSearch.Text.Length != 0) HostSearch.Text = "";
            else if (current != null) Switch(current);
        };
    }

    private void CheckRemoteSupport()
    {
        void Check(JsonElement result)
        {
            var info = result.Field("data");
            if (!result.Ok() || info.Int("abi") != Native.Abi || info.Int("remote") != 1)
            {
                ShowError("remote", Strings.Incompatible);
                return;
            }
            remoteEnabled = true;
            HostsEntry.Visibility = Visibility.Visible;
            ReadHosts();
        }
        if (!host.Send("info", complete: Check)) Check(default);
    }

    private void FocusHosts()
    {
        if (!browsing || modal || host.Closing) return;
        if (editingHost) editorFocus?.Focus(FocusState.Programmatic);
        else HostSearch.Focus(FocusState.Programmatic);
    }

    private void ShowHosts()
    {
        if (!remoteEnabled || host.Closing || modal || !Bind(0, null)) return;
        if (narrow && expandOnce)
        {
            expandOnce = false;
            Layout(Root.ActualWidth);
        }
        Terminal.Visibility = Preferences.Visibility = Visibility.Collapsed;
        HostPage.Visibility = Visibility.Visible;
        UpdateHeader();
        Root.UpdateLayout();
        if (!editingHost)
        {
            DrawCards();
            ReadHosts();
            RefreshShells();
        }
        FocusHosts();
    }

    private void ReadHosts(Action<string>? finished = null)
    {
        long ticket = ++hostRead;
        void Complete(JsonElement result)
        {
            if (ticket != hostRead) return;
            string previousError = listError;
            var previous = savedHosts;
            var hosts = result.Field("data").Field("hosts");
            if (!result.Ok() || hosts.ValueKind != JsonValueKind.Array)
                listError = result.Str("code") is { Length: > 0 } code ? code : "read";
            else
            {
                listError = "";
                savedHosts = [];
                foreach (var item in hosts.EnumerateArray())
                {
                    if (SavedHost.Read(item) is { } saved) savedHosts.Add(saved);
                    else listError = "unsupported";
                }
                UpdateHostTargets();
            }
            if (browsing && (previousError != listError || previous == null || !previous.SequenceEqual(savedHosts!)))
                DrawCards();
            finished?.Invoke(listError);
        }
        if (!host.Send("hosts", complete: Complete)) Complete(default);
    }

    private static void Cell(Grid grid, FrameworkElement child, int column, int row = 0, int span = 1)
    {
        while (grid.RowDefinitions.Count <= row)
            grid.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        Grid.SetColumn(child, column);
        Grid.SetRow(child, row);
        Grid.SetColumnSpan(child, span);
        grid.Children.Add(child);
    }

    private static Grid Columns(int count)
    {
        var grid = new Grid { ColumnSpacing = 8, RowSpacing = 8 };
        for (int i = 0; i < count; ++i) grid.ColumnDefinitions.Add(new ColumnDefinition());
        return grid;
    }

    private void DrawCards()
    {
        if (!browsing || cardColumns == 0) return;
        Cards.Children.Clear();
        cardUpdates.Clear();
        string search = HostSearch.Text.Trim();
        bool Matches(string text) => text.Contains(search, StringComparison.CurrentCultureIgnoreCase);
        void HeadingFor(string title) => Cards.Children.Add(new TextBlock
        {
            Text = title, FontWeight = FontWeights.SemiBold, Margin = new Thickness(2, 18, 0, 8)
        });
        if (listError.Length != 0)
        {
            string message = Strings.HostError(listError);
            Cards.Children.Add(listError == "unsupported" ? Bar(message, false) :
                Bar(message, false, (Strings.Refresh, () => ReadHosts())));
        }
        var local = Columns(cardColumns);
        int n = 0;
        if (catalog.Field("items") is { ValueKind: JsonValueKind.Array } items)
        {
            foreach (var item in items.EnumerateArray())
            {
                string name = item.Str("name"), id = item.Str("id");
                if (!Matches(name)) continue;
                bool isDefault = id == catalog.Str("default");
                var card = HostCard(id, name, "", isDefault ? Strings.Default : item.Str("kind") == "wsl" ? "WSL" : "", null);
                Cell(local, card, n % cardColumns, n / cardColumns);
                ++n;
            }
        }
        if (n > 0)
        {
            HeadingFor(Strings.Local);
            Cards.Children.Add(local);
        }
        if (savedHosts == null) return;
        var groups = savedHosts.Where(h => Matches(h.Label) || Matches(h.Target) || Matches(h.Group))
            .GroupBy(h => h.Group).ToList();
        if (groups.Count == 0)
        {
            if (listError.Length != 0 || (search != "" && n > 0)) return;
            var empty = new StackPanel { HorizontalAlignment = HorizontalAlignment.Center, Spacing = 12, Margin = new Thickness(0, 48, 0, 0) };
            empty.Children.Add(new TextBlock { Text = search == "" ? Strings.NoHosts : Strings.NoMatch,
                HorizontalAlignment = HorizontalAlignment.Center });
            if (search == "")
            {
                var add = new Button { Content = Strings.AddHost, Style = StyleFor("AccentButtonStyle") };
                add.Click += (_, _) => EditHost(null);
                empty.Children.Add(add);
            }
            Cards.Children.Add(empty);
            return;
        }
        HeadingFor(Strings.MyHosts);
        var block = Columns(cardColumns);
        int line = 0, column = 0;
        foreach (var group in groups)
        {
            int span = Math.Min(cardColumns, group.Count());
            if (column + span > cardColumns) { ++line; column = 0; }
            var cells = Columns(span);
            if (group.Key != "" || groups.Count > 1)
                Cell(cells, new TextBlock { Text = group.Key, Style = StyleFor("Subtle"),
                    TextTrimming = TextTrimming.CharacterEllipsis, Margin = new Thickness(2, 0, 0, 0), MinHeight = 16 }, 0, 0, span);
            int offset = cells.RowDefinitions.Count;
            int i = 0;
            foreach (var target in group)
            {
                Cell(cells, HostCard(target.Id, target.Label, target.Target, "", target),
                    i % span, offset + i / span);
                ++i;
            }
            cells.VerticalAlignment = VerticalAlignment.Top;
            Cell(block, cells, column, line, span);
            column += span;
        }
        Cards.Children.Add(block);
    }

    private void UpdateHostTargets()
    {
        if (savedHosts == null) return;
        HostCount.Text = savedHosts.Count == 0 ? "" : savedHosts.Count.ToString();
        foreach (var row in sessions)
            if (row.Remote is { } login)
                row.ShowEndpoint(!savedHosts.Any(login.Target.SameEndpoint));
    }

    private void UpdateCardStatus()
    {
        foreach (var update in cardUpdates) update();
    }

    private Border HostCard(string id, string name, string address, string detail, SavedHost? target)
    {
        bool local = target == null;
        var frame = new Border { Style = StyleFor("GroupStyle"), BorderThickness = new Thickness(0), Height = 64 };
        var layer = new Grid();
        frame.Child = layer;
        var grid = new Grid { ColumnSpacing = 12, Margin = new Thickness(14, 0, 14, 0), VerticalAlignment = VerticalAlignment.Center };
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(28) });
        grid.ColumnDefinitions.Add(new ColumnDefinition());
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        grid.Children.Add(new Border
        {
            Style = StyleFor("ActivePage"), CornerRadius = new CornerRadius(6), Height = 28,
            Child = new ContentControl { Style = StyleFor(local ? "ConsoleIcon" : "HostIcon"), Width = 20, Height = 20 }
        });
        var labels = new StackPanel { Spacing = 2, VerticalAlignment = VerticalAlignment.Center };
        labels.Children.Add(new TextBlock { Text = name, FontWeight = FontWeights.SemiBold, TextTrimming = TextTrimming.CharacterEllipsis });
        if (address != "") labels.Children.Add(new TextBlock { Text = address, Style = StyleFor("Subtle"),
            TextTrimming = TextTrimming.CharacterEllipsis });
        Cell(grid, labels, 1);
        var status = new StackPanel { Spacing = 2, VerticalAlignment = VerticalAlignment.Top };
        var top = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 6, HorizontalAlignment = HorizontalAlignment.Right, Height = 20 };
        var mark = new Border();
        var count = new TextBlock { Style = StyleFor("Subtle") };
        top.Children.Add(mark);
        top.Children.Add(count);
        status.Children.Add(top);
        if (detail != "") status.Children.Add(new TextBlock { Text = detail, Style = StyleFor("Subtle"), HorizontalAlignment = HorizontalAlignment.Right });
        Cell(grid, status, 2);
        var open = new Button { Content = grid, Style = StyleFor("Quiet") };
        string title = address == "" ? name : $"{name}  {address}";
        ToolTipService.SetToolTip(open, title);
        layer.Children.Add(open);
        open.Click += (_, _) =>
        {
            if (!browsing || editingHost || !frame.IsLoaded) return;
            if (local) Open(id);
            else Open(target: target);
        };
        void Update()
        {
            int total = 0;
            bool urgent = false;
            foreach (var row in sessions)
            {
                if (row.Hidden || (local ? row.Remote != null || row.State.Str("shell") != id :
                    !target!.SameEndpoint(row.Remote?.Target))) continue;
                if (row.State.Str("phase") != "ready") continue;
                ++total;
                urgent |= row.NeedsAttention;
            }
            mark.Style = StyleFor(urgent ? "AttentionMark" : "ConnectedMark");
            mark.Visibility = total > 0 ? Visibility.Visible : Visibility.Collapsed;
            count.Text = urgent ? Strings.AttentionNeeded : total > 0 ? Strings.SessionCount(total)
                : Strings.LastConnection(target?.Last ?? 0);
            AutomationProperties.SetName(open, $"{title} {count.Text} {detail}".TrimEnd());
        }
        cardUpdates.Add(Update);
        Update();

        var actions = new MenuFlyout();
        void ActionItem(string label, Action run)
        {
            var item = new MenuFlyoutItem { Text = label };
            item.Click += (_, _) =>
            {
                if (browsing && !editingHost && !modal && !host.Closing) run();
            };
            actions.Items.Add(item);
        }
        if (target != null)
        {
            ActionItem(Strings.EditHost, () => EditHost(target));
            ActionItem(Strings.Delete, () => EditHost(target, true));
        }
        else if (id != catalog.Str("default")) ActionItem(Strings.SetDefault, () => SetDefault(id));
        if (actions.Items.Count == 0) return frame;
        open.ContextFlyout = actions;
        var more = new Button { Style = StyleFor("Tool"), Content = new FontIcon { Glyph = "\uE712", FontSize = 14 },
            HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Top,
            Margin = new Thickness(0, 9, 6, 0), Flyout = actions, Visibility = Visibility.Collapsed };
        Describe(more, Strings.More);
        layer.Children.Add(more);
        bool hover = false;
        void ShowMore()
        {
            bool show = hover || open.FocusState == FocusState.Keyboard || more.FocusState != FocusState.Unfocused || actions.IsOpen;
            more.Visibility = show ? Visibility.Visible : Visibility.Collapsed;
            top.Margin = new Thickness(0, 0, show ? 26 : 0, 0);
        }
        layer.PointerEntered += (_, _) => { hover = true; ShowMore(); };
        layer.PointerExited += (_, _) => { hover = false; ShowMore(); };
        layer.GotFocus += (_, _) => ShowMore();
        layer.LostFocus += (_, _) => ShowMore();
        actions.Closed += (_, _) => ShowMore();
        return frame;
    }
}
