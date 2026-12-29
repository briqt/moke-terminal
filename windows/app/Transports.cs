// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Net.NetworkInformation;
using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private sealed class TransportFields
    {
        private readonly RadioButtons protocol = new() { MaxColumns = 3 };
        private readonly TextBlock warning = new() { Text = Strings.TelnetWarning, TextWrapping = TextWrapping.Wrap };
        private readonly ComboBox charset = Choices(Strings.Charset, "UTF-8", "GB18030 / GBK");
        private readonly ComboBox erase = Choices(Strings.Backspace, Strings.Del, Strings.CtrlH);
        private readonly TextBox login;
        private readonly TextBox forwards;
        internal bool Telnet => protocol.SelectedIndex == 2;
        internal bool Mosh => protocol.SelectedIndex == 1;

        internal TransportFields(StackPanel fields, RemoteHost? original)
        {
            AutomationProperties.SetName(protocol, Strings.Protocol);
            foreach (string name in new[] { "SSH", "mosh", "Telnet" }) protocol.Items.Add(name);
            protocol.SelectedIndex = original?.Protocol switch { "telnet" => 2, "mosh" => 1, _ => 0 };
            fields.Children.Add(protocol);
            charset.SelectedIndex = original?.Charset == "GB18030" ? 1 : 0;
            erase.SelectedIndex = original?.Backspace == "CTRL_H" ? 1 : 0;
            login = HostField(Strings.LoginCommand, original?.Login ?? "");
            login.AcceptsReturn = true;
            login.TextWrapping = TextWrapping.Wrap;
            login.MaxHeight = 144;
            forwards = HostField(Strings.ForwardPorts, original?.Forwards ?? "");
            forwards.PlaceholderText = "5173, 8080";
        }

        internal void Bind(StackPanel fields, TextBox user, TextBox port, StackPanel credentials,
            ComboBox? multiplexer, TextBox startup, ComboBox jump, Action layout)
        {
            var hint = new TextBlock { Text = Strings.MoshJump, TextWrapping = TextWrapping.Wrap };
            fields.Children.Add(hint);
            fields.Children.Add(startup);
            fields.Children.Add(charset);
            fields.Children.Add(erase);
            fields.Children.Add(login);
            fields.Children.Add(forwards);
            bool wasTelnet = Telnet;
            void Hint() => hint.Visibility = Mosh && jump.SelectedIndex > 0 ? Visibility.Visible : Visibility.Collapsed;
            void Update()
            {
                if (protocol.SelectedIndex < 0) return;
                string previous = port.Text.Trim();
                int next = Native.moke_switched_port(previous, (nuint)previous.Length, wasTelnet ? 1 : 0, Telnet ? 1 : 0);
                if (next > 0) port.Text = next.ToString();
                wasTelnet = Telnet;
                var ssh = Telnet ? Visibility.Collapsed : Visibility.Visible;
                user.Visibility = credentials.Visibility = startup.Visibility = forwards.Visibility = ssh;
                if (multiplexer != null) multiplexer.Visibility = ssh;
                warning.Visibility = charset.Visibility = erase.Visibility = Telnet ? Visibility.Visible : Visibility.Collapsed;
                layout();
                Hint();
            }
            fields.Children.Insert(fields.Children.IndexOf(credentials), warning);
            jump.SelectionChanged += (_, _) => Hint();
            protocol.SelectionChanged += (_, _) => Update();
            Update();
        }

        internal void Apply(JsonObject args)
        {
            args["protocol"] = Telnet ? "telnet" : Mosh ? "mosh" : "ssh";
            args["telnetCharset"] = charset.SelectedIndex == 1 ? "GB18030" : "UTF_8";
            args["telnetBackspace"] = erase.SelectedIndex == 1 ? "CTRL_H" : "DEL";
            args["loginCommand"] = login.Text;
            if (!Telnet) args["forwardPorts"] = forwards.Text;
        }
    }

    private void WatchTransport()
    {
        var dispatcher = DispatcherQueue;
        void Changed(object? sender, EventArgs args) =>
            dispatcher.TryEnqueue(() => TransportEvent("path"));
        NetworkChange.NetworkAddressChanged += Changed;
        Closed += (_, _) => NetworkChange.NetworkAddressChanged -= Changed;
    }

    private void TransportEvent(string kind)
    {
        if (host.Closing || !sessions.Any(r => r.Remote?.Target.Protocol == "mosh")) return;
        host.Send("transportEvent", args: new() { ["kind"] = kind });
    }

    private void LoginControl(SessionRow row, ulong attempt)
    {
        if (host.Closing || modal || offTerminal || current != row || row.Hidden ||
            row.Remote is not { ControlRequired: true, Command: 0 } login || login.Attempt != attempt ||
            login.Stage is not ("ready" or "selecting")) return;
        if (!host.SendTracked("controlLogin", row.Id, new() { ["attempt"] = attempt }, result =>
        {
            bool cancelled = login.Cancelling;
            login.EndControl(result.Ok());
            if (!sessions.Contains(row) || row.Hidden || login.Attempt != attempt) return;
            row.RefreshState();
            UpdateHeader();
            if (row.CloseAfterLogin)
            {
                row.CloseAfterLogin = false;
                RequestClose(row);
            }
            else if (!result.Ok() && !cancelled && current == row && !offTerminal && !host.Closing &&
                !login.ControlChallenge && login.Stage != "disconnected" && result.Str("code") is not ("stale" or "cancelled" or "controlChallenge"))
                ShowError("ssh", Strings.HostError(result.Str("code")));
        }, out var id)) return;
        login.BeginControl(id);
        UpdateHeader();
    }

    private readonly MenuFlyoutSubItem coding = new() { Text = Strings.Charset };
    private readonly MenuFlyoutSubItem backspace = new() { Text = Strings.Backspace };

    private void TelnetMenu()
    {
        if (menu.Items.Contains(coding))
        {
            menu.Items.Remove(coding);
            menu.Items.Remove(backspace);
        }
        if (current is not { Remote: { Target.Telnet: true } connection } row) return;
        ulong attempt = connection.Attempt;
        string charset = row.State.Str("telnetCharset");
        string erase = row.State.Str("telnetBackspace");
        void Group(MenuFlyoutSubItem group, string selected, params (string Label, string Value)[] choices)
        {
            group.Items.Clear();
            foreach (var (label, value) in choices)
            {
                var item = new ToggleMenuFlyoutItem { Text = label, IsChecked = selected == value };
                item.Click += (_, _) =>
                {
                    if (current != row || connection.Attempt != attempt || !CanType) return;
                    host.Send("telnetCoding", row.Id, new()
                    {
                        ["attempt"] = attempt,
                        ["telnetCharset"] = group == coding ? value : charset,
                        ["telnetBackspace"] = group == backspace ? value : erase
                    });
                };
                group.Items.Add(item);
            }
            menu.Items.Add(group);
        }
        Group(coding, charset, ("UTF-8", "UTF_8"), ("GB18030 / GBK", "GB18030"));
        Group(backspace, erase, (Strings.Del, "DEL"), (Strings.CtrlH, "CTRL_H"));
    }
}
