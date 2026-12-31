// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private ComboBox NetworkSelector(StackPanel page, string selected,
        TextBox address, ComboBox jump, Func<RemoteHost?> gateway, Action<string> choose)
    {
        var picker = Choices(Strings.Net("menu_network"));
        var note = NetworkNote();
        var devices = NetworkAction(Strings.Net("tailnet_choose_device"), SelectDevice);
        var entries = new List<JsonElement>();
        bool filling = false, readable = true;
        page.Children.Add(picker);
        page.Children.Add(note);
        page.Children.Add(devices);

        void Explain()
        {
            var via = gateway();
            picker.IsEnabled = jump.SelectedIndex == 0;
            note.Text = !readable ? Strings.Net("networks_unreadable") : via != null ?
                Strings.Net("network_via_jump", via.Label, NetworkName(via.NetworkId)) :
                selected != "" && !networkEntries.ContainsKey(selected) ? Strings.Net("network_missing_error") : "";
            note.Visibility = note.Text.Length == 0 ? Visibility.Collapsed : Visibility.Visible;
            devices.Visibility = picker.IsEnabled && readable && networkEntries.GetValueOrDefault(selected).Str("kind") == "TAILSCALE"
                ? Visibility.Visible : Visibility.Collapsed;
        }

        void Fill()
        {
            filling = true;
            picker.Items.Clear();
            entries.Clear();
            picker.Items.Add(Strings.DirectRoute);
            if (readable)
                foreach (var item in networkEntries.Values)
                {
                    entries.Add(item);
                    string kind = item.Str("kind") == "TAILSCALE" ? Strings.Net("section_tailscale") : item.Str("proxyType");
                    picker.Items.Add($"{item.Str("name")} · {kind}");
                }
            picker.Items.Add(Strings.ManageNetworks);
            int index = entries.FindIndex(n => n.Str("id") == selected);
            picker.SelectedIndex = selected == "" ? 0 : index < 0 ? -1 : index + 1;
            picker.PlaceholderText = Strings.Net(readable ? "network_missing_option" : "networks_unreadable");
            filling = false;
            Explain();
        }

        void Reload() => ReadNetworks(ok =>
        {
            if (editPage != page) return;
            readable = ok;
            Fill();
            picker.Focus(FocusState.Programmatic);
        });

        void SelectDevice()
        {
            if (editPage != page || hostWrite || !networkEntries.TryGetValue(selected, out var item)) return;
            ShowNetworks(null, () => NetworkDevices(item, value =>
            {
                if (editPage != page || !picker.IsEnabled || selected != item.Str("id")) return;
                address.Text = value;
                address.Focus(FocusState.Programmatic);
            }));
        }

        picker.SelectionChanged += (_, _) =>
        {
            if (filling || picker.SelectedIndex < 0) return;
            if (picker.SelectedIndex == entries.Count + 1)
            {
                Fill();
                ShowNetworks(Reload);
                return;
            }
            selected = picker.SelectedIndex == 0 ? "" : entries[picker.SelectedIndex - 1].Str("id");
            choose(selected);
            Explain();
        };
        jump.SelectionChanged += (_, _) => Explain();
        Fill();
        ReadNetworks(ok =>
        {
            if (editPage != page) return;
            readable = ok;
            Fill();
        });
        return picker;
    }

    private void NetworkDevices(JsonElement entry, Action<string> use)
    {
        var page = NetworkPage(Strings.Net("tailnet_choose_device"), LeaveNetworks);
        int ticket = networkPage;
        var search = HostField(Strings.Net("tailnet_search_devices"), "");
        page.Children.Add(search);
        var items = new StackPanel { Spacing = 4 };
        page.Children.Add(items);
        items.Children.Add(NetworkNote(Strings.Net("tailnet_devices_loading")));
        string id = entry.Str("id");
        void Retry() => NetworkDevices(entry, use);
        void Complete(JsonElement result)
        {
            if (ticket != networkPage) return;
            items.Children.Clear();
            if (!result.Ok() || result.Field("data").Field("items") is not { ValueKind: JsonValueKind.Array } rows)
            {
                string code = result.Str("code");
                string why = IsNetworkError(code) ? Strings.NetworkError(code, entry.Str("name")) : Strings.Net("tailnet_devices_error");
                items.Children.Add(Bar(why, false, (Strings.Retry, Retry), (Strings.ManageNetworks, NetworkList)));
                return;
            }
            var snapshot = rows.Clone();
            void Draw()
            {
                items.Children.Clear();
                string query = search.Text.Trim();
                foreach (var device in snapshot.EnumerateArray())
                {
                    string name = device.Str("name"), address = device.Str("address");
                    if (!name.Contains(query, StringComparison.OrdinalIgnoreCase) &&
                        !address.Contains(query, StringComparison.OrdinalIgnoreCase)) continue;
                    string state = Strings.Net(device.Flag("online") ? "tailnet_device_online" : "tailnet_device_offline");
                    var button = NetworkAction(name, () => ReadNetworks(ok =>
                    {
                        if (ticket != networkPage || !browsing) return;
                        if (!ok || networkEntries.GetValueOrDefault(id).Str("stamp") != entry.Str("stamp"))
                        {
                            Report("network", "tailnet_devices_stale", message: Strings.Net("tailnet_devices_stale"));
                            return;
                        }
                        LeaveNetworks();
                        use(address);
                    }));
                    button.Content = new StackPanel { Children = {
                        new TextBlock { Text = name, TextTrimming = TextTrimming.CharacterEllipsis },
                        NetworkNote(address + " · " + state) } };
                    button.HorizontalAlignment = HorizontalAlignment.Stretch;
                    button.HorizontalContentAlignment = HorizontalAlignment.Left;
                    items.Children.Add(button);
                }
                if (items.Children.Count == 0)
                    items.Children.Add(NetworkNote(Strings.Net(snapshot.GetArrayLength() == 0 ?
                        "tailnet_devices_empty" : "tailnet_devices_no_matches")));
            }
            search.TextChanged += (_, _) => Draw();
            Draw();
        }
        if (!host.Send("networkDevices", args: new() { ["id"] = id }, complete: Complete)) Complete(default);
    }
}
