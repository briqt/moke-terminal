// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using Microsoft.UI.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private Control? editorFocus;
    private StackPanel? editPage;

    private void ShowList()
    {
        if (hostWrite) return;
        cancelKey = null;
        editorFocus = null;
        editPage = null;
        HostEditor.Content = null;
        HostEditor.Visibility = Visibility.Collapsed;
        HostList.IsEnabled = true;
        HostList.Visibility = Visibility.Visible;
        if (!browsing) return;
        DrawCards();
        if (pendingRefresh) ConfigurationChanged();
        EnterPage(HostList);
        FocusHosts();
    }

    private static TextBox HostField(string label, string value, bool required = false)
    {
        var field = new TextBox
        {
            Header = new TextBlock { Text = required ? label + " *" : label, Style = StyleFor("Subtle") },
            IsSpellCheckEnabled = false, IsTextPredictionEnabled = false, Text = value, MinWidth = 0
        };
        AutomationProperties.SetName(field, label);
        AutomationProperties.SetIsRequiredForForm(field, required);
        return field;
    }

    private void EditHost(RemoteHost? original, bool delete = false)
    {
        if (original?.Config == true || hostWrite || !browsing || modal || host.Closing) return;
        var page = new StackPanel { MaxWidth = 720, Padding = new Thickness(16, 16, 32, 24), Spacing = 14 };
        var title = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
        var back = new Button { Style = StyleFor("Tool"), Content = new FontIcon { Glyph = "\uE72B", FontSize = 14 } };
        Describe(back, Strings.Back);
        back.Click += (_, _) => ShowList();
        title.Children.Add(back);
        title.Children.Add(new TextBlock
        {
            Text = delete ? Strings.DeleteHost : original == null ? Strings.AddHost : Strings.EditHost,
            FontSize = 20, FontWeight = FontWeights.SemiBold, VerticalAlignment = VerticalAlignment.Center
        });
        page.Children.Add(title);
        var fields = new StackPanel { Spacing = 12, Margin = new Thickness(36, 0, 0, 0) };
        page.Children.Add(fields);
        var name = HostField(Strings.HostName, original?.Name ?? "");
        var group = HostField(Strings.HostGroup, original?.Group ?? "");
        var user = HostField(Strings.UserName, original?.User ?? "", true);
        var address = HostField(Strings.Address, original?.Address ?? "", true);
        var port = HostField(Strings.Port, (original?.Port ?? 22).ToString());
        ComboBox? multiplexer = null;
        TransportFields? transport = null;
        Border? mux = null;
        Action<System.Text.Json.Nodes.JsonObject>? login = null;
        Action? refreshJumps = null;
        if (delete)
        {
            fields.Children.Add(new TextBlock { Text = original!.Label, FontWeight = FontWeights.SemiBold, TextWrapping = TextWrapping.Wrap });
            fields.Children.Add(new TextBlock { Text = original.Target, TextWrapping = TextWrapping.Wrap });
            fields.Children.Add(new TextBlock { Text = Strings.CannotUndo });
        }
        else
        {
            var identity = Columns(3);
            identity.ColumnDefinitions[0].Width = new GridLength(54);
            identity.ColumnDefinitions[1].Width = new GridLength(2, GridUnitType.Star);
            Cell(identity, new Border
            {
                Style = StyleFor("GroupStyle"), Height = 54,
                Child = new ContentControl { Style = StyleFor("HostIcon"), Width = 28, Height = 28 }
            }, 0);
            Cell(identity, name, 1);
            Cell(identity, group, 2);
            fields.Children.Add(identity);
            transport = new TransportFields(fields, original);
            var endpoint = Columns(5);
            endpoint.ColumnDefinitions[1].Width = endpoint.ColumnDefinitions[3].Width = GridLength.Auto;
            endpoint.ColumnDefinitions[2].Width = new GridLength(2, GridUnitType.Star);
            endpoint.ColumnDefinitions[4].Width = new GridLength(84);
            TextBlock Separator(string text) => new()
            {
                Text = text, Style = StyleFor("Subtle"), VerticalAlignment = VerticalAlignment.Bottom,
                Margin = new Thickness(0, 0, 0, 8)
            };
            var at = Separator("@");
            var colon = Separator(":");
            Cell(endpoint, user, 0);
            Cell(endpoint, at, 1);
            Cell(endpoint, address, 2);
            Cell(endpoint, colon, 3);
            Cell(endpoint, port, 4);
            fields.Children.Add(endpoint);
            var credentials = new StackPanel { Spacing = 10 };
            fields.Children.Add(credentials);
            if (tmuxEnabled)
            {
                var option = Columns(2);
                option.Style = StyleFor("SettingStyle");
                option.MinHeight = 48;
                option.ColumnDefinitions[1].Width = GridLength.Auto;
                option.RowDefinitions.Add(new RowDefinition());
                Cell(option, new TextBlock
                {
                    Text = Strings.Multiplexer, TextWrapping = TextWrapping.Wrap, VerticalAlignment = VerticalAlignment.Center
                }, 0);
                multiplexer = new ComboBox { VerticalAlignment = VerticalAlignment.Center };
                multiplexer.Items.Add(Strings.NoMux);
                multiplexer.Items.Add("tmux");
                multiplexer.SelectedIndex = original?.Tmux == true ? 1 : 0;
                AutomationProperties.SetName(multiplexer, Strings.Multiplexer);
                Cell(option, multiplexer, 1);
                mux = new Border { Style = StyleFor("GroupStyle"), Child = option };
                fields.Children.Add(mux);
            }
            void LayoutFields()
            {
                bool small = page.ActualWidth < 548;
                bool single = !transport.Telnet && small;
                fields.Margin = new Thickness(small ? 0 : 36, 0, 0, 0);
                if (single && endpoint.RowDefinitions.Count == 1)
                    endpoint.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
                Grid.SetColumnSpan(user, small ? 5 : 1);
                at.Visibility = small || transport.Telnet ? Visibility.Collapsed : Visibility.Visible;
                Grid.SetColumn(address, small || transport.Telnet ? 0 : 2);
                Grid.SetColumnSpan(address, small || transport.Telnet ? 3 : 1);
                int row = single ? 1 : 0;
                Grid.SetRow(address, row);
                Grid.SetRow(colon, row);
                Grid.SetRow(port, row);
            }
            page.SizeChanged += (_, _) => LayoutFields();
            var editor = EditLogin(page, credentials, fields, original, multiplexer, transport, address);
            login = editor.Apply;
            refreshJumps = editor.Refresh;
            transport.Bind(fields, user, port, credentials, mux, editor.Startup, editor.Jump, LayoutFields);
        }
        var issue = new StackPanel { Spacing = 8, Visibility = Visibility.Collapsed };
        fields.Children.Add(issue);
        var actions = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, Spacing = 8 };
        fields.Children.Add(actions);
        var connect = new Button { Content = Strings.SaveConnect, Style = StyleFor("AccentButtonStyle") };
        var save = new Button { Content = delete ? Strings.Delete : Strings.Save };
        var cancel = new Button { Content = Strings.Cancel };
        if (!delete) actions.Children.Add(connect);
        actions.Children.Add(save);
        actions.Children.Add(cancel);
        editorFocus = delete ? cancel : name;
        connect.Click += (_, _) => Submit(true);
        save.Click += (_, _) => Submit(false);
        cancel.Click += (_, _) => ShowList();

        void Warning(string code)
        {
            issue.Children.Clear();
            issue.Visibility = Visibility.Visible;
            if (code is "missing" or "conflict" or "read" or "write")
            {
                if (code is "missing" or "conflict") connect.IsEnabled = save.IsEnabled = false;
                issue.Children.Add(Bar(Strings.HostError(code), false, (Strings.Refresh, Refresh)));
            }
            else issue.Children.Add(Bar(code is "networkMissing" or "networkRead" or "CONTROL_CHANGED" ? Strings.NetworkError(code) : Strings.HostError(code), false));
            issue.StartBringIntoView();
        }

        void Refresh()
        {
            if (hostWrite) return;
            ReadHosts(error =>
            {
                if (editPage != page || hostWrite) return;
                if (error != "" && error != "unsupported") { Warning(error); return; }
                refreshJumps?.Invoke();
                if (original == null)
                {
                    connect.IsEnabled = save.IsEnabled = true;
                    issue.Visibility = Visibility.Collapsed;
                    return;
                }
                var latest = savedHosts?.Find(h => h.Id == original.Id);
                if (latest == null) { Warning(error == "unsupported" ? error : "missing"); return; }
                if (delete) { EditHost(latest, true); return; }
                // Never silently rebase an edit onto a different record, even with the same name.
                connect.IsEnabled = save.IsEnabled = false;
                issue.Children.Clear();
                issue.Children.Add(new TextBlock { Text = Strings.Latest, FontWeight = FontWeights.SemiBold });
                issue.Children.Add(new TextBlock { Text = $"{latest.Label}  {latest.Group}\n{latest.Target}", TextWrapping = TextWrapping.Wrap });
                issue.Children.Add(new TextBlock { Text = (latest.Telnet ? "Telnet" :
                    (latest.Protocol == "mosh" ? "mosh" : "SSH") + "  ·  " + Strings.AuthName(latest.Auth)) +
                    (latest.Jump == null ? "" : " · " + Strings.Via(latest.Jump.Target)) +
                    (latest.Startup == "" ? "" : "\n" + latest.Startup), TextWrapping = TextWrapping.Wrap });
                if (tmuxEnabled && !latest.Telnet) issue.Children.Add(new TextBlock { Text = Strings.Multiplexer + "  " + (latest.Tmux ? "tmux" : Strings.NoMux) });
                var choices = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
                var load = new Button { Content = Strings.LoadSaved };
                var keep = new Button { Content = Strings.KeepDraft };
                load.Click += (_, _) => EditHost(latest);
                keep.Click += (_, _) =>
                {
                    original = latest;
                    issue.Visibility = Visibility.Collapsed;
                    connect.IsEnabled = save.IsEnabled = true;
                };
                choices.Children.Add(load);
                choices.Children.Add(keep);
                issue.Children.Add(choices);
            });
        }

        void Submit(bool andConnect)
        {
            if (hostWrite || !browsing || modal || editPage != page) return;
            System.Text.Json.Nodes.JsonObject args;
            if (delete) args = original!.Reference();
            else if (RemoteHost.Draft(original, name.Text, group.Text, user.Text, address.Text, port.Text, out args,
                transport!.Telnet ? false : multiplexer?.SelectedIndex switch { 0 => false, 1 => true, _ => null }, transport.Telnet) is { } invalid)
            {
                Warning(invalid);
                (invalid == "user" ? user : invalid == "address" ? address : port).Focus(FocusState.Programmatic);
                return;
            }

            if (!delete)
            {
                transport!.Apply(args);
                login!(args);
            }

            void Complete(JsonElement result)
            {
                hostWrite = false;
                HostEditor.IsEnabled = true;
                if (!result.Ok())
                {
                    Warning(result.Str("code"));
                    return;
                }
                var saved = delete ? null : RemoteHost.Read(result.Field("data"));
                // Keep the last confirmed list useful even if the following read fails.
                if (savedHosts != null)
                {
                    if (delete) savedHosts.RemoveAll(h => h.Id == original!.Id);
                    else if (saved != null)
                    {
                        int index = savedHosts.FindIndex(h => h.Id == saved.Id);
                        if (index < 0) savedHosts.Add(saved);
                        else savedHosts[index] = saved;
                    }
                    UpdateHostTargets();
                }
                HostSearch.Text = "";
                ShowList();
                ReadHosts();
                if (!andConnect) return;
                if (saved == null || (original != null && saved.Id != original.Id))
                {
                    ShowError("ssh", Strings.HostError("conflict"));
                    return;
                }
                if (host.Phase == ClosePhase.Ready) Open(target: saved);
                else ShowError("ssh", Strings.HostError("busy"));
            }
            ++hostRead;
            hostWrite = true;
            HostEditor.IsEnabled = false;
            if (!host.Send(delete ? "deleteHost" : "saveHost", args: args, complete: Complete))
            {
                hostWrite = false;
                HostEditor.IsEnabled = true;
                Warning("busy");
            }
        }

        HostList.IsEnabled = false;
        HostList.Visibility = Visibility.Collapsed;
        HostEditor.Visibility = Visibility.Visible;
        editPage = page;
        HostEditor.Content = new Grid { Children = { page } };
        HostEditor.ChangeView(null, 0, null, true);
        Root.UpdateLayout();
        EnterPage(HostEditor);
        FocusHosts();
    }
}
