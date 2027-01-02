// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private sealed record KeyFile(string Name, string Path, string[] Hosts, string[] Names, string Error = "");

    private static string KeyError(JsonElement result) => result.Str("code") is { Length: > 0 } code ? code : "busy";

    private static Task<JsonElement> RequestKey(Func<Action<JsonElement>, bool> send)
    {
        var reply = new TaskCompletionSource<JsonElement>(TaskCreationOptions.RunContinuationsAsynchronously);
        if (!send(value => reply.TrySetResult(value.Clone()))) reply.TrySetResult(default);
        return reply.Task;
    }

    private bool AssignKey(KeyFile file, string key, Action<JsonElement> complete) =>
        host.Send("useKey", args: new()
        {
            ["hosts"] = new JsonArray([.. file.Hosts.Select(h => (JsonNode)h)]), ["keyId"] = key
        }, complete: complete);

    private async void ImportFromFile()
    {
        if (hostWrite || editingHost || !browsing || modal || host.Closing) return;
        try
        {
            var picker = new Microsoft.Windows.Storage.Pickers.FileOpenPicker(AppWindow.Id);
            picker.FileTypeFilter.Add("*");
            var found = await AwaitFilePicker(picker.PickMultipleFilesAsync().AsTask());
            if (found is { Count: > 0 }) ImportHosts(files: found.Select(f => f.Path).ToArray());
        }
        catch { Report("import", "file"); }
    }

    // What is to be done with a list stays in view below it, however long it is.
    private void ShowEditor(FrameworkElement surface, StackPanel fields, Control focus, StackPanel foot,
        PageMotion motion = PageMotion.Fade)
    {
        foot.MaxWidth = 720;
        foot.Spacing = 10;
        // In line with the fields of the page.
        void Fit(double width) => foot.Padding = new Thickness(width < NarrowFormWidth ? 16 : 52, 12, 32, 20);
        Fit(NarrowFormWidth);
        foot.SizeChanged += (_, e) => Fit(e.NewSize.Width);
        var page = new Grid { Children = { new ScrollViewer
        {
            Content = surface, HorizontalContentAlignment = HorizontalAlignment.Stretch,
            HorizontalScrollMode = ScrollMode.Disabled, IsTabStop = false
        }, foot } };
        page.RowDefinitions.Add(new RowDefinition());
        page.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        Grid.SetRow(foot, 1);
        HostList.Visibility = Visibility.Collapsed;
        HostEditor.Visibility = Visibility.Visible;
        editPage = fields;
        editorFocus = focus;
        HostEditor.VerticalScrollBarVisibility = ScrollBarVisibility.Disabled;
        HostEditor.Content = page;
        Root.UpdateLayout();
        EnterPage(HostEditor, motion);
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
        var progress = new TextBlock { Style = StyleFor("Subtle"), Visibility = Visibility.Collapsed,
            VerticalAlignment = VerticalAlignment.Center, TextWrapping = TextWrapping.Wrap };
        AutomationProperties.SetLiveSetting(progress, AutomationLiveSetting.Polite);
        var actions = Columns(2);
        actions.ColumnDefinitions[1].Width = GridLength.Auto;
        Cell(actions, progress, 0);
        Cell(actions, FormActions(null, import, cancel), 1);
        var foot = new StackPanel { Children =
        {
            new ScrollViewer { MaxHeight = 160, IsTabStop = false, HorizontalScrollMode = ScrollMode.Disabled,
                Content = keys }, keyNote, actions
        } };

        ImportChoices? choices = null;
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
            int taken = choices!.Taken.Count();
            import.Content = Strings.ImportCount(taken);
            import.IsEnabled = taken > 0;
            var used = choices.Keys;
            // A file from elsewhere can name any key of this computer, so it is shown which one it is.
            keys.Content = new TextBlock { Text = Strings.ImportKeys([.. used.Select(k => files == null ? k.Name : k.Path)]), TextWrapping = TextWrapping.Wrap };
            keys.IsChecked = choices.WithKeys;
            keys.Visibility = keyNote.Visibility = used.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
        }
        keys.Click += (_, _) => { choices!.WithKeys = keys.IsChecked == true; Refresh(); };
        void Note(string text) => list.Children.Add(new TextBlock { Text = text, Style = StyleFor("Subtle"), TextWrapping = TextWrapping.Wrap });
        void Draw(JsonElement preview)
        {
            choices = choices?.On(preview) ?? new ImportChoices(preview, only);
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
            foreach (var note in choices.Notes) Note(note);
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
        // Keep the import page disabled for the whole batch. Only keys
        // that still need a decision belong on the next page.
        async Task ReadKeys(List<KeyFile> needed, HashSet<string> agreed, int hosts, string firstHost)
        {
            var pending = new List<KeyFile>();
            JsonElement saved = default;
            var delay = new DispatcherTimer { Interval = TimeSpan.FromSeconds(1) };
            int index = 0, total = needed.Count(file => agreed.Contains(file.Path));
            delay.Tick += (_, _) =>
            {
                delay.Stop();
                if (Active() && index > 0) progress.Visibility = Visibility.Visible;
            };
            if (total != 0) delay.Start();

            try
            {
                foreach (var file in needed)
                {
                    if (!agreed.Contains(file.Path)) { pending.Add(file); continue; }
                    progress.Text = Strings.ReadingKeys(++index, total);
                    var result = await RequestKey(done => host.SaveKey("file", file.Name, file.Path, "", false, done, reuse: true));
                    if (!Active()) return;
                    if (result.Ok())
                    {
                        string key = result.Field("data").Str("id");
                        result = await RequestKey(done => AssignKey(file, key, done));
                        if (!Active()) return;
                    }
                    if (!result.Ok())
                        pending.Add(file with { Error = KeyError(result) });
                }
                if (pending.Count != 0)
                {
                    saved = await RequestKey(done => host.Send("keys", complete: done));
                    if (!Active()) return;
                }
            }
            finally
            {
                delay.Stop();
                progress.Visibility = Visibility.Collapsed;
                Busy(false);
            }
            if (pending.Count == 0) ShowSavedHost(firstHost);
            else
            {
                ReadHosts();
                ChooseKeys(pending, hosts, agreed.Count > 0, saved, firstHost);
            }
        }

        import.Click += (_, _) =>
        {
            if (!Active() || hostWrite || choices == null) return;
            var args = Request();
            var agreed = choices.KeysToRead;
            args["revision"] = choices.Revision;
            args["choices"] = choices.Request();
            async void Imported(JsonElement result)
            {
                if (!Active()) { Busy(false); return; }
                if (!result.Ok())
                {
                    Busy(false);
                    if (result.Str("code") == "conflict") Load(Strings.ImportOutdated);
                    else Warning(Strings.ImportError(result.Str("code")));
                    return;
                }
                var data = result.Field("data");
                string[] List(JsonElement values) => values.EnumerateArray().Select(v => v.GetString()!).ToArray();
                var needed = data.Field("keys").EnumerateArray().Select(k =>
                    new KeyFile(k.Str("name"), k.Str("path"), List(k.Field("hosts")), List(k.Field("names")))).ToList();
                await ReadKeys(needed, agreed, data.Int("added") + data.Int("updated"), data.Str("firstHost"));
            }
            Busy(true);
            if (!host.Send("import", args: args, complete: Imported))
            {
                Busy(false);
                Warning(Strings.HostError("busy"));
            }
        };
        ShowEditor(surface, fields, back, foot);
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
        var extras = new StackPanel { Spacing = 2 };
        var state = new StackPanel { Spacing = 4, VerticalAlignment = VerticalAlignment.Center, Children = { status, extras } };
        Cell(line, name, 1);
        Cell(line, target, 2);
        Cell(line, state, 3);
        if (row.Actions.Length > 1)
        {
            var pick = new ComboBox { MinWidth = 0, FontSize = 12 };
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
            state.Children.Add(pick);
        }
        if (open)
        {
            var box = new CheckBox { MinWidth = 0, MinHeight = 0, Padding = new Thickness(0), VerticalAlignment = VerticalAlignment.Center };
            AutomationProperties.SetName(box, row.Name);
            box.Click += (_, _) => { choices.Set(row, box.IsChecked == true); changed(); };
            foreach (var words in new FrameworkElement[] { name, target, status, extras })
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
            status.Text = choices.Note(row);
            // A command can be long. One line of it is shown, and the pointer shows the rest.
            extras.Children.Clear();
            foreach (string text in choices.Extras(row))
            {
                var words = new TextBlock { Text = text, Style = StyleFor("Subtle"), TextTrimming = TextTrimming.CharacterEllipsis };
                ToolTipService.SetToolTip(words, new ToolTip { Content = new TextBlock { Text = text, TextWrapping = TextWrapping.Wrap } });
                extras.Children.Add(words);
            }
            // An empty part would leave a gap where the parts are stacked.
            status.Visibility = status.Text == "" ? Visibility.Collapsed : Visibility.Visible;
            extras.Visibility = extras.Children.Count == 0 ? Visibility.Collapsed : Visibility.Visible;
            state.Visibility = status.Text == "" && extras.Children.Count == 0 && row.Actions.Length < 2 ? Visibility.Collapsed : Visibility.Visible;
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
    private void ChooseKeys(List<KeyFile> needed, int count, bool finishWhenResolved, JsonElement keys, string firstHost)
    {
        var secrets = new List<PasswordBox>();
        void Leave()
        {
            if (hostWrite) return;
            foreach (var box in secrets) box.Password = "";
            ShowSavedHost(firstHost);
        }
        var (surface, fields, back) = FormPage(Strings.KeysTitle, Leave);
        fields.Children.Add(new TextBlock { Text = Strings.KeysHint(count, needed.Count), Style = StyleFor("Subtle"), TextWrapping = TextWrapping.Wrap });
        var problems = new StackPanel();
        fields.Children.Add(problems);
        var saved = new List<KeyChoice>();
        var refresh = new List<Action>();
        bool Active() => editPage == fields && !host.Closing;
        void Warning(StackPanel place, string code)
        {
            place.Children.Clear();
            if (code == "") return;
            place.Children.Add(Bar(Strings.HostError(code), false));
            if (place.IsLoaded) place.StartBringIntoView();
        }
        var pending = new List<Func<Task<Control?>>>();
        Control? first = null;
        int open = needed.Count;
        async void Submit(Func<Task<Control?>>? single = null)
        {
            if (!Active() || hostWrite) return;
            hostWrite = true;
            HostEditor.IsEnabled = false;
            Control? issue = null;
            try
            {
                if (single != null) issue = await single();
                else
                {
                    // Try every filled row. A failure only holds up leaving
                    // the page, never the other keys in the batch.
                    foreach (var save in pending)
                    {
                        var problem = await save();
                        if (!Active()) return;
                        issue ??= problem;
                    }
                }
            }
            finally
            {
                hostWrite = false;
                HostEditor.IsEnabled = true;
            }
            if (!Active()) return;
            ReadHosts();
            if (issue == null && (single == null || finishWhenResolved && open == 0)) Leave();
            else if (issue != null)
            {
                issue.Focus(FocusState.Programmatic);
                if (issue is PasswordBox secret) secret.SelectAll();
                if (issue is TextBox text) text.SelectAll();
                issue.StartBringIntoView();
            }
        }
        foreach (var file in needed)
        {
            string chosen = "", applied = "";
            var part = new StackPanel { Spacing = 8 };
            part.Children.Add(new TextBlock { Text = file.Name, FontWeight = FontWeights.SemiBold, TextWrapping = TextWrapping.Wrap });
            if (file.Path != "" && file.Path != file.Name)
                part.Children.Add(new TextBlock { Text = file.Path, Style = StyleFor("Subtle"), TextWrapping = TextWrapping.Wrap });
            part.Children.Add(new TextBlock { Text = string.Join(Strings.Separator, file.Names), Style = StyleFor("Subtle"), TextWrapping = TextWrapping.Wrap });
            var errors = new StackPanel();
            part.Children.Add(errors);
            var pick = Choices(Strings.PrivateKey);
            pick.PlaceholderText = Strings.NotSelected;
            part.Children.Add(pick);
            var name = HostField(Strings.HostName, file.Name, true);
            var pass = FormPassword(Strings.Passphrase);
            name.Visibility = pass.Visibility = Visibility.Collapsed;
            secrets.Add(pass);
            part.Children.Add(name);
            part.Children.Add(pass);
            var read = new Button { Content = Strings.Import, HorizontalAlignment = HorizontalAlignment.Right };
            AutomationProperties.SetName(read, $"{Strings.Import} {file.Name}");
            if (file.Path != "") part.Children.Add(read);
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
            async Task<Control?> Use()
            {
                var result = await RequestKey(done => AssignKey(file, chosen, done));
                if (!Active()) return null;
                if (!result.Ok())
                {
                    Warning(errors, KeyError(result));
                    return pick;
                }
                Warning(errors, "");
                if (applied.Length == 0) --open;
                applied = chosen;
                name.Visibility = pass.Visibility = Visibility.Collapsed;
                pass.Password = "";
                return null;
            }
            pick.SelectionChanged += (_, _) =>
            {
                if (drawing || hostWrite || pick.SelectedIndex < 0) return;
                chosen = saved[pick.SelectedIndex].Id;
                Submit(Use);
            };
            async Task<Control?> ReadFile()
            {
                var result = await RequestKey(done => host.SaveKey("file", name.Text, file.Path, pass.Password, false, done, reuse: true));
                if (!Active()) return null;
                if (result.Ok())
                {
                    var key = KeyChoice.Read(result.Field("data"));
                    chosen = key.Id;
                    if (saved.TrueForAll(k => k.Id != key.Id)) saved.Add(key);
                    foreach (var update in refresh) update();
                    return await Use();
                }
                string code = KeyError(result);
                Control field = code is "passphraseRequired" or "wrongPassphrase" ? pass :
                    code is "keyExists" or "keyName" ? name : read;
                field.Visibility = Visibility.Visible;
                Warning(errors, code);
                return field;
            }
            pending.Add(() =>
            {
                if (chosen != applied) return Use();
                if (pass.Password.Length != 0 || name.Visibility == Visibility.Visible && name.Text != file.Name)
                    return ReadFile();
                return Task.FromResult<Control?>(null);
            });
            read.Click += (_, _) => Submit(ReadFile);
            SubmitOnEnter(part, () => Submit(ReadFile));
            if (file.Error is "passphraseRequired" or "wrongPassphrase")
            {
                pass.Visibility = Visibility.Visible;
                first ??= pass;
            }
            else if (file.Error.Length != 0)
            {
                if (file.Error is "keyExists" or "keyName")
                {
                    name.Visibility = Visibility.Visible;
                    name.SelectAll();
                    first ??= name;
                }
                Warning(errors, file.Error);
            }
        }
        var finish = new Button { Content = Strings.Done, Style = StyleFor("AccentButtonStyle") };
        finish.Click += (_, _) => Submit();
        if (keys.Ok()) saved.AddRange(keys.Field("data").Field("keys").EnumerateArray().Select(KeyChoice.Read));
        else Warning(problems, KeyError(keys));
        foreach (var update in refresh) update();
        ShowEditor(surface, fields, first ?? back, new StackPanel { Children = { FormActions(null, finish) } });
        cancelKey = Leave;
    }
}
