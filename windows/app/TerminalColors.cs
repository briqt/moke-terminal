// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Runtime.InteropServices;
using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Windows.UI.ViewManagement;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    // A pair sets both sides. The rest only have a dark one.
    private sealed record Scheme(string Name, string Dark, string Light);

    // As wide as its longest entry, as it shows none while the list is open.
    private readonly ComboBox schemePicker = new() { MinWidth = 264 };
    private readonly ToggleSwitch highContrast = SwitchControl();
    private readonly List<Scheme?> schemes = [];
    private string schemeDark = "default", schemeLight = "default_light";
    private bool raised, showingColors;
    private long colorChoice;

    private void SetUpColors(StackPanel group)
    {
        Setting(group, schemePicker, Strings.ColorScheme, "\uE790", Strings.SystemColors);
        Setting(group, highContrast, Strings.HighContrast, "\uE7A1", Strings.SystemHighContrast);
        if (Marshal.PtrToStringUTF8(Native.moke_schemes()) is { } list)
        {
            using var catalog = JsonDocument.Parse(list);
            foreach (var pair in catalog.RootElement.GetProperty("pairs").EnumerateArray())
                AddScheme(new(pair.Str("name"), pair.Str("dark"), pair.Str("light")));
            schemes.Add(null);
            schemePicker.Items.Add(new ComboBoxItem { Content = Strings.MoreSchemes, IsEnabled = false });
            foreach (var extra in catalog.RootElement.GetProperty("more").EnumerateArray())
                AddScheme(new(extra.Str("name"), extra.Str("id"), ""));
        }
        schemePicker.SelectionChanged += (_, _) =>
        {
            if (schemePicker.SelectedIndex < 0 || schemes[schemePicker.SelectedIndex] is not { } scheme) return;
            var patch = new JsonObject { ["schemeDark"] = scheme.Dark };
            if (scheme.Light.Length > 0) patch["schemeLight"] = scheme.Light;
            SaveColors(patch);
        };
        highContrast.Toggled += (_, _) => SaveColors(new JsonObject { ["highContrast"] = highContrast.IsOn });
    }

    private void AddScheme(Scheme scheme)
    {
        var row = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 4 };
        row.Children.Add(Sample(scheme.Dark));
        if (scheme.Light.Length > 0) row.Children.Add(Sample(scheme.Light));
        row.Children.Add(new TextBlock
        {
            Text = scheme.Name, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(6, 0, 0, 0)
        });
        var item = new ComboBoxItem { Content = row };
        AutomationProperties.SetName(item, scheme.Name);
        schemes.Add(scheme);
        schemePicker.Items.Add(item);
    }

    private static Border Sample(string id)
    {
        var colors = SchemeColors(id);
        var row = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 2, VerticalAlignment = VerticalAlignment.Center };
        var letters = new TextBlock { Text = "Aa", FontSize = 11, Foreground = Brush(colors[16]), Margin = new Thickness(0, 0, 2, 0) };
        AutomationProperties.SetAccessibilityView(letters, AccessibilityView.Raw);
        row.Children.Add(letters);
        for (int i = 1; i <= 6; i++)
            row.Children.Add(new Border { Width = 4, Height = 10, Background = Brush(colors[i]) });
        return new Border
        {
            Child = row, Height = 20, Padding = new Thickness(5, 0, 5, 0), CornerRadius = new CornerRadius(3),
            Background = Brush(colors[17]),
            // Sets it apart from a list of nearly the same color, dark or light.
            BorderThickness = new Thickness(1), BorderBrush = new SolidColorBrush(Windows.UI.Color.FromArgb(96, 128, 128, 128))
        };
    }

    private void RestoreColors(JsonElement data)
    {
        TakeColors(data);
        ShowColors();
    }

    private void TakeColors(JsonElement data)
    {
        if (data.Str("schemeDark") is { Length: > 0 } dark) schemeDark = dark;
        if (data.Str("schemeLight") is { Length: > 0 } light) schemeLight = light;
        raised = data.Flag("highContrast");
    }

    // Terminals change once this is saved. A choice that was not goes back,
    // unless a later one is on its way.
    private void SaveColors(JsonObject patch)
    {
        if (showingColors) return;
        long choice = ++colorChoice;
        Save(patch, result =>
        {
            if (result.Ok()) TakeColors(result.Field("data"));
            ShowColors(choice == colorChoice);
        });
    }

    private void ShowColors(bool pickers = true)
    {
        if (pickers)
        {
            showingColors = true;
            try
            {
                int pair = schemes.FindIndex(s => s?.Dark == schemeDark && s.Light == schemeLight);
                schemePicker.SelectedIndex = pair >= 0 ? pair : schemes.FindIndex(s => s?.Dark == schemeDark);
                highContrast.IsOn = raised;
            }
            finally { showingColors = false; }
        }
        ShowPaper();
        var chosen = schemes.Find(s => s?.Dark == schemeDark);
        string other = chosen?.Light == schemeLight ? "" : schemes.Find(s => s?.Light == schemeLight)?.Name ?? "";
        Note(schemePicker, accessibility.HighContrast ? Strings.SystemColors : other.Length > 0 ? Strings.LightScheme(other) : "");
        Note(highContrast, accessibility.HighContrast && !raised ? Strings.SystemHighContrast : "");
    }

    // The terminals follow on their own thread, also those out of sight. The
    // sessions of a new window wait until its theme applies, see Start.
    private bool themed;
    private void ShowAppearance()
    {
        if (host.Closing) return;
        CaptionColors();
        UpdateBackdrop();
        ShowColors(false);
        if (!themed) return;
        uint look = accessibility.HighContrast ? 2u : Root.ActualTheme == ElementTheme.Light ? 1u : 0u;
        int status = Native.moke_appearance(host.Handle, look);
        if (status == Native.Busy) DispatcherQueue.TryEnqueue(ShowAppearance);
        else host.Check(status);
    }

    private static unsafe uint[] SchemeColors(string id)
    {
        var colors = new uint[18];
        fixed (uint* data = colors) Native.moke_palette(id, "", data);
        return colors;
    }

    private static SolidColorBrush Brush(uint rgb) => new(Windows.UI.Color.FromArgb(
        255, (byte)(rgb >> 16), (byte)(rgb >> 8), (byte)rgb));

    // Seen until the terminal draws, and along its edge while the window grows.
    private SolidColorBrush PaperBrush() => accessibility.HighContrast
            ? new SolidColorBrush(system.UIElementColor(UIElementType.Window))
            : Brush(SchemeColors(Root.ActualTheme == ElementTheme.Light ? schemeLight : schemeDark)[17]);

    private void ShowPaper()
    {
        var brush = PaperBrush();
        foreach (var pane in panes) pane.SetPaper(brush);
        UpdatePaneTitles();
    }
}
