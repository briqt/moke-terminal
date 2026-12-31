// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Globalization;
using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Windows.System;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private void NetworkForm(bool tail, JsonElement row)
    {
        string id = row.Str("id");
        bool existing = id.Length != 0;
        var title = tail ? (existing ? "network_edit_tailnet" : "add_tailnet") :
            (existing ? "network_edit_proxy" : "add_proxy");
        var page = NetworkPage(Strings.Net(title), NetworkList);
        int ticket = networkPage;
        var name = HostField(Strings.Net("field_name_required"), row.Str("name"));
        page.Children.Add(name);
        var status = new StackPanel { Spacing = 8 };
        var errors = new StackPanel { Visibility = Visibility.Collapsed };
        var confirmation = new StackPanel { Visibility = Visibility.Collapsed };
        var secret = FormPassword(Strings.Net(tail ? "field_auth_key" : "field_proxy_password"));
        networkSecret = secret;
        void ShowSecret(bool visible)
        {
            var next = visible ? Visibility.Visible : Visibility.Collapsed;
            if (secret.Visibility == next) return;
            secret.Visibility = next;
            if (!visible) secret.Password = "";
        }
        Func<bool, JsonObject?> draft = null!;
        Func<bool> sendSecret = null!;
        var save = NetworkAction(Strings.Save, () => Save(false), true);
        var login = NetworkAction(Strings.Net("action_login"), () => Save(true), true);
        Action? updateLogin = null;

        if (tail)
        {
            var official = Choices(Strings.Net("field_control"), Strings.Net("control_official"), Strings.Net("control_self_hosted"));
            official.SelectedIndex = !existing || row.Str("controlUrl") == officialControl ? 0 : 1;
            var control = HostField(Strings.Net("field_control_url"), official.SelectedIndex == 0 ? "" : row.Str("controlUrl"));
            var locked = NetworkNote(Strings.Net("control_locked_note"));
            var device = HostField(Strings.Net("field_device_name"), row.Str("deviceName"));
            device.PlaceholderText = Strings.Net("device_name_hint");
            var method = Choices(Strings.Net("field_login_method"), Strings.Net("login_method_browser"), Strings.Net("field_auth_key"));
            secret.PlaceholderText = Strings.Net("auth_key_hint");
            page.Children.Add(official);
            page.Children.Add(control);
            page.Children.Add(locked);
            page.Children.Add(device);
            if (existing) page.Children.Add(status);
            page.Children.Add(method);
            page.Children.Add(secret);
            string ControlUrl() => official.SelectedIndex == 0 ? officialControl : control.Text.Trim();
            void UpdateSave()
            {
                control.Visibility = official.SelectedIndex == 1 ? Visibility.Visible : Visibility.Collapsed;
                bool changed = !existing || name.Text.Trim() != row.Str("name") ||
                    device.Text.Trim() != row.Str("deviceName") || ControlUrl() != row.Str("controlUrl");
                login.Content = Strings.Net(changed ? "action_save_and_login" : "action_login");
            }
            official.SelectionChanged += (_, _) => UpdateSave();
            control.TextChanged += (_, _) => UpdateSave();
            device.TextChanged += (_, _) => UpdateSave();
            name.TextChanged += (_, _) => UpdateSave();
            UpdateSave();
            method.SelectionChanged += (_, _) => ShowSecret(method.Visibility == Visibility.Visible && sendSecret());
            sendSecret = () => method.SelectedIndex == 1;
            draft = signingIn => new JsonObject
            {
                ["controlUrl"] = ControlUrl(), ["deviceName"] = device.Text.Trim(),
                ["useKey"] = signingIn && method.SelectedIndex == 1
            };
            string previous = "";
            updateLogin = () =>
            {
                var live = Live(id);
                var flow = live.Field("login");
                string phase = !existing ? "notLoggedIn" : live.Str("phase");
                if (phase == "") phase = "checking";
                ulong attempt = flow.Number("attempt");
                string state = NetworkState(live);
                string error = flow.Str("code");
                var node = live.Field("node");
                string identity = string.Join(" · ", new[] { node.Str("loginName"), node.Str("tailnet") }
                    .Where(part => !string.IsNullOrWhiteSpace(part)).Distinct());
                string addresses = node.Field("ips") is { ValueKind: JsonValueKind.Array } ips
                    ? string.Join("  ", ips.EnumerateArray().Select(ip => ip.GetString())) : "";
                string key = $"{phase}/{state}/{attempt}/{error}/{identity}/{addresses}";
                if (previous == key) return;
                previous = key;
                var actions = live.Field("actions");
                bool canLogIn = !existing || actions.Flag("login") || row.Flag("invalidControl");
                bool canEdit = !existing || actions.Flag("edit") || row.Flag("invalidControl");
                official.IsEnabled = control.IsEnabled = canEdit;
                locked.Visibility = canEdit ? Visibility.Collapsed : Visibility.Visible;
                login.Visibility = method.Visibility = canLogIn ? Visibility.Visible : Visibility.Collapsed;
                save.Style = canLogIn ? null : StyleFor("AccentButtonStyle");
                if (error.Length != 0) secret.Password = "";
                ShowSecret(canLogIn && sendSecret());
                save.IsEnabled = !existing || actions.Flag("save");
                status.Children.Clear();
                if (existing) status.Children.Add(NetworkNote(state.Length != 0 ? state : Strings.Net("net_state_checking")));
                if (phase == "waitingApproval")
                    status.Children.Add(NetworkNote(Strings.NetworkError("NEEDS_MACHINE_AUTH")));
                if (error.Length != 0 && (phase != "waitingApproval" || error != "NEEDS_MACHINE_AUTH"))
                    status.Children.Add(Bar(Strings.NetworkError(error, row.Str("name")), false));
                void Cancel()
                {
                    secret.Password = "";
                    if (!host.Send("networkCancel", args: new() { ["id"] = id, ["attempt"] = attempt },
                        complete: _ => RefreshNetworkState())) Error("busy");
                }
                if (actions.Flag("browser"))
                {
                    status.Children.Add(NetworkNote(Strings.Net("net_return_after_login")));
                    status.Children.Add(NetworkAction(Strings.Net("action_reopen_login"), () => OpenLogin(id, attempt, false, ticket)));
                    OpenLogin(id, attempt, true, ticket);
                }
                if (actions.Flag("cancel"))
                    status.Children.Add(NetworkAction(Strings.Net("action_cancel_login"), Cancel));
                if (actions.Flag("logout"))
                {
                    if (identity.Length != 0) status.Children.Add(NetworkNote(identity));
                    if (addresses.Length != 0) status.Children.Add(new TextBlock
                        { Text = addresses, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true });
                    status.Children.Add(NetworkNote(Strings.Net("net_logged_in_hint")));
                    status.Children.Add(NetworkAction(Strings.Net("action_logout"), () => Confirm(true)));
                }
            };
        }
        else
        {
            string[] types = ["SOCKS5", "SOCKS4", "HTTP", "HTTPS"];
            static int DefaultPort(string type) => type switch { "HTTP" => 8080, "HTTPS" => 443, _ => 1080 };
            var type = Choices(Strings.Net("field_proxy_type"), types);
            type.SelectedIndex = Math.Max(0, Array.IndexOf(types, row.Str("proxyType")));
            string selected = types[type.SelectedIndex];
            var address = HostField(Strings.Net("field_proxy_host"), row.Str("proxyHost"));
            var port = HostField(Strings.Net("field_port"), row.Int("proxyPort", DefaultPort(selected)).ToString(CultureInfo.InvariantCulture));
            var endpoint = Columns(2);
            endpoint.ColumnDefinitions[1].Width = new GridLength(96);
            Cell(endpoint, address, 0);
            Cell(endpoint, port, 1);
            var username = HostField(Strings.Net("field_proxy_username"), row.Str("username"));
            var keep = new CheckBox { Content = Strings.KeepProxyPassword, IsChecked = row.Flag("hasPassword") };
            var certificate = HostField(Strings.Net("field_extra_ca"), row.Str("extraCaPem"));
            certificate.AcceptsReturn = true;
            certificate.MinHeight = 88;
            certificate.TextWrapping = TextWrapping.Wrap;
            certificate.PlaceholderText = Strings.Net("extra_ca_hint");
            var note = NetworkNote();
            var caution = NetworkNote(Strings.Net("proxy_http_plaintext_note"));
            page.Children.Add(type);
            page.Children.Add(endpoint);
            page.Children.Add(username);
            page.Children.Add(keep);
            page.Children.Add(secret);
            page.Children.Add(certificate);
            page.Children.Add(caution);
            page.Children.Add(note);
            void Changed()
            {
                if (type.SelectedIndex < 0) return;
                string next = types[type.SelectedIndex];
                if (port.Text == DefaultPort(selected).ToString(CultureInfo.InvariantCulture))
                    port.Text = DefaultPort(next).ToString(CultureInfo.InvariantCulture);
                selected = next;
                bool noPassword = selected == "SOCKS4";
                keep.Visibility = !noPassword && row.Flag("hasPassword") ? Visibility.Visible : Visibility.Collapsed;
                ShowSecret(!noPassword && keep.IsChecked != true);
                string label = Strings.Net(noPassword ? "field_user_id_optional" : "field_proxy_username");
                if (username.Header is TextBlock header && header.Text != label)
                {
                    header.Text = label;
                    AutomationProperties.SetName(username, label);
                }
                certificate.Visibility = selected == "HTTPS" ? Visibility.Visible : Visibility.Collapsed;
                note.Text = Strings.Net(selected == "SOCKS5" ? "proxy_socks5_udp_note" : "proxy_no_udp_note");
                caution.Visibility = selected == "HTTP" && (username.Text != "" || keep.IsChecked == true || secret.Password.Length != 0)
                    ? Visibility.Visible : Visibility.Collapsed;
            }
            type.SelectionChanged += (_, _) => Changed();
            keep.Checked += (_, _) => Changed();
            keep.Unchecked += (_, _) => Changed();
            username.TextChanged += (_, _) => Changed();
            secret.PasswordChanged += (_, _) => Changed();
            Changed();
            sendSecret = () => selected != "SOCKS4" && keep.IsChecked != true;
            draft = _ =>
            {
                if (!ushort.TryParse(port.Text.Trim(), NumberStyles.None, CultureInfo.InvariantCulture, out ushort number) || number == 0)
                { Error("port"); return null; }
                string pem = selected == "HTTPS" ? certificate.Text.Trim().ReplaceLineEndings("\n") : "";
                if (pem.Length != 0 && !ValidCertificate(pem))
                { Error("ca"); return null; }
                return new JsonObject
                {
                    ["proxyType"] = selected, ["proxyHost"] = address.Text.Trim(), ["proxyPort"] = number,
                    ["username"] = username.Text, ["keepPassword"] = keep.IsChecked == true,
                    ["extraCaPem"] = pem
                };
            };
        }

        page.Children.Add(errors);
        page.Children.Add(confirmation);
        var delete = existing ? NetworkAction(Strings.Net("network_delete"), () => Confirm(false)) : null;
        var cancel = NetworkAction(Strings.Cancel, NetworkList);
        page.Children.Add(tail ? FormActions(delete, login, save, cancel) : FormActions(delete, save, cancel));
        networkUpdate = updateLogin;
        updateLogin?.Invoke();
        networkFocus = name;
        FocusHosts();

        void Error(string code)
        {
            secret.Password = "";
            errors.Children.Clear();
            errors.Children.Add(Bar(Strings.NetworkError(code, name.Text), false));
            errors.Visibility = Visibility.Visible;
            errors.StartBringIntoView();
        }

        void Busy(bool active)
        {
            hostWrite = active;
            NetworkPanel.IsEnabled = !active;
        }

        void Save(bool signingIn)
        {
            if (ticket != networkPage || hostWrite) return;
            var args = draft(signingIn);
            if (args == null) return;
            if (existing) { args["id"] = id; args["stamp"] = row.Str("stamp"); }
            args["name"] = name.Text.Trim();
            args["kind"] = tail ? "TAILSCALE" : "PROXY";
            args["login"] = signingIn;
            Busy(true);
            string value = (!tail || signingIn) && sendSecret() ? secret.Password : "";
            secret.Password = "";
            if (!host.SaveNetwork(args, value, result =>
            {
                Busy(false);
                if (ticket != networkPage) return;
                if (!result.Ok()) { Error(result.Str("code")); return; }
                if (!signingIn) { NetworkList(); return; }
                string saved = result.Field("data").Str("id");
                ReadNetworks(ok =>
                {
                    if (ticket != networkPage) return;
                    if (!ok || !networkEntries.TryGetValue(saved, out var updated)) { Error("read"); return; }
                    NetworkForm(true, updated);
                    RefreshNetworkState();
                });
            })) { Busy(false); Error("busy"); }
        }

        void Confirm(bool logout)
        {
            secret.Password = "";
            confirmation.Children.Clear();
            string text = Strings.Net(logout ? "logout_title" : "network_delete_title", row.Str("name"));
            if (!logout && row.Field("hosts").ValueKind != JsonValueKind.Number) { Error("read"); return; }
            int users = row.Int("hosts");
            int active = sessions.Count(s => s.Remote?.Target.RouteNetwork == id);
            if (!logout && users > 0) text += "\n" + Strings.Net(users == 1 ? "network_delete_hosts_one" : "network_delete_hosts_other", users);
            if (active > 0) text += "\n" + Strings.Net(active == 1 ? "network_close_sessions_one" : "network_close_sessions_other", active);
            if (logout) text += "\n" + Strings.Net("logout_message");
            else
            {
                if (tail && Live(id).Str("phase") != "notLoggedIn") text += "\n" + Strings.Net("network_delete_tailnet");
                text += "\n" + Strings.Net("network_delete_plain");
            }
            void CancelConfirmation()
            {
                secret.Password = "";
                confirmation.Visibility = Visibility.Collapsed;
                confirmation.Children.Clear();
            }
            confirmation.Children.Add(Bar(text, false, (Strings.Cancel, CancelConfirmation),
                (logout ? Strings.Net("action_logout") : Strings.Delete, () => Retire(logout))));
            confirmation.Visibility = Visibility.Visible;
            confirmation.UpdateLayout();
            if (Microsoft.UI.Xaml.Input.FocusManager.FindFirstFocusableElement(confirmation) is Control back)
                back.Focus(FocusState.Keyboard);
            confirmation.StartBringIntoView();
        }

        void Retire(bool logout)
        {
            if (hostWrite || ticket != networkPage) return;
            secret.Password = "";
            Busy(true);
            if (!host.Send(logout ? "networkLogout" : "networkDelete", args: new() { ["id"] = id, ["stamp"] = row.Str("stamp") },
                complete: result =>
                {
                    Busy(false);
                    if (ticket != networkPage) return;
                    if (!result.Ok())
                    {
                        if (result.Str("code") != "unconfirmed") { Error(result.Str("code")); return; }
                        confirmation.Children.Clear();
                        string message = Strings.Net(logout ? "network_logout_unconfirmed" : "network_delete_unconfirmed");
                        if (tail && !logout) message += "\n" + Strings.Net("network_delete_check_login");
                        confirmation.Children.Add(Bar(message, false, (Strings.Refresh, NetworkList)));
                        return;
                    }
                    bool stopped = result.Field("data").Flag("uploadStopped");
                    if (tail && result.Field("data").Flag("offline"))
                    {
                        string offline = Strings.Net("network_logout_offline", row.Str("name"));
                        if (stopped) offline = Strings.Notice("network", "uploadStopped") + "\n" + offline;
                        Report("network", "network_logout_offline", message: offline);
                    }
                    else if (stopped) Report("network", "uploadStopped");
                    NetworkList();
                })) { Busy(false); Error("busy"); }
        }
    }

    private static bool ValidCertificate(string pem)
    {
        var certificates = new System.Security.Cryptography.X509Certificates.X509Certificate2Collection();
        try
        {
            certificates.ImportFromPem(pem);
            return certificates.Count != 0;
        }
        catch (System.Security.Cryptography.CryptographicException) { return false; }
        finally { foreach (var certificate in certificates) certificate.Dispose(); }
    }

    private void OpenLogin(string id, ulong attempt, bool automatic, int ticket)
    {
        if (!networkWatching || ticket != networkPage) return;
        host.Send("networkLoginUrl", args: new() { ["id"] = id, ["attempt"] = attempt, ["auto"] = automatic },
            complete: async response =>
            {
                if (!networkWatching || ticket != networkPage || Live(id).Field("login").Number("attempt") != attempt) return;
                string value = response.Field("data").Str("url");
                if (automatic && value == "") return;
                if (Uri.TryCreate(value, UriKind.Absolute, out var target) && target.Scheme == Uri.UriSchemeHttps && target.UserInfo.Length == 0)
                {
                    try { if (await Launcher.LaunchUriAsync(target)) return; }
                    catch (Exception) { }
                }
                Report("network", "tailnet_ssh_browser_unavailable", message: Strings.Net("tailnet_ssh_browser_unavailable"));
            });
    }
}
