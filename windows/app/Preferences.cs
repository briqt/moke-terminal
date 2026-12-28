// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Windowing;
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
    private readonly ToggleSwitch transparent = SwitchControl(), autoCopy = SwitchControl(), ask = SwitchControl();
    private readonly NumberBox size = new()
    {
        Minimum = 6, Maximum = 36, SmallChange = 0.5, LargeChange = 1,
        SpinButtonPlacementMode = NumberBoxSpinButtonPlacementMode.Inline, Width = 132
    };
    private readonly StackPanel appearance = new(), input = new(), navigation = new() { Spacing = 4 };
    private readonly Button appearanceButton = new(), inputButton = new();
    private readonly Border appearanceHighlight = new(), inputHighlight = new();
    private readonly SwapChainPanel preview = new();
    private readonly ScrollViewer options = new() { IsTabStop = false };
    private readonly UISettings system = new();
    private readonly DispatcherTimer placement = new() { Interval = TimeSpan.FromMilliseconds(300) };
    private static readonly string[] themeIds = ["system", "light", "dark"];
    private bool loading = true;
    private int font = 21;
    private string defaultId = "", savedDefault = "";
    private long defaultRevision, savedRevision;
    private bool defaultPending;
    private readonly DispatcherTimer fontDelay = new() { Interval = TimeSpan.FromMilliseconds(250) };
    private RectInt32? normal;
    private bool maximized, dirtyBounds;

    private static ComboBox Picker() => new() { MinWidth = 168, MaxWidth = 236 };
    private static ToggleSwitch SwitchControl() => new() { MinWidth = 0 };

    private void SetupPreferences()
    {
        var body = new Grid();
        body.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        body.ColumnDefinitions.Add(new ColumnDefinition());
        body.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        body.RowDefinitions.Add(new RowDefinition());
        Preferences.Children.Add(body);
        body.Children.Add(navigation);
        body.Children.Add(options);
        Grid.SetRow(options, 1);
        Grid.SetColumn(options, 1);
        Preferences.SizeChanged += (_, e) =>
        {
            bool small = e.NewSize.Width < 780;
            navigation.Orientation = small ? Orientation.Horizontal : Orientation.Vertical;
            navigation.Width = small ? double.NaN : 212;
            navigation.Margin = new Thickness(4, 12, 4, 0);
            Grid.SetColumnSpan(navigation, small ? 2 : 1);
            Grid.SetRowSpan(navigation, small ? 1 : 2);
            Grid.SetColumn(options, small ? 0 : 1);
            Grid.SetColumnSpan(options, small ? 2 : 1);
            options.Padding = small ? new Thickness(16, 12, 16, 16) : new Thickness(16, 12, 40, 16);
        };
        void Page(Button button, Border selection, StackPanel page, string title, FrameworkElement icon)
        {
            button.Style = StyleFor("Quiet");
            button.MinHeight = 36;
            var item = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 14, Margin = new Thickness(16, 4, 16, 4) };
            item.Children.Add(icon);
            item.Children.Add(new TextBlock { Text = title });
            button.Content = item;
            button.Click += (_, _) => Settings(page == input);
            var row = new Grid();
            selection.Style = StyleFor("ActivePage");
            selection.Child = new Border { Style = StyleFor("SelectionIndicator") };
            row.Children.Add(selection);
            row.Children.Add(button);
            navigation.Children.Add(row);
            page.MaxWidth = 720;
            page.HorizontalAlignment = HorizontalAlignment.Left;
            page.Children.Add(new TextBlock
            {
                Text = title, FontSize = 20, FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
                Margin = new Thickness(0, 0, 0, 12)
            });
        }
        Page(appearanceButton, appearanceHighlight, appearance, Strings.Appearance, new FontIcon { Glyph = "\uE790", FontSize = 16 });
        Page(inputButton, inputHighlight, input, Strings.Input, new ContentControl { Style = StyleFor("ConsoleIcon"), Width = 16, Height = 16 });
        options.SizeChanged += (_, e) =>
        {
            appearance.Width = input.Width = Math.Max(1, e.NewSize.Width - options.Padding.Left - options.Padding.Right);
            if (Root.XamlRoot != null) MeasurePreview(Root.XamlRoot.RasterizationScale);
        };
        AutomationProperties.SetName(preview, Strings.Preview);
        preview.SizeChanged += (_, _) => Resize();
        var sample = new Grid();
        sample.Children.Add(preview);
        sample.Children.Add(previewPlane);
        appearance.Children.Add(new Border { Child = sample, CornerRadius = new CornerRadius(6) });
        var ui = Group(appearance, Strings.Interface);
        Setting(ui, themes, Strings.Theme, new ContentControl { Style = StyleFor("ThemeIcon"), Width = 16, Height = 16 });
        Setting(ui, transparent, Strings.Transparency, "\uE81E", system.AdvancedEffectsEnabled ? "" : Strings.NoTransparency);
        Setting(Group(appearance, Strings.Typography), size, Strings.FontSize, "\uE8E9");
        var scroll = Group(input, Strings.Scrolling);
        Setting(scroll, rightClick, Strings.RightClick, "\uE77F");
        rightClick.Items.Add(Strings.OpenMenu);
        rightClick.Items.Add(Strings.CopyOrPaste);
        AutomationProperties.SetHelpText(rightClick, Strings.RightClickHint);
        ToolTipService.SetToolTip(rightClick, Strings.RightClickHint);
        Setting(scroll, autoCopy, Strings.CopyOnSelect, "\uE8C8");
        var tabs = Group(input, Strings.Sessions);
        Setting(tabs, shellChoice, Strings.DefaultShell, "\uE710", Strings.DefaultHint);
        Setting(tabs, folders, Strings.StartAt, "\uE8B7");
        Setting(tabs, ask, Strings.Ask, "\uE711");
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
            if (!loading && shellChoice.SelectedIndex >= 0 && shellChoice.SelectedIndex <= shells.Count)
                SetDefault(shellChoice.SelectedIndex == 0 ? "" : shells[shellChoice.SelectedIndex - 1].Id);
        };
        folders.SelectionChanged += (_, _) => Save("newTabAtHome", folders.SelectedIndex == 1);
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
        rightClick.SelectionChanged += (_, _) =>
        {
            if (!relabeling && rightClick.SelectedIndex >= 0)
                Save("rightClickPaste", rightClick.SelectedIndex == 1);
        };
        placement.Tick += (_, _) => SaveBounds();
        fontDelay.Tick += (_, _) => SaveFont();
    }

    private void MeasurePreview(double scale)
    {
        // The sample has three lines of up to 36 cells. Leave room for the cursor.
        const uint cols = 37;
        uint dpi = (uint)Math.Round(96 * scale);
        if (!host.Check(Native.moke_measure(dpi, cols, 3, (uint)font, out var pixels))) return;
        appearance.MaxWidth = Math.Max(720, Math.Ceiling(pixels.Width / scale));
        double available = Math.Min(appearance.Width, appearance.MaxWidth) * scale;
        if (available < pixels.Width && available > 0)
        {
            // Let the terminal wrap at large font sizes in narrow windows.
            if (!host.Check(Native.moke_measure(dpi, 1, 3, (uint)font, out var single))) return;
            double cell = (pixels.Width - single.Width) / (cols - 1.0);
            uint fit = (uint)Math.Max(2, 1 + Math.Floor((available - single.Width) / cell));
            uint rows = 3 * ((cols + fit - 1) / fit);
            if (!host.Check(Native.moke_measure(dpi, fit, rows, (uint)font, out pixels))) return;
        }
        preview.Height = Math.Ceiling(pixels.Height / scale);
    }

    private static StackPanel Group(StackPanel page, string title)
    {
        page.Children.Add(new TextBlock
        {
            Text = title, FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
            Margin = new Thickness(2, page.Children.Count > 1 ? 18 : 0, 0, 8)
        });
        var group = new StackPanel();
        page.Children.Add(new Border { Style = StyleFor("GroupStyle"), Child = group });
        return group;
    }

    private Grid Setting(StackPanel group, Control control, string title, string glyph, string hint = "")
        => Setting(group, control, title, new FontIcon { Glyph = glyph, FontSize = 16 }, hint);

    private Grid Setting(StackPanel group, Control control, string title, FrameworkElement icon, string hint = "")
    {
        AutomationProperties.SetName(control, title);
        AutomationProperties.SetHelpText(control, hint);
        var row = new Grid
        {
            Style = StyleFor("SettingStyle"), ColumnSpacing = 16,
            BorderThickness = new Thickness(0, group.Children.Count == 0 ? 0 : 1, 0, 0)
        };
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        row.ColumnDefinitions.Add(new ColumnDefinition());
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        row.Children.Add(icon);
        var info = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
        var caption = new TextBlock { Text = title, TextWrapping = TextWrapping.Wrap };
        info.Children.Add(caption);
        TextBlock? note = null;
        if (hint.Length > 0)
        {
            note = new TextBlock { Text = hint, TextWrapping = TextWrapping.Wrap, Style = StyleFor("Subtle") };
            info.Children.Add(note);
        }
        Grid.SetColumn(info, 1);
        FrameworkElement field = control;
        if (control is ToggleSwitch toggle)
        {
            var text = new TextBlock { Text = Strings.Off, VerticalAlignment = VerticalAlignment.Center };
            toggle.OffContent = toggle.OnContent = null;
            toggle.Toggled += (_, _) => text.Text = toggle.IsOn ? Strings.On : Strings.Off;
            var pair = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 10 };
            pair.Children.Add(text);
            pair.Children.Add(toggle);
            field = pair;
        }
        field.VerticalAlignment = VerticalAlignment.Center;
        field.HorizontalAlignment = HorizontalAlignment.Left;
        Grid.SetColumn(field, 2);
        row.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        row.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        static double NaturalWidth(TextBlock text)
        {
            var probe = new TextBlock { Text = text.Text, FontFamily = text.FontFamily, FontSize = text.FontSize };
            probe.Measure(new Windows.Foundation.Size(double.PositiveInfinity, double.PositiveInfinity));
            return probe.DesiredSize.Width;
        }
        // Keep short titles beside their controls. When even the label or a
        // two-line hint no longer fits, place the field below the full label.
        double measuredScale = 0, textWidth = 0;
        void Fit(object sender, SizeChangedEventArgs args)
        {
            if (row.ActualWidth <= 0 || field.ActualWidth <= 0) return;
            if (measuredScale != system.TextScaleFactor)
            {
                measuredScale = system.TextScaleFactor;
                textWidth = Math.Max(NaturalWidth(caption), note == null ? 0 : NaturalWidth(note) / 2);
            }
            double available = row.ActualWidth - row.Padding.Left - row.Padding.Right -
                icon.ActualWidth - 2 * row.ColumnSpacing - field.ActualWidth;
            bool below = available < textWidth;
            if (below == (Grid.GetRow(field) == 1)) return;
            Grid.SetRow(field, below ? 1 : 0);
            Grid.SetColumn(field, below ? 1 : 2);
            Grid.SetColumnSpan(field, below ? 2 : 1);
            Grid.SetColumnSpan(info, below ? 2 : 1);
            row.RowSpacing = below ? 6 : 0;
        }
        row.SizeChanged += Fit;
        field.SizeChanged += Fit;
        row.Children.Add(info);
        row.Children.Add(field);
        group.Children.Add(row);
        return row;
    }

    private Storyboard? entrance;

    // Page entry only. The terminal, credential prompts and list refreshes
    // have their own timing and must remain immediately available.
    private void EnterPage(UIElement page)
    {
        entrance?.Stop();
        entrance = null;
        if (!system.AnimationsEnabled) return;
        var fade = new FadeInThemeAnimation();
        Storyboard.SetTarget(fade, page);
        entrance = new Storyboard { Children = { fade } };
        entrance.Begin();
    }

    private void Settings(bool terminalPage)
    {
        if (host.Closing || modal) return;
        DismissSidebar();
        bool entering = !settings;
        SetFocus(false);
        HostPage.Visibility = Visibility.Collapsed;
        Terminal.Visibility = Visibility.Collapsed;
        Preferences.Visibility = Visibility.Visible;
        options.Content = terminalPage ? input : appearance;
        options.ChangeView(null, 0, null, true);
        appearanceHighlight.Visibility = terminalPage ? Visibility.Collapsed : Visibility.Visible;
        inputHighlight.Visibility = terminalPage ? Visibility.Visible : Visibility.Collapsed;
        UpdateHeader();
        Root.UpdateLayout();
        Bind(terminalPage ? 0 : Native.Preview, terminalPage ? null : preview);
        if (entering) EnterPage(navigation);
        (terminalPage ? inputButton : appearanceButton).Focus(FocusState.Programmatic);
    }

    private void Save(string key, JsonNode? value, Action<bool>? complete = null)
    {
        if (loading || (host.Closing && host.Phase != ClosePhase.Preparing)) return;
        if (!host.Send("set", args: new() { ["patch"] = new JsonObject { [key] = value } }, complete: result =>
        {
            if (!result.Ok()) ShowError("write");
            complete?.Invoke(result.Ok());
        })) complete?.Invoke(false);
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

    private void SetDefault(string id)
    {
        if (host.Closing) return;
        defaultId = id;
        defaultPending = true;
        long revision = ++defaultRevision;
        Save("defaultShell", id == "" ? null : id, ok =>
        {
            if (host.Closing) return;
            if (ok && revision > savedRevision)
            {
                savedDefault = id;
                savedRevision = revision;
            }
            if (revision == defaultRevision) defaultPending = false;
            if (defaultPending || (revision < defaultRevision && (!ok || revision < savedRevision))) return;
            defaultId = savedDefault;
            long displayedRevision = defaultRevision;
            // Rebuild outside SelectionChanged even on synchronous rejection.
            DispatcherQueue.TryEnqueue(() =>
            {
                if (host.Closing || displayedRevision != defaultRevision) return;
                UpdateDefault();
                RefreshShells();
            });
        });
    }

    private void UpdateDefault()
    {
        loading = true;
        shellChoice.Items.Clear();
        shellChoice.Items.Add(Strings.Auto(shells.Find(s => s.Id == catalog.Str("automatic")).Name ?? ""));
        foreach (var shell in shells) shellChoice.Items.Add(shell.Name);
        int i = shells.FindIndex(s => s.Id == defaultId);
        if (defaultId != "" && i < 0)
        {
            shellChoice.Items.Add(new ComboBoxItem { Content = Strings.Unavailable, IsEnabled = false });
            i = shells.Count;
        }
        shellChoice.SelectedIndex = i + 1;
        loading = false;
    }

    private void Restore(JsonElement data)
    {
        sidebarWidth = Math.Clamp(data.Int("sidebarWidth", 248), 200, 360);
        collapsed = data.Flag("collapsed");
        font = data.Int("font", 21);
        if (font == 0) font = 21;
        size.Value = font / 2.0;
        themes.SelectedIndex = Math.Max(0, Array.IndexOf(themeIds, data.Str("theme")));
        transparent.IsOn = data.Field("transparent").ValueKind != JsonValueKind.False;
        SetUpMaterial(data);
        ask.IsOn = data.Field("confirmClose").ValueKind != JsonValueKind.False;
        rightClick.SelectedIndex = data.Flag("rightClickPaste") ? 1 : 0;
        autoCopy.IsOn = data.Flag("copyOnSelect");
        folders.SelectedIndex = data.Flag("newTabAtHome") ? 1 : 0;
        defaultId = savedDefault = data.Str("defaultShell");
        ApplyTheme();
        var bounds = data.Field("window");
        uint dpi = Native.GetDpiForWindow(hwnd);
        int Px(int dip) => (int)((dip * dpi + 48) / 96);
        if (bounds.Int("width") > 0 && bounds.Int("height") > 0)
        {
            var rect = new RectInt32(bounds.Int("x"), bounds.Int("y"), bounds.Int("width"), bounds.Int("height"));
            var area = DisplayArea.GetFromRect(rect, DisplayAreaFallback.Nearest).WorkArea;
            rect.Width = Math.Min(area.Width, Math.Max(Px(440), rect.Width));
            rect.Height = Math.Min(area.Height, Math.Max(Px(360), rect.Height));
            rect.X = Math.Clamp(rect.X, area.X, area.X + area.Width - rect.Width);
            rect.Y = Math.Clamp(rect.Y, area.Y, area.Y + area.Height - rect.Height);
            normal = rect;
            AppWindow.MoveAndResize(rect);
            if (bounds.Flag("maximized") && AppWindow.Presenter is OverlappedPresenter p) p.Maximize();
        }
        else
        {
            var area = DisplayArea.GetFromWindowId(AppWindow.Id, DisplayAreaFallback.Primary).WorkArea;
            host.Check(Native.moke_measure(dpi, 120, 30, (uint)font, out var initial));
            int width = Px(sidebarWidth + 1) + (int)initial.Width;
            int height = WindowLayout.CaptionPixels(AppWindow.TitleBar.Height, dpi / 96.0) + Px(1) + (int)initial.Height;
            AppWindow.ResizeClient(new SizeInt32(Math.Min(width, area.Width - Px(32)), Math.Min(height, area.Height - Px(40))));
        }
        loading = false;
    }

    private void RememberBounds()
    {
        if (loading || keys == null || host.Closing || AppWindow.Presenter is not OverlappedPresenter p ||
            p.State == OverlappedPresenterState.Minimized) return;
        maximized = p.State == OverlappedPresenterState.Maximized;
        if (!maximized) normal = new RectInt32(AppWindow.Position.X, AppWindow.Position.Y, AppWindow.Size.Width, AppWindow.Size.Height);
        dirtyBounds = true;
        placement.Stop();
        placement.Start();
    }

    private void SaveBounds()
    {
        placement.Stop();
        if (normal is not { } rect || !dirtyBounds) return;
        dirtyBounds = false;
        Save("window", new JsonObject
        {
            ["x"] = rect.X, ["y"] = rect.Y, ["width"] = rect.Width, ["height"] = rect.Height, ["maximized"] = maximized
        });
    }
}
