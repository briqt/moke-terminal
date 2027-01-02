// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Animation;
using Windows.Graphics;
using Windows.UI.ViewManagement;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private readonly ComboBox themes = Picker(), shellChoice = Picker(), folders = Picker(), rightClick = Picker();
    private readonly ToggleSwitch transparent = SwitchControl(), autoCopy = SwitchControl(), tmuxScroll = SwitchControl(),
        ask = SwitchControl(), restoreWindow = SwitchControl();
    private readonly NumberBox size = new()
    {
        Minimum = 6, Maximum = 36, SmallChange = 0.5, LargeChange = 1,
        SpinButtonPlacementMode = NumberBoxSpinButtonPlacementMode.Inline, Width = 132
    };
    private readonly StackPanel appearance = new(), input = new();
    private StackPanel terminalGroup = null!;
    private readonly Button appearanceButton = new(), inputButton = new();
    private readonly Border appearanceHighlight = new(), inputHighlight = new();
    private readonly SwapChainPanel preview = new();
    private readonly UISettings system = new();
    private readonly Dictionary<Control, TextBlock> notes = [];
    private readonly DispatcherTimer placement = new() { Interval = TimeSpan.FromMilliseconds(300) };
    private static readonly string[] themeIds = ["system", "light", "dark"];
    private bool loading = true;
    private readonly ToggleSwitch folderMenu = SwitchControl();
    private bool changingMenu;
    private int font = 21;

    private long defaultRevision, savedRevision;
    private bool defaultPending;
    private readonly DispatcherTimer fontDelay = new() { Interval = TimeSpan.FromMilliseconds(250) };
    private RectInt32? normal;
    private bool maximized, dirtyBounds;

    private static ComboBox Picker() => new() { MinWidth = 168, MaxWidth = 236 };
    private static ToggleSwitch SwitchControl() =>
        new() { MinWidth = 0, OnContent = Strings.On, OffContent = Strings.Off };

    private void SetupPreferences()
    {
        const string backKey = "Alt+Left";
        BackLabel.Text = Strings.Back;
        AutomationProperties.SetName(SettingsBack, Strings.Back);
        AutomationProperties.SetAcceleratorKey(SettingsBack, backKey);
        ToolTipService.SetToolTip(SettingsBack, backKey);
        SettingsBack.Click += (_, _) => BackFromSettings();
        SettingsBack.SizeChanged += (_, _) => ScheduleCaptionHits();
        Preferences.SizeChanged += (_, e) =>
        {
            if (e.NewSize.Width <= 0) return;
            bool small = e.NewSize.Width < 780;
            navigation.RowSpacing = small ? 0 : 4;
            navigation.ColumnSpacing = small ? 4 : 0;
            navigation.Width = small ? double.NaN : 212;
            navigation.Margin = small ? new Thickness(8) : new Thickness(4, 12, 4, 0);
            // Keep the four choices reachable at the minimum window width.
            bool paired = small && e.NewSize.Width < 570 * system.TextScaleFactor;
            navigation.ColumnDefinitions[0].Width = navigation.ColumnDefinitions[3].Width =
                paired ? new GridLength(1, GridUnitType.Star) : GridLength.Auto;
            for (int i = 0; i < navigation.Children.Count; i++)
            {
                var row = (Grid)navigation.Children[i];
                Grid.SetRow(row, paired ? i / 2 : small ? 0 : i);
                Grid.SetColumn(row, paired ? i % 2 * 2 : small ? i : 0);
                Grid.SetColumnSpan(row, paired ? 2 : small ? 1 : 4);
                var button = (Button)row.Children[0];
                if (small) button.Padding = new Thickness(6, 5, 6, 5);
                else button.ClearValue(Control.PaddingProperty);
            }
            Grid.SetColumnSpan(navigation, small ? 2 : 1);
            Grid.SetRowSpan(navigation, small ? 1 : 2);
            Grid.SetColumn(OptionsLayer, small ? 0 : 1);
            Grid.SetColumnSpan(OptionsLayer, small ? 2 : 1);
            SetPaneEdge(OptionsLayer, !small);
            appearance.Margin = input.Margin = backups.Margin = about.Margin = new Thickness(small ? 16 : 32);
        };
        void Page(Button button, Border selection, StackPanel page, string title, FrameworkElement icon)
        {
            AutomationProperties.SetName(button, title);
            button.MinHeight = 36;
            button.HorizontalAlignment = HorizontalAlignment.Stretch;
            button.HorizontalContentAlignment = HorizontalAlignment.Left;
            var item = new Grid { ColumnSpacing = 8 };
            item.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            item.ColumnDefinitions.Add(new ColumnDefinition());
            icon.VerticalAlignment = VerticalAlignment.Center;
            item.Children.Add(icon);
            var label = new TextBlock { Text = title, VerticalAlignment = VerticalAlignment.Center, TextWrapping = TextWrapping.WrapWholeWords };
            Grid.SetColumn(label, 1);
            item.Children.Add(label);
            button.Content = item;
            button.Click += (_, _) => Settings(page);
            var row = new Grid();
            selection.Style = StyleFor("SelectionIndicator");
            selection.IsHitTestVisible = false;
            row.Children.Add(button);
            row.Children.Add(selection);
            navigation.Children.Add(row);
            page.Children.Add(new TextBlock { Text = title, Style = StyleFor("TitleTextBlockStyle") });
        }
        Page(appearanceButton, appearanceHighlight, appearance, Strings.Appearance, new FontIcon { Glyph = "\uE790", FontSize = 16 });
        Page(inputButton, inputHighlight, input, Strings.Input, new ContentControl { Style = StyleFor("ConsoleGlyph"), Width = 16, Height = 16 });
        Page(backupButton, backupHighlight, backups, Strings.Backups, new FontIcon { Glyph = "\uE753", FontSize = 16 });
        Page(aboutButton, aboutHighlight, about, Strings.About, new FontIcon { Glyph = "\uE946", FontSize = 16 });
        SetUpUpdates();
        AutomationProperties.SetAutomationId(aboutButton, "AboutPage");
        AutomationProperties.SetName(preview, Strings.Preview);
        preview.SizeChanged += (_, _) => Resize();
        var sample = new Grid();
        sample.Children.Add(preview);
        sample.Children.Add(previewPlane);
        appearance.Children.Add(new Border { Child = sample, Style = StyleFor("PreviewStyle") });
        var ui = Group(appearance, Strings.Interface);
        Setting(ui, themes, Strings.Theme, new ContentControl { Style = StyleFor("ThemeIcon"), Width = 16, Height = 16 });
        Setting(ui, transparent, Strings.Transparency, "\uE81E", Strings.NoTransparency);
        terminalGroup = Group(appearance, Strings.Terminal);
        SetUpColors(terminalGroup);
        Setting(Group(appearance, Strings.Typography), size, Strings.FontSize, "\uE8E9");
        var scroll = Group(input, Strings.Scrolling);
        Setting(scroll, rightClick, Strings.RightClick, "\uE77F");
        rightClick.Items.Add(Strings.OpenMenu);
        rightClick.Items.Add(Strings.CopyOrPaste);
        AutomationProperties.SetHelpText(rightClick, Strings.RightClickHint);
        ToolTipService.SetToolTip(rightClick, Strings.RightClickHint);
        Setting(scroll, autoCopy, Strings.CopyOnSelect, "\uE8C8");
        Setting(scroll, tmuxScroll, Strings.TmuxScroll, "\uE8CB", Strings.TmuxScrollHint);
        var tabs = Group(input, Strings.Sessions);
        Setting(tabs, shellChoice, Strings.DefaultShell, "\uE710", Strings.DefaultHint);
        Setting(tabs, folders, Strings.StartAt, "\uE8B7");
        Setting(tabs, restoreWindow, Strings.RestoreWindow, "\uE777");
        Setting(tabs, ask, Strings.Ask, "\uE711");
        Setting(tabs, folderMenu, Strings.DirectoryMenu, "\uE8B7", Strings.OpenDirectory);
        RefreshFolderMenu();
        folderMenu.Toggled += (_, _) =>
        {
            if (changingMenu || FolderMenu.Set(folderMenu.IsOn)) return;
            RefreshFolderMenu();
            Report("storage", "write");
        };
        foreach (var name in Strings.Themes) themes.Items.Add(name);
        foreach (var name in Strings.Folders) folders.Items.Add(name);
        themes.SelectionChanged += (_, _) =>
        {
            if (loading || themes.SelectedIndex < 0) return;
            ApplyTheme();
            Save("theme", themeIds[themes.SelectedIndex]);
        };
        transparent.Toggled += (_, _) =>
        {
            if (loading) return;
            RetryMaterial();
            ApplyTheme();
            UpdateMaterialControls();
            Resize(true);
            Save("transparent", transparent.IsOn);
        };
        size.ValueChanged += (_, e) =>
        {
            if (!loading) ChangeFont(double.IsNaN(e.NewValue) ? font : (int)Math.Round(e.NewValue * 2));
        };
        shellChoice.SelectionChanged += (_, _) =>
        {
            ToolTipService.SetToolTip(shellChoice, (shellChoice.SelectedItem as ComboBoxItem)?.Content);
            int index = shellChoice.SelectedIndex;
            if (!loading && index >= 0 && index < defaultChoices.Count && defaultChoices[index] is { } choice)
                SetDefault(choice);
        };
        folders.SelectionChanged += (_, _) => Save("newTabAtHome", folders.SelectedIndex == 1);
        restoreWindow.Toggled += (_, _) => Save("restoreWindow", restoreWindow.IsOn);
        ask.Toggled += (_, _) => Save("confirmClose", ask.IsOn);
        bool relabeling = false;
        autoCopy.Toggled += (_, _) =>
        {
            // The direct action always pastes when selection already copies.
            int selected = rightClick.SelectedIndex;
            relabeling = true;
            rightClick.Items[1] = autoCopy.IsOn ? Strings.Paste : Strings.CopyOrPaste;
            rightClick.SelectedIndex = selected;
            relabeling = false;
            Save("copyOnSelect", autoCopy.IsOn);
        };
        tmuxScroll.Toggled += (_, _) => Save("tmuxScroll", tmuxScroll.IsOn);
        rightClick.SelectionChanged += (_, _) =>
        {
            if (!relabeling && rightClick.SelectedIndex >= 0)
                Save("rightClickPaste", rightClick.SelectedIndex == 1);
        };
        placement.Tick += (_, _) => SaveBounds();
        fontDelay.Tick += (_, _) => SaveFont();
    }

    internal void MeasurePreview(double scale)
    {
        // The sample has three lines of up to 36 cells. Leave room for the cursor.
        const uint cols = 37;
        uint dpi = (uint)Math.Round(96 * scale);
        if (!host.Check(Native.moke_measure(dpi, cols, 3, (uint)font, out var pixels))) return;
        double available = Math.Round(preview.ActualWidth * scale);
        if (available < pixels.Width && available > 0)
        {
            // Let the terminal wrap at large font sizes in narrow windows.
            if (!host.Check(Native.moke_measure(dpi, 1, 3, (uint)font, out var single))) return;
            double cell = (pixels.Width - single.Width) / (cols - 1.0);
            uint fit = (uint)Math.Max(2, 1 + Math.Floor((available - single.Width) / cell));
            uint rows = 3 * ((cols + fit - 1) / fit);
            if (!host.Check(Native.moke_measure(dpi, fit, rows, (uint)font, out pixels))) return;
        }
        preview.Height = pixels.Height / scale;
    }

    private static StackPanel Group(StackPanel page, string title)
    {
        page.Children.Add(new TextBlock
        {
            Text = title, Style = StyleFor("BodyStrongTextBlockStyle"),
            Margin = new Thickness(0, page.Children.Count > 1 ? 24 : 16, 0, 8)
        });
        var group = new StackPanel { Spacing = 4 };
        page.Children.Add(group);
        return group;
    }

    private Grid Setting(StackPanel group, Control control, string title, string glyph, string hint = "")
        => Setting(group, control, title, new FontIcon { Glyph = glyph, FontSize = 16 }, hint);

    private Grid Setting(StackPanel group, Control control, string title, FrameworkElement icon, string hint = "")
    {
        AutomationProperties.SetName(control, title);
        AutomationProperties.SetHelpText(control, hint);
        var row = new Grid { Style = StyleFor("PreferenceRowStyle"), ColumnSpacing = 16 };
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        row.ColumnDefinitions.Add(new ColumnDefinition());
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        // Align each child to the same center. Only a wrapped field needs
        // space in the second row.
        row.RowDefinitions.Add(new RowDefinition());
        row.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        icon.VerticalAlignment = VerticalAlignment.Center;
        row.Children.Add(icon);
        var info = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Spacing = 2 };
        var caption = new TextBlock { Text = title, Style = StyleFor("BodyTextBlockStyle"), TextWrapping = TextWrapping.Wrap };
        info.Children.Add(caption);
        TextBlock? note = null;
        if (hint.Length > 0)
        {
            note = new TextBlock { Text = hint, Style = StyleFor("PreferenceNote") };
            info.Children.Add(note);
            notes[control] = note;
        }
        Grid.SetColumn(info, 1);
        control.VerticalAlignment = VerticalAlignment.Center;
        control.HorizontalAlignment = HorizontalAlignment.Right;
        Grid.SetColumn(control, 2);
        static double NaturalWidth(TextBlock text)
        {
            var probe = new TextBlock { Text = text.Text, FontFamily = text.FontFamily, FontSize = text.FontSize, Language = text.Language };
            probe.Measure(new Windows.Foundation.Size(double.PositiveInfinity, double.PositiveInfinity));
            return probe.DesiredSize.Width;
        }
        // Keep short titles beside their controls. When even the label or a
        // two-line hint no longer fits, place the field below the full label.
        double measuredScale = 0, titleWidth = 0, noteWidth = 0;
        void Fit(object sender, SizeChangedEventArgs args)
        {
            if (row.ActualWidth <= 0 || control.ActualWidth <= 0) return;
            if (measuredScale != system.TextScaleFactor)
            {
                measuredScale = system.TextScaleFactor;
                titleWidth = NaturalWidth(caption);
                noteWidth = note == null ? 0 : NaturalWidth(note) / 2;
            }
            double line = row.ActualWidth - row.Padding.Left - row.Padding.Right -
                row.BorderThickness.Left - row.BorderThickness.Right -
                icon.ActualWidth - row.ColumnSpacing;
            double inline = line - row.ColumnSpacing - Math.Max(titleWidth, note?.Visibility == Visibility.Visible ? noteWidth : 0);
            if (control == shellChoice || control == folders)
                control.MaxWidth = Math.Max(control.MinWidth, line);
            bool below = inline < control.ActualWidth;
            if (below == (Grid.GetRow(control) == 1)) return;
            control.HorizontalAlignment = below ? HorizontalAlignment.Left : HorizontalAlignment.Right;
            Grid.SetRow(control, below ? 1 : 0);
            Grid.SetColumn(control, below ? 1 : 2);
            Grid.SetColumnSpan(control, below ? 2 : 1);
            Grid.SetColumnSpan(info, below ? 2 : 1);
            row.RowSpacing = below ? 8 : 0;
        }
        row.SizeChanged += Fit;
        control.SizeChanged += Fit;
        row.Children.Add(info);
        row.Children.Add(control);
        group.Children.Add(row);
        return row;
    }

    // The line below a title that only says something at times.
    private void Note(Control control, string text)
    {
        if (!notes.TryGetValue(control, out var note)) return;
        note.Text = text;
        note.Visibility = text.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
        AutomationProperties.SetHelpText(control, text);
    }

    private Storyboard? entrance;
    private enum PageMotion { None, Fade, Forward, Back }

    // Page entry only. The terminal, credential prompts and list refreshes
    // have their own timing and must remain immediately available.
    private void EnterPage(FrameworkElement page, PageMotion motion = PageMotion.Fade)
    {
        entrance?.Stop();
        entrance = null;
        if (!system.AnimationsEnabled || motion == PageMotion.None) return;
        Timeline transition = motion == PageMotion.Fade
            ? new FadeInThemeAnimation()
            : new RepositionThemeAnimation
            {
                FromHorizontalOffset = motion == PageMotion.Forward ? page.ActualWidth : -page.ActualWidth
            };
        Storyboard.SetTarget(transition, page);
        entrance = new Storyboard { Children = { transition } };
        entrance.Begin();
    }

    private bool ShowsAbout => settings && ReferenceEquals(options.Content, about);

    private Button CurrentSettingsButton => ReferenceEquals(options.Content, about) ? aboutButton :
        ReferenceEquals(options.Content, backups) ? backupButton :
        ReferenceEquals(options.Content, input) ? inputButton : appearanceButton;

    private void RefreshFolderMenu()
    {
        changingMenu = true;
        try { folderMenu.IsOn = FolderMenu.Enabled(); }
        finally { changingMenu = false; }
    }

    private void Settings(StackPanel page, string? reportId = null)
    {
        if (host.Closing || modal) return;
        if (ShowsBackups && page == backups) { BackToBackupList(); return; }
        if (DeferHostLeave(() => Settings(page, reportId))) return;
        if (ReferenceEquals(page, input)) RefreshFolderMenu();
        bool entering = !settings;
        if (entering)
        {
            expandOnce = false;
            view.SetFocus(false);
            SetSettingsVisible(true);
        }
        options.Content = page;
        options.ChangeView(null, 0, null, true);
        void Select(Button button, Border highlight)
        {
            bool selected = button == CurrentSettingsButton;
            button.Style = StyleFor(selected ? "SelectedPreferencePage" : "SubtleButtonStyle");
            highlight.Visibility = selected ? Visibility.Visible : Visibility.Collapsed;
        }
        Select(appearanceButton, appearanceHighlight);
        Select(inputButton, inputHighlight);
        Select(backupButton, backupHighlight);
        Select(aboutButton, aboutHighlight);
        if (page == backups) StartBackupPage();
        if (page == about) ShowAbout(reportId);
        UpdateHeader();
        Root.UpdateLayout();
        if (!Bind(null, sample: page == appearance, pause: true))
            RetryBinding(() => { if (settings && ReferenceEquals(options.Content, page)) Bind(null, sample: page == appearance, pause: true); });
        if (entering) EnterPage(navigation);
        (entering ? SettingsBack : CurrentSettingsButton).Focus(FocusState.Programmatic);
    }

    // Hide the whole split view. Its selected page, editor and pane preference
    // remain the source of truth while the settings pages change.
    private void SetSettingsVisible(bool show)
    {
        Preferences.Visibility = show ? Visibility.Visible : Visibility.Collapsed;
        WatchNetworks();
        SettingsBack.Visibility = Preferences.Visibility;
        Workspace.Visibility = Tools.Visibility = show ? Visibility.Collapsed : Visibility.Visible;
        // The window or font may have changed while the terminal was hidden.
        if (!show) Root.UpdateLayout();
        Layout(Root.ActualWidth);
        UpdateStrip();
    }

    private void BackFromSettings()
    {
        if (!settings || host.Closing || modal) return;
        if (ShowsBackups && (BackToBackupList() || DeferBackupLeave(BackFromSettings))) return;
        if (!browsing && current == null && remoteEnabled)
        {
            ShowHosts();
            return;
        }
        var previous = pageFocus;
        var row = browsing ? null : current;
        if (Splits && row != null)
        {
            SetSettingsVisible(false);
            if (!Switch(row)) return;
        }
        else
        {
            if (!Bind(row)) { RetryBinding(BackFromSettings); return; }
            SetSettingsVisible(false);
        }
        UpdateHeader();
        Root.UpdateLayout();
        if (row == null && !browsing) Add.Focus(FocusState.Programmatic);
        else if (!RestoreControl(previous))
        {
            if (browsing) FocusHosts();
            else FocusTerminal();
        }
    }

    private void Save(string key, JsonNode? value, Action<JsonElement>? complete = null) =>
        Save(new JsonObject { [key] = value }, complete);

    // The answer to a saved change holds all settings as they are after it.
    private void Save(JsonObject patch, Action<JsonElement>? complete = null)
    {
        if (loading || (host.Closing && host.Phase != ClosePhase.Preparing)) return;
        if (!host.Send("set", args: new() { ["patch"] = patch }, complete: result =>
        {
            Report("settings", result.Ok() ? "" : result.Str("code") is "busy" or "closed" ? "" : "write");
            complete?.Invoke(result);
        })) complete?.Invoke(default);
    }

    private void ApplyTheme()
    {
        Frame.RequestedTheme = themes.SelectedIndex switch { 1 => ElementTheme.Light, 2 => ElementTheme.Dark, _ => ElementTheme.Default };
        UpdateBackdrop();
    }

    private void ChangeFont(int halfPoints)
    {
        int previous = font;
        font = Math.Clamp(halfPoints, 12, 72);
        size.Value = font / 2.0;
        if (previous == font) return;
        Layout(Root.ActualWidth);
        Resize();
        fontDelay.Stop();
        fontDelay.Start();
    }

    private void SaveFont()
    {
        if (!fontDelay.IsEnabled) return;
        fontDelay.Stop();
        Save("font", font);
    }

    // An error in here must not keep the window from opening. What it is about stays as it is by default.
    private static bool Attempt(Action restore)
    {
        try { restore(); }
        catch (Exception e)
        {
            Native.OutputDebugString($"Restore {e.GetType().Name} {e.HResult}\n");
            return false;
        }
        return true;
    }

    private void Restore(JsonElement data)
    {
        Attempt(() => RestoreAppearance(data));
        Attempt(() => RestoreInput(data));
        Attempt(() => RestoreColors(data));
        Attempt(() => RestoreUpdates(data));
        Attempt(ApplyTheme);
        if (!Attempt(() => Place(data.Field("window")))) Attempt(() => Place(default));
        loading = false;
    }

    private void RestoreAppearance(JsonElement data)
    {
        sidebarWidth = Math.Clamp(data.Int("sidebarWidth", 248), 200, 360);
        RestoreFiles(data);
        collapsed = data.Flag("collapsed");
        RestoreTheme(data);
        SetUpMaterial(data);
    }

    private void RestoreTheme(JsonElement data)
    {
        font = data.Int("font", 21);
        if (font == 0) font = 21;
        size.Value = font / 2.0;
        themes.SelectedIndex = Math.Max(0, Array.IndexOf(themeIds, data.Str("theme")));
        transparent.IsOn = data.Field("transparent").ValueKind != JsonValueKind.False;
    }

    private void RestoreInput(JsonElement data)
    {
        restoreWindow.IsOn = data.Field("restoreWindow").ValueKind != JsonValueKind.False;
        ask.IsOn = data.Field("confirmClose").ValueKind != JsonValueKind.False;
        rightClick.SelectedIndex = data.Flag("rightClickPaste") ? 1 : 0;
        autoCopy.IsOn = data.Flag("copyOnSelect");
        tmuxScroll.IsOn = data.Field("tmuxScroll").ValueKind != JsonValueKind.False;
        folders.SelectedIndex = data.Flag("newTabAtHome") ? 1 : 0;
        defaultId = savedDefault = OpenChoice.Read(data.Field("defaultShell"));
        defaultHostName = data.Str("defaultHostName");
    }

    private void Place(JsonElement bounds)
    {
        uint dpi = Native.GetDpiForWindow(hwnd);
        int Px(int dip) => (int)((dip * dpi + 48) / 96);
        var saved = (X: bounds.Int("x"), Y: bounds.Int("y"), Width: bounds.Int("width"), Height: bounds.Int("height"));
        bool restoring = saved.Width > 0 && saved.Height > 0;
        var area = Native.WorkArea(hwnd, restoring ? saved : null);
        uint Move((int X, int Y, int Width, int Height) placed)
        {
            var rect = new RectInt32(placed.X, placed.Y, placed.Width, placed.Height);
            AppWindow.MoveAndResize(rect);
            normal = rect;
            return Native.GetDpiForWindow(hwnd);
        }

        if (restoring) WindowLayout.Restore(area, saved, dpi, Move);
        else
        {
            host.Check(Native.moke_measure(dpi, 120, 30, (uint)font, out var initial));
            int width = Px(sidebarWidth + 1) + (int)initial.Width;
            int height = WindowLayout.CaptionPixels(AppWindow.TitleBar.Height, dpi / 96.0) + Px(1) + (int)initial.Height;
            AppWindow.ResizeClient(new SizeInt32(Math.Max(1, Math.Min(width, area.Width - Px(32))),
                Math.Max(1, Math.Min(height, area.Height - Px(40)))));
            // Include the frame added by ResizeClient when centering.
            var size = AppWindow.Size;
            Move(WindowLayout.Placement(area, size.Width, size.Height, null, dpi));
        }
        maximized = restoring && bounds.Flag("maximized");
    }

    private void RememberBounds()
    {
        if (loading || endingSession || keys == null || host.Closing || Native.IsIconic(hwnd) != 0) return;
        maximized = Native.IsZoomed(hwnd) != 0;
        if (!maximized) normal = new RectInt32(AppWindow.Position.X, AppWindow.Position.Y, AppWindow.Size.Width, AppWindow.Size.Height);
        dirtyBounds = true;
        placement.Stop();
        placement.Start();
    }

    private void SaveBounds()
    {
        placement.Stop();
        if (endingSession || normal is not { } rect || !dirtyBounds) return;
        dirtyBounds = false;
        Save("window", new JsonObject
        {
            ["x"] = rect.X, ["y"] = rect.Y, ["width"] = rect.Width, ["height"] = rect.Height, ["maximized"] = maximized
        });
    }
}
