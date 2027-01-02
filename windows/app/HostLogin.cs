// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private Action? cancelKey, reloadHostKeys;
    private sealed record KeyChoice(string Id, string Name, string Algorithm, string Fingerprint, string PublicKey)
    {
        internal JsonObject Reference() => new() { ["id"] = Id, ["name"] = Name, ["fingerprint"] = Fingerprint };

        internal static KeyChoice Read(JsonElement row) => new(row.Str("id"), row.Str("name"),
            row.Str("algorithm"), row.Str("fingerprint"), row.Str("publicKey"));
    }

    private static ComboBox Choices(string label, params string[] options)
    {
        var field = new ComboBox { Header = FormLabel(label), HorizontalAlignment = HorizontalAlignment.Stretch, MinWidth = 0 };
        AutomationProperties.SetName(field, label);
        foreach (string option in options) field.Items.Add(option);
        if (options.Length != 0) field.SelectedIndex = 0;
        return field;
    }

    private (Action<JsonObject> Apply, Func<string?> Password, Action<bool> Route,
        Func<JsonObject, string?, string?> Snapshot, TextBox Startup,
        ComboBox Jump, Func<string, Control?> InvalidField, Func<Control, string> Chosen) EditLogin(StackPanel page, StackPanel credentials,
        RemoteHost? original, RemoteHost? initial, ComboBox? multiplexer, TransportFields transport, TextBox address,
        string? editedPassword, Action clearHiddenWarning)
    {
        string[] modes = ["password", "key", "agent"];
        var auth = Choices(Strings.Authentication, modes.Select(Strings.AuthName).ToArray());
        auth.SelectedIndex = Array.IndexOf(modes, initial?.Auth is null or "none" ? "password" : initial.Auth);
        credentials.Children.Add(auth);
        // The saved password is never shown. An empty field leaves it alone.
        var secret = Columns(2);
        secret.ColumnDefinitions[1].Width = GridLength.Auto;
        var password = FormPassword(Strings.Password);
        password.MinWidth = 0;
        var clear = new Button { Content = Strings.ClearKey, VerticalAlignment = VerticalAlignment.Bottom };
        Describe(clear, Strings.ClearPassword);
        hostPassword = password;
        Cell(secret, password, 0);
        Cell(secret, clear, 1);
        credentials.Children.Add(secret);
        bool sameEndpoint = true, cleared = editedPassword == "";
        if (editedPassword != null) password.Password = editedPassword;
        string selectedId = initial?.JumpId ?? "", networkId = initial?.NetworkId ?? "";
        void UpdatePassword()
        {
            // A jump host has a network of its own.
            bool saved = original is { PasswordSaved: true } && !cleared && sameEndpoint && selectedId == original.JumpId &&
                (selectedId != "" || networkId == original.NetworkId);
            password.PlaceholderText = saved ? Strings.PasswordSaved : Strings.PasswordOnConnect;
            clear.Visibility = saved ? Visibility.Visible : Visibility.Collapsed;
            secret.ColumnSpacing = saved ? 8 : 0;
        }
        clear.Click += (_, _) =>
        {
            cleared = true;
            password.Password = "";
            UpdatePassword();
            password.Focus(FocusState.Programmatic);
        };
        UpdatePassword();
        var keys = new StackPanel { Spacing = 6 };
        credentials.Children.Add(keys);
        var row = Columns(2);
        row.ColumnDefinitions[1].Width = GridLength.Auto;
        var list = Choices(Strings.PrivateKey);
        var add = new Button { Content = Strings.AddKey, VerticalAlignment = VerticalAlignment.Bottom };
        Cell(row, list, 0);
        Cell(row, add, 1);
        keys.Children.Add(row);
        var summary = new TextBlock { Style = StyleFor("Subtle"), TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true };
        keys.Children.Add(summary);
        var copy = new Button { Content = Strings.CopyPublicKey, Visibility = Visibility.Collapsed };
        var remove = new Button { Content = Strings.DeleteKey, Visibility = Visibility.Collapsed };
        var tools = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
        tools.Children.Add(copy);
        tools.Children.Add(remove);
        keys.Children.Add(tools);
        var errors = new StackPanel();
        keys.Children.Add(errors);

        var available = new List<KeyChoice>();
        string keyId = initial?.KeyId ?? "";
        int version = 0;
        KeyChoice? Selected() => list.SelectedIndex >= 0 && list.SelectedIndex < available.Count
            ? available[list.SelectedIndex] : null;
        list.SelectionChanged += (_, _) =>
        {
            var key = Selected();
            errors.Children.Clear();
            if (key != null) keyId = key.Id;
            remove.Visibility = key != null ? Visibility.Visible : Visibility.Collapsed;
            summary.Text = key == null ? "" : $"{key.Algorithm}  {key.Fingerprint}";
            copy.Visibility = key?.PublicKey.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
        };
        copy.Click += (_, _) =>
        {
            if (Selected() is not { } key) return;
            errors.Children.Clear();
            var args = key.Reference();
            args["window"] = (ulong)hwnd;
            void Complete(JsonElement result)
            {
                if (page != editPage || Selected() != key || result.Ok()) return;
                string code = result.Str("code");
                errors.Children.Add(Bar(code == "clipboard" ? Strings.Notice("copy", code) : Strings.HostError(code), false));
            }
            host.Send("copyPublicKey", args: args, complete: Complete);
        };
        remove.Click += (_, _) =>
        {
            if (Selected() is { } key) Delete(key, null);
        };
        void Delete(KeyChoice key, string? reviewed)
        {
            if (hostWrite || host.Closing || page != editPage || Selected() != key || cancelKey != null) return;
            int ticket = ++version;
            errors.Children.Clear();
            var args = key.Reference();
            if (reviewed != null)
            {
                args["confirm"] = true;
                args["usersRevision"] = reviewed;
            }
            void Complete(JsonElement result)
            {
                hostWrite = false;
                HostEditor.IsEnabled = true;
                if (page != editPage || ticket != version || Selected() != key) return;
                var data = result.Field("data");
                if (!result.Ok() || data.Field("users") is not { ValueKind: JsonValueKind.Array } users)
                {
                    string code = result.Str("code");
                    errors.Children.Add(Bar(Strings.HostError(code == "" ? "busy" : code), false, (Strings.Refresh, LoadKeys)));
                }
                else if (reviewed != null && data.Flag("deleted"))
                {
                    keyId = "";
                    list.SelectedIndex = -1;
                    available.Remove(key);
                    list.Items.Remove(key.Name);
                    LoadKeys();
                }
                else if (!data.Flag("deleted") && data.Str("usersRevision") is { Length: > 0 } revision)
                {
                    void Dismiss()
                    {
                        if (ticket != version) return;
                        ++version;
                        errors.Children.Clear();
                        remove.Focus(FocusState.Programmatic);
                    }
                    errors.Children.Add(KeyRemovalPrompt(key.Name, users, reviewed != null && reviewed != revision,
                        Dismiss, () => { if (ticket == version) Delete(key, revision); }));
                }
                else errors.Children.Add(Bar(Strings.HostError("write"), false));
                if (errors.Children.Count > 0) errors.StartBringIntoView();
            }
            hostWrite = true;
            HostEditor.IsEnabled = false;
            if (!host.Send("deleteKey", args: args, complete: Complete)) Complete(default);
        }
        void LoadKeys()
        {
            int ticket = ++version;
            errors.Children.Clear();
            void Complete(JsonElement result)
            {
                if (page != editPage || ticket != version) return;
                if (!result.Ok() || result.Field("data").Field("keys") is not { ValueKind: JsonValueKind.Array } items)
                {
                    errors.Children.Add(Bar(Strings.HostError("keyRead"), false, (Strings.Refresh, LoadKeys)));
                    return;
                }
                list.Items.Clear();
                available.Clear();
                foreach (var item in items.EnumerateArray())
                {
                    var key = KeyChoice.Read(item);
                    available.Add(key);
                    list.Items.Add(key.Name);
                }
                list.SelectedIndex = available.FindIndex(k => k.Id == keyId);
                list.PlaceholderText = keyId == "" ? Strings.SelectKey : Strings.KeyMissing;
            }
            if (!host.Send("keys", complete: Complete)) Complete(default);
        }
        add.Click += (_, _) => AddKey(page, add, list, saved =>
        {
            ++version;
            errors.Children.Clear();
            available.Add(saved);
            list.Items.Add(saved.Name);
            list.SelectedIndex = available.Count - 1;
            LoadKeys();
        });
        void UpdateAuth()
        {
            secret.Visibility = auth.SelectedIndex == 0 ? Visibility.Visible : Visibility.Collapsed;
            keys.Visibility = auth.SelectedIndex == 1 ? Visibility.Visible : Visibility.Collapsed;
            clearHiddenWarning();
            if (auth.SelectedIndex == 1) LoadKeys();
        }
        // The picker owns its list. Re-read it without replacing the editor or its draft.
        reloadHostKeys = () => { if (page == editPage && auth.SelectedIndex == 1) LoadKeys(); };
        auth.SelectionChanged += (_, _) => UpdateAuth();
        UpdateAuth();

        var choices = new List<RemoteHost>();
        var jump = Choices(Strings.JumpHost);
        jump.Items.Add(Strings.NoMux);
        if (savedHosts != null)
            foreach (var h in savedHosts.Where(h => h.Id != original?.Id && !h.Telnet))
            {
                choices.Add(h);
                jump.Items.Add(h.Name == "" ? h.Target : $"{h.Name}  ·  {h.Target}");
            }
        int jumpIndex = choices.FindIndex(h => h.Id == selectedId);
        jump.SelectedIndex = selectedId == "" ? 0 : jumpIndex < 0 ? -1 : jumpIndex + 1;
        jump.PlaceholderText = Strings.JumpMissing;
        page.Children.Add(jump);
        var network = NetworkSelector(page, networkId, address, jump,
            () => jump.SelectedIndex > 0 && jump.SelectedIndex <= choices.Count ? choices[jump.SelectedIndex - 1] : null,
            id =>
            {
                networkId = id;
                UpdatePassword();
            });
        var startup = HostField(Strings.Startup, initial?.Startup ?? "");

        if (multiplexer != null)
        {
            void UpdateCommand() => startup.IsEnabled = multiplexer.SelectedIndex == 0;
            multiplexer.SelectionChanged += (_, _) => UpdateCommand();
            UpdateCommand();
        }
        string? Snapshot(JsonObject values, string? latestKey)
        {
            // Hidden SSH controls keep their values during a switch to Telnet.
            values["auth"] = auth.SelectedIndex >= 0 ? modes[auth.SelectedIndex] : "";
            values["keyId"] = keyId;
            values["startupCommand"] = startup.Text;
            values["networkId"] = networkId;
            values["jumpHostId"] = selectedId;
            values["passwordCleared"] = cleared && password.Password.Length == 0;
            if (selectedId != "")
            {
                values["jump"] = JumpValues(choices.Find(h => h.Id == selectedId));
                values["refreshedJump"] = JumpValues(savedHosts?.Find(h => h.Id == selectedId));
            }
            return available.Find(k => k.Id == latestKey)?.Name;
        }
        void Apply(JsonObject args)
        {
            if (!transport.Telnet)
            {
                args["auth"] = auth.SelectedIndex >= 0 ? modes[auth.SelectedIndex] : "";
                args["keyId"] = keyId;
                args["startupCommand"] = startup.Text;
            }
            args["networkId"] = networkId;
            if (jump.SelectedIndex > 0)
            {
                var selected = choices[jump.SelectedIndex - 1];
                args["jumpHostId"] = selected.Id;
                args["jumpRevision"] = selected.Revision;
            }
            else args["jumpHostId"] = jump.SelectedIndex == 0 ? "" : selectedId;
        }
        jump.SelectionChanged += (_, _) =>
        {
            if (jump.SelectedIndex < 0) return;
            selectedId = jump.SelectedIndex == 0 ? "" : choices[jump.SelectedIndex - 1].Id;
            UpdatePassword();
            clearHiddenWarning();
        };
        string? Password()
        {
            if (transport.Telnet || auth.SelectedIndex != 0) return null;
            return password.Password.Length > 0 ? password.Password : cleared ? "" : null;
        }
        void Route(bool same)
        {
            sameEndpoint = same;
            UpdatePassword();
        }
        Control? InvalidField(string code) => code switch
        {
            "selectKey" or "keyMissing" => list,
            "jumpMissing" or "jumpCycle" or "jumpChain" or "jumpUnsupported" or "jumpKeyMissing" => jump,
            "networkMissing" or "CONTROL_CHANGED" => network.IsEnabled ? network : jump,
            _ => null
        };
        // Lists are filled again without another choice.
        string Chosen(Control field) => field == list ? keyId : field == jump ? selectedId : networkId;
        return (Apply, Password, Route, Snapshot, startup, jump, InvalidField, Chosen);
    }

    private static Border KeyRemovalPrompt(string name, JsonElement users, bool changed, Action cancel, Action confirm)
    {
        var body = new StackPanel { Spacing = 8 };
        body.Children.Add(new TextBlock
        {
            Text = Strings.DeleteKeyConfirm(name), Style = StyleFor("BodyStrongTextBlockStyle"),
            TextWrapping = TextWrapping.Wrap
        });
        if (changed) body.Children.Add(new TextBlock { Text = Strings.KeyUsersChanged, TextWrapping = TextWrapping.Wrap });
        if (users.GetArrayLength() > 0)
        {
            body.Children.Add(new TextBlock { Text = Strings.KeyInUse(users.GetArrayLength()), TextWrapping = TextWrapping.Wrap });
            var rows = new StackPanel { Spacing = 4 };
            foreach (var item in users.EnumerateArray())
            {
                var target = RemoteHost.Endpoint(item.Str("user"), item.Str("address"), item.Int("port"), false);
                string label = item.Str("name");
                rows.Children.Add(new TextBlock { Text = label == "" ? target : $"{label}  ·  {target}",
                    TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true });
            }
            body.Children.Add(new ScrollViewer { Content = rows, MaxHeight = 160 });
        }
        body.Children.Add(new TextBlock { Text = Strings.CannotUndo, TextWrapping = TextWrapping.Wrap });
        var back = new Button { Content = Strings.Cancel };
        var delete = new Button { Content = Strings.Delete, Style = StyleFor("DestructiveButton") };
        back.Loaded += (_, _) => back.Focus(FocusState.Keyboard);
        back.Click += (_, _) => cancel();
        delete.Click += (_, _) => confirm();
        body.Children.Add(new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8, Children = { back, delete } });
        return new Border { Style = StyleFor("GroupStyle"), Padding = new Thickness(12), Child = body };
    }

    private void AddKey(StackPanel page, Button add, ComboBox list, Action<KeyChoice> saved)
    {
        if (page != editPage || hostWrite || cancelKey != null || host.Closing) return;
        var draft = HostEditor.Content;
        var scroll = draft is Grid grid && grid.Children.Count > 0 && grid.Children[0] is ScrollViewer body ? body : HostEditor;
        var offset = scroll.VerticalOffset;
        var form = new StackPanel { MaxWidth = 580, Padding = new Thickness(24), Spacing = 12 };
        form.Children.Add(new TextBlock { Text = Strings.AddKey, FontSize = 20 });
        var name = HostField(Strings.HostName, "", true);
        form.Children.Add(name);
        var method = Choices(Strings.KeySource, Strings.FromFile, Strings.PasteKey, Strings.GenerateKey);
        form.Children.Add(method);
        var file = new Button { Content = Strings.ChooseKey };
        form.Children.Add(file);
        string path = "";
        var pem = HostField(Strings.PrivateKey, "", true);
        pem.AcceptsReturn = true;
        pem.TextWrapping = TextWrapping.Wrap;
        pem.MinHeight = 116;
        pem.MaxHeight = 200;
        form.Children.Add(pem);
        var algorithm = Choices(Strings.Algorithm, "Ed25519", "RSA 4096");
        form.Children.Add(algorithm);
        void UpdateMethod()
        {
            file.Visibility = method.SelectedIndex == 0 ? Visibility.Visible : Visibility.Collapsed;
            pem.Visibility = method.SelectedIndex == 1 ? Visibility.Visible : Visibility.Collapsed;
            algorithm.Visibility = method.SelectedIndex == 2 ? Visibility.Visible : Visibility.Collapsed;
        }
        method.SelectionChanged += (_, _) => UpdateMethod();
        UpdateMethod();
        var pass = FormPassword(Strings.Passphrase);
        form.Children.Add(pass);
        var remember = new CheckBox { Content = Strings.RememberPassphrase };
        form.Children.Add(remember);
        var errors = new StackPanel();
        form.Children.Add(errors);
        var actions = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8, HorizontalAlignment = HorizontalAlignment.Right };
        var save = new Button { Content = Strings.Save, Style = StyleFor("AccentButtonStyle") };
        var cancel = new Button { Content = Strings.Cancel };
        actions.Children.Add(save);
        actions.Children.Add(cancel);
        form.Children.Add(actions);

        // As in FormPage, stretch the scroll content first. Only the
        // inner form is width-limited and centered within the viewport.
        var surface = new Grid { Children = { form } };
        bool Active() => page == editPage && ReferenceEquals(HostEditor.Content, surface);
        void Error(string code)
        {
            errors.Children.Clear();
            errors.Children.Add(Bar(Strings.HostError(code), false));
            errors.StartBringIntoView();
        }
        void Back(KeyChoice? key = null)
        {
            if (!Active() || hostWrite) return;
            pass.Password = pem.Text = "";
            cancelKey = null;
            if (key != null) saved(key);
            HostEditor.Content = draft;
            editorFocus = key == null ? add : list;
            HostEditor.UpdateLayout();
            HostEditor.VerticalScrollBarVisibility = ScrollBarVisibility.Disabled;
            scroll.ChangeView(null, offset, null, true);
            FocusHosts();
        }
        file.Click += async (_, _) =>
        {
            file.IsEnabled = false;
            try
            {
                var picker = new Microsoft.Windows.Storage.Pickers.FileOpenPicker(AppWindow.Id);
                picker.FileTypeFilter.Add("*");
                var result = await AwaitFilePicker(picker.PickSingleFileAsync().AsTask());
                if (result == null || !Active() || hostWrite || host.Closing) return;
                path = result.Path;
                file.Content = System.IO.Path.GetFileName(path);
                if (name.Text.Length == 0) name.Text = System.IO.Path.GetFileNameWithoutExtension(path);
            }
            catch { if (Active()) Error("keyFile"); }
            finally { file.IsEnabled = true; }
        };
        cancel.Click += (_, _) => Back();
        save.Click += (_, _) => Save();
        SubmitOnEnter(form, Save);
        void Save()
        {
            if (!Active() || hostWrite || host.Closing) return;
            string source = method.SelectedIndex switch { 0 => "file", 1 => "import", _ => algorithm.SelectedIndex == 0 ? "ed25519" : "rsa4096" };
            if (source == "file" && path == "") { Error("keyFile"); return; }
            void Complete(JsonElement result)
            {
                hostWrite = false;
                HostEditor.IsEnabled = true;
                if (!Active()) return;
                if (!result.Ok()) { Error(result.Str("code")); return; }
                Back(KeyChoice.Read(result.Field("data")));
            }
            hostWrite = true;
            HostEditor.IsEnabled = false;
            if (!host.SaveKey(source, name.Text, source == "file" ? path : source == "import" ? pem.Text : "",
                pass.Password, remember.IsChecked == true, Complete))
            {
                hostWrite = false;
                HostEditor.IsEnabled = true;
                Error("busy");
            }
        }
        cancelKey = () => Back();
        HostEditor.VerticalScrollBarVisibility = ScrollBarVisibility.Auto;
        HostEditor.Content = surface;
        HostEditor.UpdateLayout();
        HostEditor.ChangeView(null, 0, null, true);
        editorFocus = name;
        FocusHosts();
    }
}
