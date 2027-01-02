// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json.Nodes;
using System.Text.Json;
using Microsoft.UI.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Windows.System;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private Control? editorFocus;
    private PasswordBox? hostPassword;
    private StackPanel? editPage;
    // Imports and deletion share the host editor surface, but not its navigation.
    private bool hostForm;
    private (SessionRow Row, ulong Attempt)? editingSession;

    internal void EditFailedHost(SessionRow row, ulong attempt)
    {
        bool Current() => Alive(row) && current == row && row.Remote is { Stage: "disconnected", Command: 0 } login &&
            login.Attempt == attempt && !login.Target.Config && host.Phase == ClosePhase.Ready && !modal;
        if (!Current() || offTerminal || hostWrite) return;
        string id = row.Remote!.Target.Id;
        ShowHosts();
        if (!browsing || editingHost) return;
        ReadHosts(error =>
        {
            if (!Current() || !browsing || editingHost) return;
            var target = savedHosts?.Find(h => h.Id == id);
            if (error.Length != 0 || target == null)
            {
                ShowHostIssue(Strings.HostError(error.Length > 0 ? error : "missing"));
                return;
            }
            editingSession = (row, attempt);
            EditHost(target);
        });
    }

    private void ReturnToSession((SessionRow Row, ulong Attempt)? origin, RemoteHost? saved = null)
    {
        if (origin is not { } source || !Alive(source.Row) || source.Row.Remote is not { } login ||
            login.Attempt != source.Attempt || login.Command != 0 || login.Stage != "disconnected") return;
        if (saved != null)
        {
            login.Edited(saved);
            source.Row.RefreshState();
        }
        Switch(source.Row);
    }

    private void ClearHostPassword()
    {
        if (hostPassword != null) hostPassword.Password = "";
        hostPassword = null;
        reloadHostKeys = null;
    }

    private void ShowList()
    {
        if (hostWrite) return;
        if (networksVisible) CloseNetworkPage();
        bool returning = hostForm;
        editingSession = null;
        hostForm = false;
        cancelKey = null;
        ClearHostPassword();
        editorFocus = null;
        reviewHost = null;
        editPage = null;
        HostEditor.Content = null;
        HostEditor.VerticalScrollBarVisibility = ScrollBarVisibility.Auto;
        HostEditor.Visibility = Visibility.Collapsed;
        // Collapsing the list already blocks input. Disabling it during a click
        // can leave the split button in its disabled visual state on return.
        HostList.Visibility = Visibility.Visible;
        if (!browsing) return;
        DrawCards();
        if (pendingRefresh) ConfigurationChanged();
        Root.UpdateLayout();
        FocusHosts();
        EnterPage(HostList, returning ? PageMotion.Back : PageMotion.Fade);
    }

    private static TextBox HostField(string label, string value, bool required = false)
    {
        var field = new TextBox
        {
            Header = FormLabel(required ? label + " *" : label),
            IsSpellCheckEnabled = false, IsTextPredictionEnabled = false, Text = value, MinWidth = 0
        };
        AutomationProperties.SetName(field, label);
        AutomationProperties.SetIsRequiredForForm(field, required);
        return field;
    }

    // Lists and buttons use Enter themselves, and a text of several lines needs it.
    private static void SubmitOnEnter(StackPanel form, Action submit) => form.KeyDown += (_, e) =>
    {
        if (e.Key != VirtualKey.Enter || e.OriginalSource is not (PasswordBox or TextBox { AcceptsReturn: false })) return;
        e.Handled = true;
        if (!e.KeyStatus.WasKeyDown) submit();
    };

    private void EditHost(RemoteHost? original, bool delete = false, JsonElement merged = default,
        string? editedPassword = null, bool promptPassword = false)
    {
        if (original?.Config == true || hostWrite || !browsing || modal || host.Closing) return;
        ClearHostPassword();
        reviewHost = null;
        var initial = merged.ValueKind == JsonValueKind.Object ? DraftFields(original, merged) : original;
        var (surface, fields, _) = FormPage(
            delete ? Strings.DeleteHost : original == null ? Strings.AddHost : Strings.EditHost, () => LeaveHost(false));
        var name = HostField(Strings.HostName, initial?.Name ?? "");
        var group = HostField(Strings.HostGroup, initial?.Group ?? "");
        var user = HostField(Strings.UserName, initial?.User ?? "", true);
        var address = HostField(Strings.Address, initial?.Address ?? "", true);
        var port = HostField(Strings.Port, merged.ValueKind == JsonValueKind.Object
            ? merged.Str("port") : (original?.Port ?? 22).ToString());
        ComboBox? multiplexer = null;
        TransportFields? transport = null;
        Action<System.Text.Json.Nodes.JsonObject>? login = null;
        Func<string?>? password = null;
        Func<string, Control?>? loginField = null;
        Control? warningFocus = null;
        var issue = new StackPanel { Spacing = 8, Visibility = Visibility.Collapsed };
        var userIssue = new StackPanel();
        Action? layoutEndpoint = null;
        // The fields that take back the warning about them, and what was wrong in the last one.
        var watched = new HashSet<Control>();
        string refused = "";
        Func<Control, string>? chosen = null;
        void ClearWarning()
        {
            issue.Visibility = Visibility.Collapsed;
            warningFocus = null;
            layoutEndpoint?.Invoke();
        }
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
            transport = new TransportFields(fields, initial);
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
            // A narrow form puts the address below the username and its error.
            Cell(endpoint, userIssue, 0, 1, 5);
            fields.Children.Add(endpoint);
            var credentials = new StackPanel { Spacing = 10 };
            fields.Children.Add(credentials);
            if (tmuxEnabled)
            {
                multiplexer = Choices(Strings.Multiplexer, Strings.NoMux, "tmux");
                multiplexer.SelectedIndex = initial?.Tmux == true ? 1 : 0;
                fields.Children.Add(multiplexer);
            }
            // Protocol and authentication choices can hide a whole group of fields.
            void ClearHiddenWarning()
            {
                // The network of a host is not used behind a jump host.
                if (warningFocus is { IsEnabled: false }) ClearWarning();
                for (FrameworkElement? item = warningFocus; item != null && item != fields; item = item.Parent as FrameworkElement)
                {
                    if (item.Visibility != Visibility.Collapsed) continue;
                    ClearWarning();
                    break;
                }
            }
            void LayoutFields()
            {
                bool small = surface.ActualWidth < NarrowFormWidth;
                bool single = !transport.Telnet && small;
                bool warning = issue.Parent == userIssue && issue.Visibility == Visibility.Visible;
                int rows = 1 + (warning ? 1 : 0) + (single ? 1 : 0);
                while (endpoint.RowDefinitions.Count < rows)
                    endpoint.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
                while (endpoint.RowDefinitions.Count > rows)
                    endpoint.RowDefinitions.RemoveAt(rows);
                Grid.SetColumnSpan(user, small ? 5 : 1);
                at.Visibility = small || transport.Telnet ? Visibility.Collapsed : Visibility.Visible;
                Grid.SetColumn(address, small || transport.Telnet ? 0 : 2);
                Grid.SetColumnSpan(address, small || transport.Telnet ? 3 : 1);
                int row = single ? rows - 1 : 0;
                Grid.SetRow(address, row);
                Grid.SetRow(colon, row);
                Grid.SetRow(port, row);
            }
            layoutEndpoint = LayoutFields;
            surface.SizeChanged += (_, _) => LayoutFields();
            var editor = EditLogin(fields, credentials, original, initial, multiplexer, transport, address,
                editedPassword, ClearHiddenWarning);
            login = editor.Apply;
            loginField = editor.InvalidField;
            chosen = editor.Chosen;
            password = editor.Password;
            // The saved password does not follow the host to another address.
            void CheckRoute() => editor.Route(original != null && user.Text.Trim() == original.User &&
                address.Text.Trim() == original.Address && port.Text.Trim() == original.Port.ToString());
            foreach (var field in new[] { user, address, port }) field.TextChanged += (_, _) => CheckRoute();
            CheckRoute();
            reviewHost = (latest, cancel) =>
            {
                var values = new JsonObject
                {
                    ["name"] = name.Text, ["group"] = group.Text, ["address"] = address.Text,
                    ["user"] = user.Text, ["port"] = port.Text, ["tmux"] = multiplexer?.SelectedIndex == 1,
                    ["passwordEdited"] = editor.Password() != null
                };
                transport.Apply(values, snapshot: true);
                string? keyName = editor.Snapshot(values, latest?.KeyId);
                return ReviewHost(original, values, latest, cancel, keyName);
            };
            transport.Bind(fields, user, port, credentials, multiplexer, editor.Startup, editor.Jump, () =>
            {
                ClearHiddenWarning();
                LayoutFields();
            });
        }
        fields.Children.Add(issue);
        var connect = new Button { Content = Strings.SaveConnect, Style = StyleFor("AccentButtonStyle") };
        var save = new Button { Content = delete ? Strings.Delete : Strings.Save };
        var cancel = new Button { Content = Strings.Cancel };
        var actions = delete ? FormActions(save, cancel) : FormActions(null, connect, save, cancel);
        Control initialFocus = delete ? cancel : name;
        connect.Click += (_, _) => Submit(true);
        if (!delete) SubmitOnEnter(fields, () => { if (connect.IsEnabled) Submit(true); });
        save.Click += (_, _) => Submit(false);
        cancel.Click += (_, _) => LeaveHost(true);
        if (promptPassword)
        {
            issue.Visibility = Visibility.Visible;
            issue.Children.Add(Bar(Strings.RoutePassword, false));
            if (hostPassword is { } secret) Watch(secret);
        }

        // A text box can request a caret scroll even after focus has moved to
        // the error. Keep the focused field and its message together in either case.
        fields.BringIntoViewRequested += (_, args) =>
        {
            if (warningFocus == null || warningFocus.FocusState == FocusState.Unfocused ||
                issue.Visibility != Visibility.Visible || issue.ActualHeight == 0) return;
            if (args.TargetElement != warningFocus && args.TargetElement is not
                (TextBox { FocusState: FocusState.Unfocused } or PasswordBox { FocusState: FocusState.Unfocused })) return;
            double y = issue.TransformToVisual(fields).TransformPoint(default).Y;
            double top = Math.Min(y, warningFocus.TransformToVisual(fields).TransformPoint(default).Y);
            args.TargetElement = fields;
            args.TargetRect = new Windows.Foundation.Rect(0, top, fields.ActualWidth, y + issue.ActualHeight - top);
            args.AnimationDesired = false;
        };

        string Value(Control field) => field switch
        {
            TextBox text => text.Text,
            PasswordBox secret => secret.Password,
            _ => chosen?.Invoke(field) ?? ""
        };

        // A warning goes once its field has another value or is out of sight. Another field says
        // nothing about it, and neither does a list that is filled again.
        void Watch(Control field)
        {
            warningFocus = field;
            refused = Value(field);
            if (!watched.Add(field)) return;
            void Changed()
            {
                if (warningFocus == field && Value(field) != refused) ClearWarning();
            }
            if (field is TextBox text) text.TextChanged += (_, _) => Changed();
            else if (field is PasswordBox secret) secret.PasswordChanged += (_, _) => Changed();
            else if (field is ComboBox choice) choice.SelectionChanged += (_, _) => Changed();
        }

        void Warning(string code)
        {
            if (editPage != fields) return;
            Control? field = code switch
            {
                "user" => user,
                "address" => address,
                "port" => port,
                "forwardPorts" => transport?.Forwards,
                _ => loginField?.Invoke(code)
            };
            // A field can share a grid row with other controls.
            ((StackPanel)issue.Parent).Children.Remove(issue);
            FrameworkElement? row = field?.Parent is Grid grid ? grid : field;
            if (field == user) userIssue.Children.Add(issue);
            else if (row?.Parent is StackPanel stack)
                stack.Children.Insert(stack.Children.IndexOf(row) + 1, issue);
            else fields.Children.Add(issue);
            issue.Children.Clear();
            issue.Visibility = Visibility.Visible;
            Grid message;
            if (code is "missing" or "conflict" or "read" or "write")
            {
                if (code is "missing" or "conflict") connect.IsEnabled = save.IsEnabled = false;
                message = Bar(Strings.HostError(code), false, (Strings.Refresh, Refresh));
            }
            else message = Bar(code is "networkMissing" or "networkRead" or "CONTROL_CHANGED"
                ? Strings.NetworkError(code) : Strings.HostError(code), false);
            issue.Children.Add(message);
            warningFocus = field ?? message.Children.OfType<Button>().FirstOrDefault();
            if (field != null) Watch(field);
            layoutEndpoint?.Invoke();
            Root.UpdateLayout();
            warningFocus?.Focus(FocusState.Programmatic);
            ((FrameworkElement?)field ?? issue).StartBringIntoView(new BringIntoViewOptions
            {
                AnimationDesired = false, VerticalAlignmentRatio = 0.5
            });
        }

        void Keep(RemoteHost? latest)
        {
            if (editPage != fields || reviewHost == null) return;
            var review = reviewHost(latest, false);
            if (review.Field("merged") is not { ValueKind: JsonValueKind.Object } values) { Warning("read"); return; }
            EditHost(latest, merged: values, editedPassword: review.Flag("resetPassword") ? null : password!(),
                promptPassword: review.Flag("promptPassword"));
        }

        void Refresh()
        {
            if (hostWrite) return;
            ReadHosts(error =>
            {
                if (editPage != fields || hostWrite) return;
                if (error != "" && error != "unsupported") { Warning(error); return; }
                // Review against the jump that was selected before the read.
                if (original == null) { Keep(null); return; }
                var latest = savedHosts?.Find(h => h.Id == original.Id);
                if (latest == null && (error != "" || delete)) { Warning(error != "" ? error : "missing"); return; }
                if (delete) { EditHost(latest, true); return; }
                connect.IsEnabled = save.IsEnabled = false;
                warningFocus = null;
                issue.Children.Clear();
                var choices = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
                if (latest != null)
                {
                    var review = reviewHost!(latest, false);
                    issue.Children.Add(new TextBlock { Text = Strings.Latest, FontWeight = FontWeights.SemiBold });
                    var summary = new TextBlock { Text = review.Str("summary"), TextWrapping = TextWrapping.Wrap };
                    issue.Children.Add(summary);
                    if (latest.NetworkId != "" && !networkEntries.ContainsKey(latest.NetworkId))
                        ReadNetworks(ok =>
                        {
                            if (ok && editPage == fields && reviewHost != null && summary.Parent == issue)
                                summary.Text = reviewHost(latest, false).Str("summary");
                        });
                    var load = new Button { Content = Strings.LoadSaved };
                    load.Click += (_, _) => { if (editPage == fields) EditHost(latest); };
                    choices.Children.Add(load);
                }
                else issue.Children.Add(new TextBlock { Text = Strings.DeletedHost, TextWrapping = TextWrapping.Wrap });
                var keep = new Button { Content = latest == null ? Strings.ImportAction("add") : Strings.KeepDraft };
                keep.Click += (_, _) => Keep(latest);
                choices.Children.Add(keep);
                issue.Children.Add(choices);
                Root.UpdateLayout();
                issue.StartBringIntoView(new BringIntoViewOptions { AnimationDesired = false, VerticalAlignmentRatio = 0.5 });
            });
        }

        void Submit(bool andConnect)
        {
            if (hostWrite || !browsing || modal || editPage != fields) return;
            System.Text.Json.Nodes.JsonObject args;
            if (delete) args = original!.Reference();
            else if (RemoteHost.Draft(original, name.Text, group.Text, user.Text, address.Text, port.Text, out args,
                transport!.Telnet ? false : multiplexer?.SelectedIndex switch { 0 => false, 1 => true, _ => null }, transport.Telnet) is { } invalid)
            {
                Warning(invalid);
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
                var origin = editingSession;
                if (!andConnect && origin == null && original == null && saved != null)
                {
                    ShowSavedHost(saved.Id);
                    return;
                }
                ShowList();
                ReadHosts();
                if (!andConnect) { ReturnToSession(origin, saved); return; }
                if (saved == null || (original != null && saved.Id != original.Id))
                {
                    Report("hosts", "conflict", attached: browsing && !editingHost, inPlace: ShowHostIssue);
                    return;
                }
                if (host.Phase == ClosePhase.Ready) Open(target: saved);
            }
            ++hostRead;
            hostWrite = true;
            HostEditor.IsEnabled = false;
            if (!(delete ? host.Send("deleteHost", args: args, complete: Complete) : host.SaveHost(args, password!(), Complete)))
            {
                hostWrite = false;
                HostEditor.IsEnabled = true;
                Warning("busy");
            }
        }

        bool entering = !delete && HostList.Visibility == Visibility.Visible;
        hostForm = !delete;
        ShowEditor(surface, fields, initialFocus, new StackPanel { Children = { actions } },
            entering ? PageMotion.Forward : delete ? PageMotion.Fade : PageMotion.None);
        if (promptPassword) issue.StartBringIntoView();
    }
}
