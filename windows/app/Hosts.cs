// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using Microsoft.UI.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Windows.System;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private bool browsing => HostPage.Visibility == Visibility.Visible;
    private bool editingHost => networksVisible || HostEditor.Visibility == Visibility.Visible;
    private bool remoteEnabled, tmuxEnabled, hostWrite;
    private long hostRead;
    private int cardColumns;
    private List<RemoteHost>? savedHosts;
    private List<RemoteHost> configuration = [];
    private bool configEnabled, pendingRefresh, showHidden, showPairs;
    private string listError = "", configError = "";
    private int represented;
    private bool? expandedConfiguration;
    private sealed record CardControls(string Source, string Id, Button Open, Button? More, Action Update);
    private readonly List<CardControls> hostCards = [];
    private string drawnSearch = "";

    private void SetupHostPage()
    {
        HostsLabel.Text = HostsTitle.Text = Strings.Hosts;
        AddHostLabel.Text = Strings.AddHost;
        NetworkButton.Content = Strings.Net("menu_network");
        NetworkButton.Click += (_, _) => { if (!editingHost) ShowNetworks(); };
        Describe(AddHost, Strings.AddHost);
        HostSearch.PlaceholderText = Strings.SearchHosts;
        AutomationProperties.SetName(HostSearch, Strings.SearchHosts);
        AutomationProperties.SetName(HostsButton, Strings.Hosts);
        AutomationProperties.SetAcceleratorKey(HostsButton, "Ctrl+Shift+H");
        HostsButton.Click += (_, _) => ShowHosts();
        AddHost.Click += (_, _) => { if (!editingHost) EditHost(null); };
        var importFile = new MenuFlyoutItem { Text = Strings.ImportFile };
        importFile.Click += (_, _) => ImportFromFile();
        AddHost.Flyout = new MenuFlyout { Items = { importFile } };
        HostSearch.TextChanged += (_, _) =>
        {
            if (HostSearch.Text.Trim() != drawnSearch) DrawCards();
        };
        HostPage.SizeChanged += (_, e) =>
        {
            double width = e.NewSize.Width;
            HostPage.Clip = new Microsoft.UI.Xaml.Media.RectangleGeometry
            {
                Rect = new Windows.Foundation.Rect(0, 0, width, e.NewSize.Height)
            };
            bool narrowTools = width < 690;
            AddHostLabel.Visibility = width < 360 ? Visibility.Collapsed : Visibility.Visible;
            HostBody.Padding = width < 400 ? new Thickness(12, 16, 12, 16) : new Thickness(28, 16, 28, 24);
            Grid.SetRow(HostSearch, narrowTools ? 1 : 0);
            Grid.SetColumn(HostSearch, narrowTools ? 0 : 1);
            Grid.SetColumnSpan(HostSearch, narrowTools ? 4 : 1);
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
            if (networksVisible) networkBack?.Invoke();
            else if (cancelKey != null) cancelKey();
            else if (editingHost) LeaveHost(true);
            else if (HostSearch.Text.Length != 0) HostSearch.Text = "";
            else if (current != null) Switch(current);
        };
    }

    private void CheckRemoteSupport()
    {
        void Check(JsonElement result)
        {
            var info = result.Field("data");
            if (!result.Ok() || info.Int("abi") != Native.Abi || info.Int("remote") != 1 || info.Int("tmuxClose") != 1 || info.Int("savedLogin") != 1 || info.Int("transports") != 1)
            {
                // Without the matching component there is no page to say it on.
                if (result.Ok()) Notify(NoticeKind.Offer, "hosts", Strings.Incompatible, close: () => Withdraw("hosts"));
                return;
            }
            FindSupported = info.Int("find") == 1;
            if (info.Flag("files")) EnableFiles();
            UpdateFind();
            configEnabled = info.Int("config") == 1;
            tmuxEnabled = info.Int("tmux") == 1;
            allowCreate = tmuxEnabled && info.Int("tmuxCreate") == 1;
            allowRename = tmuxEnabled && info.Int("tmuxManage") == 1;
            checkDisconnect = tmuxEnabled;
            remoteEnabled = true;
            FillMenu();
            HostsEntry.Visibility = Visibility.Visible;
            ReadHosts();
        }
        if (!host.Send("info", args: new() { ["tmuxClose"] = 1 }, complete: Check)) Check(default);
    }

    private void FocusHosts()
    {
        if (!browsing || settings || modal || host.Closing) return;
        if (networksVisible) networkFocus?.Focus(FocusState.Programmatic);
        else if (editingHost) editorFocus?.Focus(FocusState.Programmatic);
        else HostSearch.Focus(FocusState.Programmatic);
    }

    internal bool FindSupported { get; private set; }

    private enum HostPageAction { Resume, Search, Add }

    internal void ShowHosts() => OpenHostList(HostPageAction.Resume);

    private void OpenHostList(HostPageAction action)
    {
        if (ShowsBackups && DeferBackupLeave(() => OpenHostList(action))) return;
        if (action != HostPageAction.Resume && hostForm && DeferHostLeave(() => OpenHostList(action))) return;
        bool entering = !browsing;
        if (!remoteEnabled || host.Closing || modal) return;
        if (!Bind(null)) { RetryBinding(() => OpenHostList(action)); return; }
        if (narrow && expandOnce)
        {
            expandOnce = false;
            Layout(Root.ActualWidth);
        }
        view.Visibility = Visibility.Collapsed;
        HostPage.Visibility = Visibility.Visible;
        if (settings) SetSettingsVisible(false);
        UpdateHeader();
        Root.UpdateLayout();
        if (!editingHost)
        {
            if (entering) hostIssue = "";
            DrawCards();
            ReadHosts();
            RefreshShells();
        }
        if (entering) EnterPage(networksVisible ? NetworkPanel : editingHost ? HostEditor : HostList);
        WatchNetworks();
        if (action == HostPageAction.Add && !editingHost) { EditHost(null); return; }
        if (action == HostPageAction.Search && !editingHost)
        {
            HostSearch.Text = "";
            HostList.ChangeView(null, 0, null, true);
        }
        FocusHosts();
    }

    private void ConfigurationChanged()
    {
        if (!configEnabled || host.Closing) return;
        if (hostWrite || editingHost) { pendingRefresh = true; return; }
        ReadHosts();
    }

    private void DuplicateHost(RemoteHost target)
    {
        if (hostWrite) return;
        hostWrite = true;
        void Done(JsonElement reply)
        {
            hostWrite = false;
            if (!reply.Ok()) Report("host", reply.Str("code"), message: Strings.HostError(reply.Str("code")));
            if (browsing && !editingHost) ReadHosts();
        }
        if (!host.Send("duplicateHost", args: target.Reference(), complete: Done)) Done(default);
    }

    private async void CopyCommand(string command)
    {
        try { if (await Task.Run(() => CopyReport(command))) return; }
        catch (Exception) { }
        Report("copy", "clipboard");
    }

    private void ReadHosts(Action<string>? finished = null)
    {
        pendingRefresh = false;
        long ticket = ++hostRead;
        void Complete(JsonElement result)
        {
            if (ticket != hostRead) return;
            string previousError = listError, previousConfigError = configError;
            var previous = savedHosts;
            var previousConfig = configuration;
            int oldCount = represented;
            var data = result.Field("data");
            var hosts = data.Field("hosts");
            if (!result.Ok() || hosts.ValueKind != JsonValueKind.Array)
                listError = result.Str("code") is { Length: > 0 } code ? code : "read";
            else
            {
                listError = "";
                savedHosts = [];
                foreach (var item in hosts.EnumerateArray())
                {
                    if (RemoteHost.Read(item) is { Config: false } saved) savedHosts.Add(saved);
                    else listError = "unsupported";
                }
                configuration = [];
                configError = data.Str("configError");
                represented = data.Int("represented");
                if (configEnabled && data.Field("config") is { ValueKind: JsonValueKind.Array } cards)
                {
                    foreach (var item in cards.EnumerateArray())
                    {
                        if (RemoteHost.Read(item) is { Config: true } entry) configuration.Add(entry);
                        else if (configError.Length == 0) configError = "unsupported";
                    }
                }
                UpdateHostTargets();
                if (!editingHost && savedHosts.Any(h => h.RouteNetwork != ""))
                    ReadNetworks(ok => { if (ok && browsing && !editingHost) DrawCards(); });
                RememberDefaultName();
                UpdateHostMenu(data);
                if (previous == null || !previous.SequenceEqual(savedHosts) || !previousConfig.SequenceEqual(configuration)) UpdateDefault();
            }
            if (browsing && (previousError != listError || previousConfigError != configError ||
                previous == null || !previous.SequenceEqual(savedHosts!) || !previousConfig.SequenceEqual(configuration)
                || oldCount != represented)) DrawCards();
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

    private string hostIssue = "";
    private void ShowHostIssue(string message)
    {
        hostIssue = message;
        DrawCards();
    }

    private void DrawCards()
    {
        if (!browsing || cardColumns == 0) return;
        var focused = FocusManager.GetFocusedElement(Root.XamlRoot) as Button;
        int index = focused == null ? -1 : hostCards.FindIndex(c => c.Open == focused || c.More == focused);
        var previous = index < 0 ? null : hostCards[index];
        var state = focused?.FocusState ?? FocusState.Unfocused;
        double offset = HostList.VerticalOffset;
        RenderCards();
        if (previous == null) return;

        // Replacing the cards moves WinUI focus to the first toolbar button.
        // Restore the same action by source and ID, unless the user moved on.
        var fallback = FocusManager.GetFocusedElement(Root.XamlRoot);
        DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.High, () =>
        {
            if (!browsing || editingHost || modal || host.Closing ||
                FocusManager.GetFocusedElement(Root.XamlRoot) != fallback) return;
            var card = hostCards.Find(c => c.Source == previous.Source && c.Id == previous.Id);
            if (card == null)
            {
                if (index < hostCards.Count) hostCards[index].Open.Focus(state);
                else HostSearch.Focus(state);
                return;
            }
            var target = previous.More == focused && card.More != null ? card.More : card.Open;
            target.Visibility = Visibility.Visible;
            if (target.Focus(state)) HostList.ChangeView(null, offset, null, true);
        });
    }

    private void RenderCards()
    {
        Cards.Children.Clear();
        hostCards.Clear();
        string search = drawnSearch = HostSearch.Text.Trim();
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
        if (hostIssue.Length != 0) Cards.Children.Add(Bar(hostIssue, false, (Strings.Close, () => ShowHostIssue(""))));
        var local = Columns(cardColumns);
        int n = 0;
        if (catalog.Field("items") is { ValueKind: JsonValueKind.Array } items)
        {
            foreach (var item in items.EnumerateArray())
            {
                string name = item.Str("name"), id = item.Str("id"), command = item.Str("command");
                if (!Matches(name) && !Matches(command)) continue;
                bool isDefault = id == catalog.Str("default");
                var card = HostCard(id, name, command, isDefault ? Strings.Default : item.Str("kind") == "wsl" ? "WSL" : "", null);
                Cell(local, card, n % cardColumns, n / cardColumns);
                ++n;
            }
        }
        if (n > 0)
        {
            HeadingFor(Strings.Local);
            Cards.Children.Add(local);
        }
        if (savedHosts == null)
        {
            if (listError.Length == 0) ShowInitialLoading();
            return;
        }
        bool MatchHost(RemoteHost h) => Matches(h.Label) || Matches(h.Target) || Matches(h.Group) || Matches(h.Aliases);
        var saved = savedHosts.Where(MatchHost).ToList();
        if (saved.Count > 0)
        {
            HeadingFor(Strings.MyHosts);
            DrawGroups(saved);
        }
        var visible = configuration.Where(h => !h.Hidden || showHidden).Where(MatchHost).ToList();
        if (configError.Length > 0 || visible.Count > 0 || (search == "" && represented > 0))
        {
            if (configuration.Count > 0 && search == "")
            {
                var heading = Columns(2);
                heading.ColumnDefinitions[1].Width = GridLength.Auto;
                heading.Margin = new Thickness(2, 12, 0, 4);
                Cell(heading, new TextBlock { Text = Strings.Configuration, FontWeight = FontWeights.SemiBold,
                    VerticalAlignment = VerticalAlignment.Center }, 0);
                var import = new HyperlinkButton { Content = Strings.Import, Padding = new Thickness(8, 4, 8, 4) };
                AutomationProperties.SetName(import, Strings.ImportTitle);
                import.Click += (_, _) => ImportHosts();
                Cell(heading, import, 1);
                Cards.Children.Add(heading);
            }
            else HeadingFor(Strings.Configuration);
            if (configError.Length > 0)
                Cards.Children.Add(Bar(Strings.ConfigurationError(configError), false, (Strings.Refresh, () => ReadHosts())));
            int hidden = configuration.Count(h => h.Hidden);
            void Toggle(string label, Action update)
            {
                var button = new HyperlinkButton { Content = label, Padding = new Thickness(0, 4, 0, 4) };
                button.Click += (_, _) => { update(); DrawCards(); };
                Cards.Children.Add(button);
            }
            if (hidden > 0 && search == "")
                Toggle(Strings.HiddenHosts(hidden, showHidden), () => { showHidden = !showHidden; UpdateHostTargets(); });
            if (represented > 0 && search == "")
            {
                Toggle(Strings.Represented(represented), () => showPairs = !showPairs);
                if (showPairs)
                    foreach (var h in savedHosts.Where(h => h.Aliases != ""))
                        Cards.Children.Add(new TextBlock { Text = $"{h.Aliases}  →  {h.Label}", Style = StyleFor("Subtle"),
                            TextWrapping = TextWrapping.Wrap });
            }
            bool expanded = expandedConfiguration ?? visible.Count <= 30;
            if (search == "" && (visible.Count > 30 || !expanded))
                Toggle(Strings.ShowConfig(visible.Count, expanded), () => expandedConfiguration = !expanded);
            if (expanded || search != "") DrawGroups(visible);
        }
        else if (saved.Count == 0 && listError == "" && n == 0)
        {
            Cards.Children.Add(new TextBlock
            {
                Text = search == "" ? Strings.NoHosts : Strings.NoMatch,
                HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(0, 48, 0, 0)
            });
        }
    }

    private async void ShowInitialLoading()
    {
        var loading = new TextBlock { Text = Strings.LoadingHosts, Style = StyleFor("Subtle"), Visibility = Visibility.Collapsed };
        Cards.Children.Add(loading);
        await Task.Delay(1000);
        if (!host.Closing && browsing && savedHosts == null && loading.Parent == Cards)
            loading.Visibility = Visibility.Visible;
    }

    private void DrawGroups(List<RemoteHost> entries)
    {
        var groups = entries.GroupBy(h => h.SystemGroup ? Strings.SystemConfiguration : h.Group).ToList();
        var block = Columns(cardColumns);
        int line = 0, column = 0;
        foreach (var group in groups)
        {
            int span = Math.Min(cardColumns, group.Count());
            // Keep adjacent groups in the same grid row so their cards stretch together.
            if (column + span > cardColumns) { line = block.RowDefinitions.Count; column = 0; }
            bool heading = group.Key != "" || groups.Count > 1;
            if (heading)
                Cell(block, new TextBlock { Text = group.Key == "" ? Strings.Ungrouped : group.Key, Style = StyleFor("Subtle"),
                    TextTrimming = TextTrimming.CharacterEllipsis, Margin = new Thickness(2, 0, 0, 0), MinHeight = 16 }, column, line, span);
            int offset = heading ? line + 1 : line;
            int i = 0;
            foreach (var target in group)
            {
                string hint = target.Mode switch { "local" => Strings.NativeClient, "blocked" => Strings.BlockedHost, _ => "" };
                if (target.JumpId != "")
                    hint = target.Jump is not { } jump ? Strings.JumpMissing : Strings.Via(
                        savedHosts?.Find(h => h.Id == target.JumpId)?.Label ?? (jump.Name == "" ? jump.Address : jump.Name));
                if (target.Protocol != "ssh")
                    hint = (target.Telnet ? "Telnet" : "mosh") + (hint.Length == 0 ? "" : "  ·  " + hint);
                if (target.RouteNetwork.Length != 0)
                {
                    var label = NetworkName(target.RouteNetwork);
                    hint = hint == "" ? label : hint + " · " + label;
                }
                if (target is { Config: false, Auth: "key", KeyId: "" }) hint = Strings.NeedsKey;
                if (defaultId.Names(target)) hint = hint == "" ? Strings.Default : $"{Strings.Default} · {hint}";
                Cell(block, HostCard(target.Id, target.Label, target.Target, hint, target),
                    column + i % span, offset + i / span);
                ++i;
            }
            column += span;
        }
        Cards.Children.Add(block);
    }

    private void ShowSavedHost(string id)
    {
        ShowList();
        var search = HostSearch.Text;
        // The authoritative list can put a new host in a different row.
        // Wait for it before taking the keyboard away from search.
        ReadHosts(_ =>
        {
            if (HostSearch.Text == search && HostSearch.FocusState != FocusState.Unfocused)
                RevealHost(id);
        });
    }

    private void RevealHost(string id)
    {
        if (id.Length == 0 || !browsing || editingHost || modal || host.Closing ||
            savedHosts?.Exists(h => h.Id == id) != true) return;
        Button? Entry() => hostCards.Find(c => c.Source == "saved" && c.Id == id)?.Open;
        if (Entry() == null && HostSearch.Text.Length != 0)
        {
            HostSearch.Text = "";
            DrawCards();
        }
        // Clearing a filter rebuilds the cards. Wait for the new extent
        // before positioning the whole card, not just its top edge.
        var search = HostSearch.Text;
        DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, () =>
        {
            if (host.Closing || !browsing || editingHost || modal || HostSearch.Text != search ||
                HostSearch.FocusState == FocusState.Unfocused || Entry() is not { } button) return;
            Root.UpdateLayout();
            var top = button.TransformToVisual(HostList).TransformPoint(default).Y;
            double center = HostList.VerticalOffset + top + (button.ActualHeight - HostList.ViewportHeight) / 2;
            HostList.ChangeView(null, Math.Clamp(center, 0, HostList.ScrollableHeight), null, true);
            button.Focus(FocusState.Keyboard);
        });
    }

    private void UpdateHostTargets()
    {
        if (savedHosts == null) return;
        int count = savedHosts.Count + configuration.Count(h => showHidden || !h.Hidden);
        HostCount.Text = count == 0 ? "" : count.ToString();
    }

    private void UpdateCardStatus()
    {
        foreach (var card in hostCards) card.Update();
    }

    private static void ShowDetails(RemoteHost target, Button sender)
    {
        var details = new StackPanel { MaxWidth = 340, Spacing = 6 };
        void Add(string text) => details.Children.Add(new TextBlock { Text = text, TextWrapping = TextWrapping.Wrap });
        Add(target.Label);
        Add(target.Target);
        Add($"{target.File}  ·  {target.Line}");
        if (target.Aliases != "") Add(target.Aliases);
        if (target.Jump is { } jump) Add($"{Strings.JumpHost}  {jump.Target}");
        if (!target.CanConnect) Add(Strings.ConfigReason(target.Mode, target.Reason, target.ReasonFile, target.ReasonJump));
        if (target.Unused != "") Add($"{Strings.Omitted}  {target.Unused}");
        new Flyout { Content = details }.ShowAt(sender);
    }

    private Border HostCard(string id, string name, string address, string detail, RemoteHost? target)
    {
        bool local = target == null;
        var frame = new Border { Style = StyleFor("GroupStyle"), BorderThickness = new Thickness(0), MinHeight = 64 };
        var layer = new Grid();
        frame.Child = layer;
        var grid = new Grid { ColumnSpacing = 12, Margin = new Thickness(14, 7, 14, 7), VerticalAlignment = VerticalAlignment.Center };
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(28) });
        grid.ColumnDefinitions.Add(new ColumnDefinition());
        grid.Children.Add(new Border
        {
            Style = StyleFor("ActivePage"), CornerRadius = new CornerRadius(6), Height = 28,
            Child = new ContentControl { Style = StyleFor(local ? "ConsoleIcon" : "HostIcon"), Width = 20, Height = 20 }
        });
        var labels = new StackPanel { Spacing = 2, VerticalAlignment = VerticalAlignment.Center };
        var heading = Columns(2);
        heading.ColumnDefinitions[1].Width = GridLength.Auto;
        Cell(heading, new TextBlock { Text = name, FontWeight = FontWeights.SemiBold, TextTrimming = TextTrimming.CharacterEllipsis }, 0);
        var top = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 6, HorizontalAlignment = HorizontalAlignment.Right, MinHeight = 20 };
        var mark = new Border();
        var count = new TextBlock { Style = StyleFor("Subtle") };
        top.Children.Add(mark);
        top.Children.Add(count);
        Cell(heading, top, 1);
        labels.Children.Add(heading);
        if (address != "" || detail != "") labels.Children.Add(CardAddress(address, detail));
        Cell(grid, labels, 1);
        var open = new Button { Content = grid, Style = StyleFor("Quiet") };
        string title = address == "" ? name : $"{name}  {address}";
        ToolTipService.SetToolTip(open, detail == "" ? title : $"{title}  {detail}");
        layer.Children.Add(open);
        open.Click += (_, _) =>
        {
            if (!browsing || editingHost || !frame.IsLoaded) return;
            if (target is { CanConnect: false }) { ShowDetails(target, open); return; }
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
        if (target is { CanConnect: true } && !defaultId.Names(target))
            ActionItem(Strings.SetDefault, () => SetDefault(OpenChoice.For(target)));
        if (target is { Config: true })
        {
            ActionItem(Strings.Import, () => ImportHosts(target.Name));
            ActionItem(Strings.Details, () => ShowDetails(target, open));
        }
        else if (target != null)
        {
            ActionItem(Strings.EditHost, () => EditHost(target));
            ActionItem(Strings.DuplicateHost, () => DuplicateHost(target));
            if (target.ConnectCommand.Length != 0)
                ActionItem(Strings.CopyCommand, () => CopyCommand(target.ConnectCommand));
            actions.Items.Add(new MenuFlyoutSeparator());
            ActionItem(Strings.Delete, () => EditHost(target, true));
        }
        else if (id != catalog.Str("default")) ActionItem(Strings.SetDefault, () => SetDefault(id));
        if (actions.Items.Count == 0)
        {
            hostCards.Add(new(target?.Source ?? "shell", id, open, null, Update));
            return frame;
        }
        open.ContextFlyout = actions;
        var more = new Button { Style = StyleFor("Tool"), Content = new FontIcon { Glyph = "\uE712", FontSize = 14 },
            HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Top,
            Margin = new Thickness(0, 9, 6, 0), Flyout = actions, Visibility = Visibility.Collapsed };
        Describe(more, Strings.More);
        hostCards.Add(new(target?.Source ?? "shell", id, open, more, Update));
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
