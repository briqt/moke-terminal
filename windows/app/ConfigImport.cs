// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private sealed record KeyFile(string Name, string Path, string[] Hosts, string[] Names);

    private async void ImportFromFile()
    {
        if (hostWrite || editingHost || !browsing || modal || host.Closing) return;
        try
        {
            var picker = new Microsoft.Windows.Storage.Pickers.FileOpenPicker(AppWindow.Id);
            picker.FileTypeFilter.Add("*");
            var found = await picker.PickMultipleFilesAsync();
            if (found is { Count: > 0 }) ImportHosts(files: found.Select(f => f.Path).ToArray());
        }
        catch { Report("import", "file"); }
    }

    private void ShowEditor(FrameworkElement surface, StackPanel fields, Control focus)
    {
        HostList.IsEnabled = false;
        HostList.Visibility = Visibility.Collapsed;
        HostEditor.Visibility = Visibility.Visible;
        editPage = fields;
        editorFocus = focus;
        HostEditor.Content = surface;
        HostEditor.ChangeView(null, 0, null, true);
        Root.UpdateLayout();
        EnterPage(HostEditor);
        FocusHosts();
    }

    // The kernel makes the list and carries it out. The configuration itself is only read.
    private void ImportHosts(string? only = null, string[]? files = null)
    {
        if (hostWrite || editingHost || !browsing || modal || host.Closing) return;
        var (surface, fields, back) = FormPage(Strings.ImportTitle, ShowList);
        var errors = new StackPanel();
        var list = new StackPanel { Spacing = 12 };
        var keys = new CheckBox { Visibility = Visibility.Collapsed };
        var keyNote = new TextBlock { Text = Strings.ImportKeysNote, Style = StyleFor("Subtle"),
            Margin = new Thickness(28, 0, 0, 0), TextWrapping = TextWrapping.Wrap, Visibility = Visibility.Collapsed };
        var import = new Button { Style = StyleFor("AccentButtonStyle"), Content = Strings.Import, IsEnabled = false };
        var cancel = new Button { Content = Strings.Cancel };
        cancel.Click += (_, _) => ShowList();
        fields.Children.Add(new TextBlock { Text = Strings.ImportHint, Style = StyleFor("Subtle"), TextWrapping = TextWrapping.Wrap });
        fields.Children.Add(errors);
        fields.Children.Add(list);
        fields.Children.Add(new StackPanel { Children = { keys, keyNote } });
        fields.Children.Add(FormActions(null, import, cancel));

        ImportChoices? choices = null;
        (string Name, uint[] Rows)[] keyFiles = [];
        bool Active() => editPage == fields && !host.Closing;
        void Warning(string message)
        {
            errors.Children.Clear();
            if (message.Length == 0) return;
            errors.Children.Add(Bar(message, false));
            errors.StartBringIntoView();
        }
        void Busy(bool on)
        {
            hostWrite = on;
            HostEditor.IsEnabled = !on;
        }
        var refresh = new List<Action>();
        void Refresh()
        {
            foreach (var update in refresh) update();
            var taken = choices!.Taken.Select(r => r.Id).ToHashSet();
            import.Content = Strings.ImportCount(taken.Count);
            import.IsEnabled = taken.Count > 0;
            var used = keyFiles.Where(k => k.Rows.Any(taken.Contains)).Select(k => k.Name).ToList();
            keys.Content = new TextBlock { Text = Strings.ImportKeys(string.Join(Strings.Separator, used)), TextWrapping = TextWrapping.Wrap };
            keys.Visibility = keyNote.Visibility = used.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        }
        void Note(string text) => list.Children.Add(new TextBlock { Text = text, Style = StyleFor("Subtle"), TextWrapping = TextWrapping.Wrap });
        void Draw(JsonElement preview)
        {
            choices = choices?.On(preview) ?? new ImportChoices(preview, only);
            keyFiles = preview.Field("keys").EnumerateArray().Select(k =>
                (k.Str("name"), k.Field("rows").EnumerateArray().Select(r => r.GetUInt32()).ToArray())).ToArray();
            list.Children.Clear();
            refresh.Clear();
            foreach (var group in choices.Groups)
            {
                bool main = files == null && !group.System && group.Name == "config";
                string title = group.System ? Strings.SystemConfiguration : main || group.Name == "" ? Strings.Configuration : group.Name;
                var section = new StackPanel { Spacing = 4 };
                section.Children.Add(ImportHeading(title, main ? preview.Str("main") : "", group, choices, refresh, Refresh));
                var rows = new StackPanel();
                foreach (var row in group.Rows) rows.Children.Add(ImportLine(row, choices, refresh, Refresh));
                section.Children.Add(new Border { Style = StyleFor("GroupStyle"), Padding = new Thickness(4), Child = rows });
                list.Children.Add(section);
            }
            if (choices.Groups.Length == 0) Note(Strings.ImportNone);
            int hidden = preview.Field("codeHosts").GetArrayLength();
            if (hidden > 0) Note(Strings.ImportHidden(hidden));
            if (preview.Int("missingIncludes") is > 0 and var missing) Note(Strings.ImportMissing(missing));
            string Join(JsonElement values) => string.Join(Strings.Separator, values.EnumerateArray().Select(v => v.ToString()));
            if (Join(preview.Field("unused")) is { Length: > 0 } unused) Note(Strings.ImportUnused(unused));
            foreach (var skipped in preview.Field("skipped").EnumerateArray())
                Note(Strings.ImportSkipped(skipped.Str("file"), Join(skipped.Field("lines"))));
            Refresh();
        }
        JsonObject Request()
        {
            var args = new JsonObject();
            if (files != null) args["files"] = new JsonArray([.. files.Select(f => (JsonNode)f)]);
            return args;
        }
        void Load(string message = "")
        {
            void Loaded(JsonElement result)
            {
                if (!Active()) return;
                if (result.Ok()) { Draw(result.Field("data")); Warning(message); }
                else
                {
                    import.IsEnabled = false;
                    Warning(Strings.ImportError(result.Str("code")));
                }
            }
            if (!host.Send("importPreview", args: Request(), complete: Loaded)) Loaded(default);
        }
        import.Click += (_, _) =>
        {
            if (!Active() || hostWrite || choices == null) return;
            var args = Request();
            args["revision"] = choices.Revision;
            args["choices"] = choices.Request();
            void Imported(JsonElement result)
            {
                Busy(false);
                if (!Active()) return;
                if (!result.Ok())
                {
                    if (result.Str("code") == "conflict") Load(Strings.ImportOutdated);
                    else Warning(Strings.ImportError(result.Str("code")));
                    return;
                }
                ReadHosts();
                var data = result.Field("data");
                string[] List(JsonElement values) => values.EnumerateArray().Select(v => v.GetString()!).ToArray();
                var needed = data.Field("keys").EnumerateArray().Select(k =>
                    new KeyFile(k.Str("name"), k.Str("path"), List(k.Field("hosts")), List(k.Field("names")))).ToList();
                if (needed.Count == 0) ShowList();
                else ChooseKeys(needed, data.Int("added") + data.Int("updated"), keys.IsChecked == true);
            }
            Busy(true);
            if (!host.Send("import", args: args, complete: Imported))
            {
                Busy(false);
                Warning(Strings.HostError("busy"));
            }
        };
        ShowEditor(surface, fields, back);
        Load();
    }

    private static FrameworkElement ImportHeading(string title, string path, ImportGroup group, ImportChoices choices,
        List<Action> refresh, Action changed)
    {
        var words = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 10 };
        words.Children.Add(new TextBlock { Text = title, FontWeight = FontWeights.SemiBold });
        if (path != "") words.Children.Add(new TextBlock { Text = path, Style = StyleFor("Subtle") });
        if (!group.Rows.Any(r => r.Actions.Length > 0)) return words;
        var box = new CheckBox { Content = words, IsThreeState = true, Margin = new Thickness(9, 0, 0, 0) };
        AutomationProperties.SetName(box, title);
        // A click goes from some to all, never to the third state, which only the rows can lead to.
        box.Click += (_, _) => { choices.Set(group, choices.State(group) != true); changed(); };
        refresh.Add(() =>
        {
            box.IsChecked = choices.State(group);
            box.IsEnabled = group.Rows.Any(choices.Open);
        });
        return box;
    }

    // Where a connection leads has to be read before it is chosen, so nothing of this is cut off.
    private static FrameworkElement ImportLine(ImportRow row, ImportChoices choices, List<Action> refresh, Action changed)
    {
        bool open = row.Actions.Length > 0;
        var line = new Grid { ColumnSpacing = 12, RowSpacing = 2, MinHeight = 36, Padding = new Thickness(8, 5, 8, 5) };
        for (int i = 0; i < 4; ++i) line.ColumnDefinitions.Add(new ColumnDefinition());
        line.ColumnDefinitions[0].Width = new GridLength(20);
        for (int i = 0; i < 3; ++i) line.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        TextBlock Words(string text, string? style) => new()
        {
            Text = text, TextWrapping = TextWrapping.Wrap, VerticalAlignment = VerticalAlignment.Center,
            Style = style == null ? null : StyleFor(style)
        };
        var name = Words(row.Name, open ? null : "Subtle");
        name.FontSize = 14;
        var target = Words(row.Target, "Subtle");
        var status = Words("", "Subtle");
        var state = Columns(2);
        state.ColumnDefinitions[1].Width = GridLength.Auto;
        Cell(state, status, 0);
        Cell(line, name, 1);
        Cell(line, target, 2);
        Cell(line, state, 3);
        if (row.Actions.Length > 1)
        {
            var pick = new ComboBox { MinWidth = 0, FontSize = 12, VerticalAlignment = VerticalAlignment.Center };
            foreach (var action in row.Actions) pick.Items.Add(Strings.ImportAction(action));
            AutomationProperties.SetName(pick, row.Name);
            bool drawing = false;
            pick.SelectionChanged += (_, _) =>
            {
                if (drawing || pick.SelectedIndex < 0) return;
                choices.Pick(row, row.Actions[pick.SelectedIndex]);
                changed();
            };
            refresh.Add(() =>
            {
                drawing = true;
                pick.SelectedIndex = Array.IndexOf(row.Actions, choices.Action(row));
                drawing = false;
            });
            Cell(state, pick, 1);
        }
        if (open)
        {
            var box = new CheckBox { MinWidth = 0, MinHeight = 0, Padding = new Thickness(0), VerticalAlignment = VerticalAlignment.Center };
            AutomationProperties.SetName(box, row.Name);
            box.Click += (_, _) => { choices.Set(row, box.IsChecked == true); changed(); };
            foreach (var words in new[] { name, target, status })
                words.Tapped += (_, _) =>
                {
                    if (!box.IsEnabled) return;
                    choices.Set(row, box.IsChecked != true);
                    changed();
                };
            refresh.Add(() =>
            {
                box.IsChecked = choices.Takes(row);
                box.IsEnabled = choices.Open(row) && !choices.Held(row);
            });
            Cell(line, box, 0);
        }
        refresh.Add(() =>
        {
            status.Text = Strings.ImportStatus(row, choices);
            // An empty cell would leave a gap where the cells are stacked.
            state.Visibility = status.Text == "" && row.Actions.Length < 2 ? Visibility.Collapsed : Visibility.Visible;
        });
        bool? stacked = null;
        line.SizeChanged += (_, e) =>
        {
            bool narrow = e.NewSize.Width < 560;
            if (narrow == stacked) return;
            stacked = narrow;
            line.ColumnDefinitions[1].Width = new GridLength(narrow ? 1 : 3, GridUnitType.Star);
            line.ColumnDefinitions[2].Width = new GridLength(narrow ? 0 : 4, narrow ? GridUnitType.Pixel : GridUnitType.Star);
            line.ColumnDefinitions[3].Width = new GridLength(narrow ? 0 : 6, narrow ? GridUnitType.Pixel : GridUnitType.Star);
            int at = 0;
            foreach (var part in new FrameworkElement[] { name, target, state })
            {
                Grid.SetColumn(part, narrow ? 1 : at + 1);
                Grid.SetRow(part, narrow ? at : 0);
                Grid.SetColumnSpan(part, narrow ? 3 : 1);
                ++at;
            }
        };
        return line;
    }

    // Every private key of the configuration is chosen once for all the hosts that use it, and saved at once.
    private void ChooseKeys(List<KeyFile> needed, int count, bool importing)
    {
        cancelKey = null;
        var (surface, fields, back) = FormPage(Strings.KeysTitle, ShowList);
        fields.Children.Add(new TextBlock { Text = Strings.KeysHint(count), Style = StyleFor("Subtle"), TextWrapping = TextWrapping.Wrap });
        var errors = new StackPanel();
        fields.Children.Add(errors);
        var saved = new List<KeyChoice>();
        var refresh = new List<Action>();
        bool Active() => editPage == fields && !host.Closing;
        void Warning(string code)
        {
            errors.Children.Clear();
            if (code == "") return;
            errors.Children.Add(Bar(Strings.HostError(code), false));
            errors.StartBringIntoView();
        }
        // One request at a time. The next one starts from its result.
        bool Send(Func<Action<JsonElement>, bool> send, Action<JsonElement> complete)
        {
            if (hostWrite) return false;
            hostWrite = true;
            HostEditor.IsEnabled = false;
            void Finished(JsonElement result)
            {
                hostWrite = false;
                HostEditor.IsEnabled = true;
                if (Active()) complete(result);
            }
            if (send(Finished)) return true;
            hostWrite = false;
            HostEditor.IsEnabled = true;
            Warning("busy");
            return false;
        }
        var later = new Queue<Action>();
        int open = needed.Count;
        void Next()
        {
            if (later.TryDequeue(out var run)) run();
            else if (importing && open == 0) ShowList();
        }
        foreach (var file in needed)
        {
            string chosen = "";
            var part = new StackPanel { Spacing = 8 };
            part.Children.Add(new TextBlock { Text = file.Name, FontWeight = FontWeights.SemiBold, TextWrapping = TextWrapping.Wrap });
            part.Children.Add(new TextBlock { Text = string.Join(Strings.Separator, file.Names), Style = StyleFor("Subtle"), TextWrapping = TextWrapping.Wrap });
            var row = Columns(2);
            row.ColumnDefinitions[1].Width = GridLength.Auto;
            var pick = Choices(Strings.PrivateKey);
            pick.PlaceholderText = Strings.NotSelected;
            Cell(row, pick, 0);
            var pass = FormPassword(Strings.Passphrase);
            pass.Visibility = Visibility.Collapsed;
            var read = new Button { Content = Strings.Import, VerticalAlignment = VerticalAlignment.Bottom };
            ToolTipService.SetToolTip(read, file.Path);
            AutomationProperties.SetName(read, $"{Strings.Import} {file.Name}");
            if (file.Path != "") Cell(row, read, 1);
            part.Children.Add(row);
            part.Children.Add(pass);
            fields.Children.Add(new Border { Style = StyleFor("GroupStyle"), Padding = new Thickness(14), Child = part });

            bool drawing = false;
            void Show()
            {
                drawing = true;
                pick.Items.Clear();
                foreach (var key in saved) pick.Items.Add(key.Name);
                pick.SelectedIndex = saved.FindIndex(k => k.Id == chosen);
                drawing = false;
            }
            refresh.Add(Show);
            void Use(string id) => Send(done => host.Send("useKey", args: new()
            {
                ["hosts"] = new JsonArray([.. file.Hosts.Select(h => (JsonNode)h)]), ["keyId"] = id
            }, complete: done), result =>
            {
                Warning(result.Ok() ? "" : result.Str("code"));
                if (result.Ok())
                {
                    if (chosen == "") --open;
                    chosen = id;
                }
                Show();
                ReadHosts();
                Next();
            });
            pick.SelectionChanged += (_, _) =>
            {
                if (!drawing && pick.SelectedIndex >= 0) Use(saved[pick.SelectedIndex].Id);
            };
            void ReadFile() => Send(done => host.SaveKey("file", file.Name, file.Path, pass.Password, false, done), result =>
            {
                string code = result.Str("code");
                if (!result.Ok())
                {
                    if (code is "passphraseRequired" or "wrongPassphrase")
                    {
                        pass.Visibility = Visibility.Visible;
                        pass.Focus(FocusState.Programmatic);
                    }
                    Warning(code);
                    Next();
                    return;
                }
                pass.Password = "";
                pass.Visibility = Visibility.Collapsed;
                var key = KeyChoice.Read(result.Field("data"));
                if (saved.TrueForAll(k => k.Id != key.Id)) saved.Add(key);
                foreach (var update in refresh) update();
                Use(key.Id);
            });
            read.Click += (_, _) => ReadFile();
            pass.KeyDown += (_, e) =>
            {
                if (e.Key != Windows.System.VirtualKey.Enter) return;
                e.Handled = true;
                ReadFile();
            };
            if (importing && file.Path != "") later.Enqueue(ReadFile);
        }
        var finish = new Button { Content = Strings.Done, Style = StyleFor("AccentButtonStyle") };
        finish.Click += (_, _) => ShowList();
        fields.Children.Add(FormActions(null, finish));
        ShowEditor(surface, fields, back);
        Send(done => host.Send("keys", complete: done), result =>
        {
            if (result.Ok()) saved.AddRange(result.Field("data").Field("keys").EnumerateArray().Select(KeyChoice.Read));
            else Warning(result.Str("code"));
            foreach (var update in refresh) update();
            Next();
        });
    }
}
