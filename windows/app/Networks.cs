// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private readonly Dictionary<string, JsonElement> networkEntries = [];
    private readonly Dictionary<string, JsonElement> networkLive = [];
    private readonly List<Action<bool>> networkWaiters = [];
    private DispatcherQueueTimer? networkTimer;
    private bool networkReady, networkWatching, networkPolling, networkEditorReturn;
    private long networkWatchId;
    private bool networkWatchPending;
    private Action<string?>? networkOpening;
    private string officialControl = "";
    private bool networkListRead, networkListFailed;
    private bool networksVisible => NetworkPanel.Visibility == Visibility.Visible;
    private Action? networkBack, networkReturn, networkUpdate;
    private Control? networkFocus;
    private PasswordBox? networkSecret;
    private long networkRead;
    private int networkPage;

    private void ClearNetworkSecret()
    {
        if (networkSecret != null) networkSecret.Password = "";
    }

    private void ResetNetworkPage()
    {
        ClearNetworkSecret();
        networkSecret = null;
        networkPage++;
        networkOpening = null;
        networkBack = networkUpdate = null;
    }

    private static bool IsNetworkError(string code) =>
        code is "checking" or "loginPaused" or "inUse" or "networkMissing" or "networkRead" or "bridgeLost"
        || code.StartsWith("loginStore", StringComparison.Ordinal)
        || code.Length > 0 && code.All(c => c is >= 'A' and <= 'Z' or '_');

    private string NetworkName(string id) => id == "" ? Strings.DirectRoute :
        networkEntries.TryGetValue(id, out var n) ? n.Str("name") :
        Strings.Net(networkListFailed ? "networks_unreadable" : networkListRead ? "badge_network_deleted" : "networks_loading");

    // A host key is kept for the address in one network. Name both.
    internal string KeyOwner(RemoteHost target, bool jump) => target.Destination(jump) +
        (target.HopNetwork(jump) is { Length: > 0 } id ? " · " + NetworkName(id) : "");

    private JsonElement Live(string id) => networkLive.GetValueOrDefault(id);

    private void NetworkFailed(string code) => Report("network", code, message: Strings.NetworkError(code));

    private void EnsureNetwork(Action<bool> next)
    {
        if (networkReady) { next(true); return; }
        networkWaiters.Add(next);
        if (networkWaiters.Count > 1) return;
        void Done(JsonElement result)
        {
            networkReady = result.Ok();
            var waiting = networkWaiters.ToArray();
            networkWaiters.Clear();
            if (!networkReady) NetworkFailed(result.Str("code") == "read" ? "read" : "bridgeLost");
            // A restored tab may be the first to name its network.
            else if (!networkListRead) ReadNetworks(_ => { });
            foreach (var callback in waiting) callback(networkReady);
        }
        if (!host.Send("networkOpen", complete: Done)) Done(default);
    }

    private void ReadNetworks(Action<bool> next)
    {
        long ticket = ++networkRead;
        void Done(JsonElement result)
        {
            if (ticket != networkRead) return;
            var data = result.Field("data");
            if (!result.Ok() || data.Field("items") is not { ValueKind: JsonValueKind.Array } items)
            {
                networkListFailed = true;
                next(false);
                return;
            }
            networkListFailed = false;
            networkListRead = true;
            officialControl = data.Str("defaultControl");
            networkEntries.Clear();
            foreach (var item in items.EnumerateArray()) networkEntries[item.Str("id")] = item.Clone();
            next(true);
        }
        if (!host.Send("networkList", complete: Done)) Done(default);
    }

    // Poll only visible pages. The kernel owns the login even when this page is hidden.
    private void WatchNetworks(bool restart = false)
    {
        bool on = networksVisible && browsing && !settings && !host.Closing && networkReady;
        if (!on) ClearNetworkSecret();
        if (networkWatching == on && !(on && restart)) return;
        networkWatching = on;
        ++networkWatchId;
        networkPolling = false;
        networkTimer?.Stop();
        if (!networkWatchPending) ApplyNetworkWatch();
    }

    // Restoring a failed network root can take longer than a status read.
    // Keep watch changes in order and start reading only after the new watch.
    private void ApplyNetworkWatch()
    {
        if (host.Closing) return;
        long id = networkWatchId;
        networkWatchPending = true;
        void Done(JsonElement result)
        {
            networkWatchPending = false;
            if (host.Closing) return;
            if (id != networkWatchId) { ApplyNetworkWatch(); return; }
            if (!networkWatching) return;
            var opening = networkOpening;
            networkOpening = null;
            if (!result.Ok())
            {
                ClearNetworkSecret();
                networkLive.Clear();
                networkUpdate?.Invoke();
                string code = result.Str("code");
                if (code is not ("networkRead" or "BUSY")) code = "bridgeLost";
                if (opening != null) opening(code);
                else NetworkFailed(code);
                return;
            }
            if (networkTimer == null)
            {
                networkTimer = DispatcherQueue.CreateTimer();
                networkTimer.Interval = TimeSpan.FromSeconds(2);
                networkTimer.Tick += (_, _) => RefreshNetworkState();
            }
            networkTimer.Start();
            opening?.Invoke(null);
            RefreshNetworkState();
        }
        if (!host.Send("networkWatch", args: new() { ["on"] = networkWatching }, complete: Done))
            Done(default);
    }

    private void RefreshNetworkState()
    {
        if (host.Closing) { networkTimer?.Stop(); return; }
        if (!networkWatching || networkWatchPending || networkPolling) return;
        long id = networkWatchId;
        networkPolling = true;
        void Done(JsonElement result)
        {
            if (id != networkWatchId) return;
            networkPolling = false;
            if (!networkWatching) return;
            var data = result.Field("data");
            if (!result.Ok() || data.Field("networks") is not { ValueKind: JsonValueKind.Array } rows)
            {
                ClearNetworkSecret();
                networkLive.Clear();
                if (data.Str("state") == "failed") networkTimer?.Stop();
                NetworkFailed(data.Str("state") == "failed" ? "bridgeLost" : "read");
            }
            else
            {
                networkLive.Clear();
                foreach (var row in rows.EnumerateArray()) networkLive[row.Str("id")] = row.Clone();
            }
            networkUpdate?.Invoke();
        }
        if (!host.Send("networkStatus", complete: Done)) Done(default);
    }

    private static string NetworkState(JsonElement state)
    {
        int count = state.Int("leases");
        var text = state.Str("phase") switch
        {
            "checking" => "net_state_checking",
            "notLoggedIn" => "net_state_not_logged_in",
            "connecting" => "net_state_connecting",
            "waitingBrowser" => "net_state_waiting_browser",
            "waitingApproval" => "net_state_waiting_approval",
            "expired" => "net_state_expired",
            "loggedIn" => "net_state_logged_in",
            "active" when count == 0 => "net_state_connected",
            _ when count > 0 => "net_state_active",
            _ => ""
        };
        return text == "" ? "" : Strings.Net(text) + (count == 0 ? "" : " · " +
            Strings.Net(count == 1 ? "net_connections_one" : "net_connections_other", count));
    }

    private static TextBlock NetworkNote(string text = "") => new()
    {
        Text = text, TextWrapping = TextWrapping.Wrap, Style = StyleFor("Subtle")
    };

    private static Button NetworkAction(string text, Action run, bool primary = false)
    {
        var button = new Button { Content = text };
        if (primary) button.Style = StyleFor("AccentButtonStyle");
        button.Click += (_, _) => run();
        return button;
    }

    private StackPanel NetworkPage(string title, Action back)
    {
        ResetNetworkPage();
        networkBack = back;
        var (surface, fields, button) = FormPage(title, back);
        networkFocus = button;
        NetworkPanel.Content = surface;
        NetworkPanel.ChangeView(null, 0, null, true);
        EnterPage(NetworkPanel);
        FocusHosts();
        return fields;
    }

    private void ShowNetworks(Action? returned = null, Action? initial = null)
    {
        if (hostWrite || host.Closing || !browsing || modal) return;
        networkReturn = returned;
        networkEditorReturn = HostEditor.Visibility == Visibility.Visible;
        HostEditor.Visibility = HostList.Visibility = Visibility.Collapsed;
        NetworkPanel.Visibility = Visibility.Visible;
        Begin();
        void Begin()
        {
            var page = NetworkPage(Strings.Net(initial == null ? "menu_network" : "tailnet_choose_device"), LeaveNetworks);
            int ticket = networkPage;
            bool Current() => ticket == networkPage && networksVisible && !host.Closing;
            page.Children.Add(NetworkNote(Strings.Net("networks_loading")));
            EnsureNetwork(ok =>
            {
                if (!Current()) return;
                if (!ok)
                {
                    page.Children.Clear();
                    page.Children.Add(NetworkAction(Strings.Retry, Begin));
                    return;
                }
                networkOpening = code =>
                {
                    if (!Current()) return;
                    if (code != null)
                    {
                        page.Children.Clear();
                        page.Children.Add(Bar(Strings.NetworkError(code), false, (Strings.Retry, Begin)));
                    }
                    else if (initial != null) initial();
                    else NetworkList();
                };
                WatchNetworks(restart: true);
            });
        }
    }

    private void CloseNetworkPage()
    {
        ResetNetworkPage();
        networkFocus = null;
        networkReturn = null;
        networkEditorReturn = false;
        NetworkPanel.Content = null;
        NetworkPanel.Visibility = Visibility.Collapsed;
        WatchNetworks();
    }

    private void LeaveNetworks()
    {
        if (hostWrite || !networksVisible) return;
        bool editor = networkEditorReturn;
        var returned = networkReturn;
        CloseNetworkPage();
        var page = editor ? HostEditor : HostList;
        page.Visibility = Visibility.Visible;
        returned?.Invoke();
        if (!editor) { DrawCards(); ReadHosts(); }
        if (browsing) { EnterPage(page); FocusHosts(); }
    }

    private void NetworkList()
    {
        var page = NetworkPage(Strings.Net("menu_network"), LeaveNetworks);
        var loading = NetworkNote(Strings.Net("networks_loading"));
        page.Children.Add(loading);
        int ticket = networkPage;
        ReadNetworks(ok =>
        {
            if (ticket != networkPage) return;
            page.Children.Remove(loading);
            if (!ok)
            {
                page.Children.Add(Bar(Strings.Net("networks_unreadable"), false, (Strings.Net("action_retry"), NetworkList)));
                return;
            }
            var labels = new List<Action>();
            foreach (bool tail in new[] { true, false })
            {
                page.Children.Add(new TextBlock { Text = Strings.Net(tail ? "section_tailscale" : "section_proxy"),
                    FontWeight = FontWeights.SemiBold });
                var group = new StackPanel { Spacing = 2 };
                var rows = networkEntries.Values.Where(n => (n.Str("kind") == "TAILSCALE") == tail).ToList();
                foreach (var row in rows)
                {
                    string name = row.Str("name"), id = row.Str("id");
                    var label = NetworkNote();
                    string summary = tail ? (row.Str("controlUrl") == officialControl ?
                        Strings.Net("control_official") : row.Str("controlUrl")) :
                        $"{row.Str("proxyType")} · {row.Str("proxyHost")}:{row.Int("proxyPort")}";
                    var card = NetworkAction(name, () => NetworkForm(tail, row));
                    card.HorizontalAlignment = HorizontalAlignment.Stretch;
                    card.HorizontalContentAlignment = HorizontalAlignment.Left;
                    card.MinHeight = 60;
                    card.Content = new StackPanel { Spacing = 3, Children = {
                        new TextBlock { Text = name, TextTrimming = TextTrimming.CharacterEllipsis }, label } };
                    AutomationProperties.SetName(card, name);
                    group.Children.Add(card);
                    labels.Add(() =>
                    {
                        var state = Live(id);
                        string status = NetworkState(state);
                        string failure = state.Field("login").Str("code");
                        if (failure != "") status = Strings.NetworkError(failure, name);
                        label.Text = status == "" ? summary : summary + " · " + status;
                    });
                }
                if (rows.Count == 0) group.Children.Add(NetworkNote(Strings.Net(tail ? "tailscale_empty" : "proxy_empty")));
                if (tail && rows.Count >= 8) group.Children.Add(NetworkNote(Strings.Net("tailnet_limit", 8)));
                else group.Children.Add(NetworkAction(Strings.Net(tail ? "add_tailnet" : "add_proxy"),
                    () => NetworkForm(tail, default)));
                page.Children.Add(group);
            }
            page.Children.Add(NetworkNote(Strings.Net("network_usage_hint")));
            networkUpdate = () => labels.ForEach(update => update());
            networkUpdate();
            RefreshNetworkState();
        });
    }
}
