// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using Microsoft.UI.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Windows.System;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    // Both the login page and the sidebar flyout show the same snapshots. A button
    // belongs to one object for its lifetime, even across reordering and filtering.
    private sealed class RemoteChoices
    {
        private readonly MainWindow window;
        internal readonly SessionRow Source;
        internal readonly ulong Attempt;
        internal readonly Grid Body = Columns(1);
        internal readonly bool InPane;
        private readonly TextBlock heading;
        private readonly TextBlock status = new()
        {
            Style = StyleFor("Subtle"), TextWrapping = TextWrapping.Wrap, MaxLines = 2, TextTrimming = TextTrimming.CharacterEllipsis
        };
        private readonly TextBlock notice = new() { TextWrapping = TextWrapping.Wrap, Visibility = Visibility.Collapsed };
        private readonly TextBox filter = new() { PlaceholderText = Strings.SearchRemote, Visibility = Visibility.Collapsed };
        private readonly Button refresh = new() { Style = StyleFor("Tool"), Content = new FontIcon { Glyph = "\uE72C", FontSize = 14 } };
        private readonly Button shell = new() { Content = Strings.PlainShell, HorizontalAlignment = HorizontalAlignment.Left };
        private readonly StackPanel entries = new();
        private readonly Border list;
        private readonly Dictionary<string, (Button Button, RemoteItem Item, bool Progress)> buttons = [];
        private RemoteCatalog? catalog;
        private string? waiting;
        private string? preferred;
        private bool first = true;

        internal RemoteChoices(MainWindow window, SessionRow row, bool inPane)
        {
            this.window = window;
            Source = row;
            Attempt = row.Remote!.Attempt;
            InPane = inPane;
            var header = new StackPanel { Spacing = 6 };
            if (InPane)
            {
                var progress = LoginProgress(3, true);
                header.Children.Add(progress);
                void FitProgress(object sender, SizeChangedEventArgs args)
                {
                    if (Body.ActualWidth <= 0) return;
                    double width = progress.Spacing * (progress.Children.Count - 1);
                    foreach (var part in progress.Children)
                    {
                        part.Measure(new Windows.Foundation.Size(double.PositiveInfinity, double.PositiveInfinity));
                        width += part.DesiredSize.Width;
                    }
                    progress.Visibility = width <= Body.ActualWidth ? Visibility.Visible : Visibility.Collapsed;
                }
                Body.SizeChanged += FitProgress;
                progress.SizeChanged += FitProgress;
            }
            var title = Columns(2);
            title.ColumnDefinitions[1].Width = GridLength.Auto;
            heading = new TextBlock
            {
                FontSize = InPane ? 16 : 13, FontWeight = InPane ? FontWeights.SemiBold : FontWeights.Normal,
                TextTrimming = TextTrimming.CharacterEllipsis, VerticalAlignment = VerticalAlignment.Center
            };
            Cell(title, heading, 0);
            Describe(refresh, Strings.Refresh);
            refresh.Click += (_, _) => window.RefreshRemotes(this);
            Cell(title, refresh, 1);
            header.Children.Add(title);
            header.Children.Add(status);
            header.Children.Add(notice);
            AutomationProperties.SetName(filter, Strings.SearchRemote);
            filter.IsSpellCheckEnabled = filter.IsTextPredictionEnabled = false;
            filter.TextChanged += (_, _) => Draw();
            header.Children.Add(filter);
            Cell(Body, header, 0);
            list = new Border
            {
                Child = new ScrollViewer
                {
                    Content = entries, HorizontalScrollMode = ScrollMode.Disabled, IsTabStop = false,
                    VerticalScrollBarVisibility = ScrollBarVisibility.Auto
                }
            };
            if (InPane)
            {
                list.Style = StyleFor("GroupStyle");
                list.Padding = new Thickness(3);
            }
            Cell(Body, list, 0, 1);
            Body.RowDefinitions[1].Height = new GridLength(1, GridUnitType.Star);
            if (InPane)
            {
                shell.Click += (_, _) => Submit(null);
                Cell(Body, shell, 0, 2);
            }
            Body.PreviewKeyDown += Navigate;
        }

        private void Submit(RemoteItem? item)
        {
            if (catalog == null || waiting != null || catalog.Busy) return;
            window.ChooseRemote(this, catalog, item);
        }

        private void Navigate(object sender, KeyRoutedEventArgs e)
        {
            if (e.Key is (VirtualKey.Enter or VirtualKey.Space) && e.KeyStatus.WasKeyDown &&
                filter.FocusState == FocusState.Unfocused)
            {
                e.Handled = true;
                return;
            }
            if (e.Handled || e.Key is not (VirtualKey.Up or VirtualKey.Down or VirtualKey.Home or VirtualKey.End)) return;
            bool search = filter.FocusState != FocusState.Unfocused;
            if (search && e.Key != VirtualKey.Down) return;
            var rows = entries.Children.OfType<Button>().ToList();
            if (rows.Count == 0) return;
            int index = rows.FindIndex(b => b.FocusState != FocusState.Unfocused);
            int next = e.Key switch
            {
                VirtualKey.Home => 0,
                VirtualKey.End => rows.Count - 1,
                VirtualKey.Up => index < 0 ? rows.Count - 1 : Math.Max(0, index - 1),
                _ => Math.Min(rows.Count - 1, index + 1)
            };
            e.Handled = rows[next].Focus(FocusState.Keyboard);
        }

        internal void FocusList()
        {
            Control target = preferred != null && buttons.TryGetValue(preferred, out var selected) ? selected.Button :
                !InPane && filter.Visibility == Visibility.Visible ? filter : refresh;
            target.Focus(FocusState.Keyboard);
        }

        internal void Error(string message)
        {
            notice.Text = message;
            notice.Visibility = message.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
        }

        internal void Update(RemoteCatalog next, string? pending)
        {
            if (ReferenceEquals(catalog, next) && waiting == pending) return;
            if (catalog != null && (catalog with { Generation = next.Generation }) == next && waiting == pending)
            {
                catalog = next;
                return;
            }
            catalog = next;
            waiting = pending;
            shell.Visibility = next.Shell ? Visibility.Visible : Visibility.Collapsed;
            shell.IsEnabled = !next.Busy && pending == null;
            if (!InPane)
                filter.Visibility = next.Items.Length > 8 || filter.Text.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
            Draw();
        }

        internal void RefreshHeading()
        {
            if (catalog == null) return;
            string label = Source.Remote!.Target.GroupLabel(window.groupNames);
            heading.Text = InPane ? Strings.ChooseRemote : Strings.RemoteTitle(label);
            string message = catalog.State != "known" ? Strings.RemoteStatus(catalog.State) :
                entries.Children.Count == 0 && !string.IsNullOrWhiteSpace(filter.Text) ? Strings.NoneFound :
                InPane || catalog.Items.Length == 0 ? Strings.RemoteCount(label, catalog.Items.Length) : "";
            if (catalog.Ended && InPane) message = Strings.EndedRemote + " " + message;
            status.Text = message;
            status.Visibility = message.Length == 0 ? Visibility.Collapsed : Visibility.Visible;
        }

        private void Draw()
        {
            if (catalog == null) return;
            string search = filter.Text.Trim();
            var shown = catalog.Items.Where(i => search.Length == 0 ||
                i.Name.Contains(search, StringComparison.CurrentCultureIgnoreCase) ||
                i.Doing.Contains(search, StringComparison.CurrentCultureIgnoreCase)).ToArray();
            var live = shown.Select(i => i.Token).ToHashSet();
            foreach (var token in buttons.Keys.Where(k => !live.Contains(k)).ToArray())
            {
                var old = buttons[token].Button;
                if (old.FocusState != FocusState.Unfocused) refresh.Focus(FocusState.Keyboard);
                if (preferred == token) preferred = null;
                entries.Children.Remove(old);
                buttons.Remove(token);
            }
            var initial = first && catalog.State == "known";
            if (initial)
            {
                first = false;
                preferred = shown.FirstOrDefault(i => i.Selected && !i.Here && !i.Front)?.Token;
            }
            int index = 0;
            foreach (var item in shown)
            {
                buttons.TryGetValue(item.Token, out var old);
                var button = old.Button;
                if (button == null)
                {
                    button = new Button { Style = StyleFor("Quiet"), MinHeight = 44 };
                    button.Click += (_, _) =>
                    {
                        if (button.IsLoaded && buttons.TryGetValue(item.Token, out var entry) && entry.Button == button)
                            Submit(entry.Item);
                    };
                    button.GotFocus += (_, _) =>
                    {
                        preferred = item.Token;
                        UpdateEnterHint(button);
                    };
                    button.LostFocus += (_, _) => UpdateEnterHint(button);
                }
                bool working = waiting == item.Token;
                if (old.Item != item || old.Progress != working)
                {
                    buttons[item.Token] = (button, item, working);
                    button.Content = Entry(button, item, working);
                }
                if (index >= entries.Children.Count || !ReferenceEquals(entries.Children[index], button))
                {
                    bool focused = button.FocusState != FocusState.Unfocused;
                    entries.Children.Remove(button);
                    entries.Children.Insert(index, button);
                    if (focused) button.Focus(FocusState.Keyboard);
                }
                ++index;
            }
            list.Visibility = shown.Length == 0 ? Visibility.Collapsed : Visibility.Visible;
            RefreshHeading();
            if (initial && InPane && preferred is { } remembered && buttons.TryGetValue(remembered, out var selected))
            {
                // The first catalog can arrive after focus has moved to Refresh.
                // Wait for the new button to join the visual tree before focusing it.
                var target = selected.Button;
                void FocusRemembered(object sender, RoutedEventArgs args)
                {
                    target.Loaded -= FocusRemembered;
                    if (window.chooser == this && preferred == remembered && refresh.FocusState != FocusState.Unfocused)
                        target.Focus(FocusState.Keyboard);
                }
                if (!target.IsLoaded) target.Loaded += FocusRemembered;
                else if (refresh.FocusState != FocusState.Unfocused) FocusList();
            }
        }

        private static void UpdateEnterHint(Button button)
        {
            if (button.Tag is Border key)
                key.Visibility = button.FocusState == FocusState.Unfocused ? Visibility.Collapsed : Visibility.Visible;
        }

        private Grid Entry(Button button, RemoteItem item, bool progress)
        {
            // Each text line owns its trailing information. A centered column
            // spanning both lines would give the status a third baseline.
            var entry = Columns(1);
            entry.RowSpacing = 0;
            entry.Margin = new Thickness(10, 2, 10, 2);
            entry.VerticalAlignment = VerticalAlignment.Center;
            bool preferred = InPane && item.Selected && !item.Front && !item.Here;
            string note = item.Front ? Strings.CurrentRemote : item.Here ? Strings.AlreadyOpen :
                preferred ? Strings.LastOpened : "";
            string suffix = Strings.RemoteDetails(item);
            string activity = string.IsNullOrWhiteSpace(item.Doing) ? "" : item.Doing;
            string description = string.Join("  ", new[] { item.Name, note, activity, suffix }.Where(s => s.Length > 0));
            AutomationProperties.SetName(button, description);
            ToolTipService.SetToolTip(button, null);
            button.Tag = null;
            var labels = new List<TextBlock>();

            TextBlock Label(string text, bool secondary)
            {
                var label = new TextBlock
                {
                    Text = text, VerticalAlignment = VerticalAlignment.Center,
                    TextWrapping = TextWrapping.NoWrap, TextTrimming = TextTrimming.CharacterEllipsis
                };
                if (secondary) label.Style = StyleFor("Subtle");
                labels.Add(label);
                label.IsTextTrimmedChanged += (_, _) =>
                {
                    if (ReferenceEquals(button.Content, entry))
                        ToolTipService.SetToolTip(button, labels.Any(text => text.IsTextTrimmed) ? description : null);
                };
                return label;
            }

            void AddLine(int row, TextBlock leading, FrameworkElement? trailing)
            {
                if (trailing == null)
                {
                    Cell(entry, leading, 0, row);
                    return;
                }
                var line = Columns(2);
                line.ColumnDefinitions[1].Width = GridLength.Auto;
                Cell(line, leading, 0);
                Cell(line, trailing, 1);
                Cell(entry, line, 0, row);
            }

            StackPanel? end = null;
            if (progress || note.Length > 0)
            {
                end = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8, VerticalAlignment = VerticalAlignment.Center };
                if (progress)
                    end.Children.Add(new ProgressRing { Width = 14, Height = 14, MinWidth = 0, MinHeight = 0, IsActive = true });
                if (note.Length > 0)
                {
                    var state = Label(note, true);
                    state.FontSize = button.FontSize;
                    end.Children.Add(state);
                }
                if (preferred)
                {
                    var key = Label("Enter", true);
                    key.FontSize = button.FontSize;
                    var hint = new Border { Style = StyleFor("GroupStyle"), Padding = new Thickness(4, 0, 4, 0), Child = key };
                    button.Tag = hint;
                    UpdateEnterHint(button);
                    end.Children.Add(hint);
                }
            }
            var name = Label(item.Name, false);
            name.FontSize = button.FontSize;
            AddLine(0, name, end);
            if (activity.Length == 0)
            {
                if (suffix.Length > 0) AddLine(1, Label(suffix, true), null);
            }
            else AddLine(1, Label(activity, true), suffix.Length > 0 ? Label(suffix, true) : null);
            return entry;
        }
    }
}
