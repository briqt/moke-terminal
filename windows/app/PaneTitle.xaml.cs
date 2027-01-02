// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Windows.Foundation;
using static MokeTerminal.MainWindow;

namespace MokeTerminal;

public sealed partial class PaneTitle : UserControl
{
    internal readonly SessionRow Row;
    internal bool Top;
    private bool multiplePanes;
    internal bool Keyboard => new[] { Caption, Split, Zoom, More, ClosePane }.Any(b => b.FocusState == FocusState.Keyboard);
    internal event Action<string, FrameworkElement>? Invoked;

    internal PaneTitle(SessionRow row)
    {
        InitializeComponent();
        Row = row;
        Icon.Style = StyleFor(row.Remote == null ? "ConsoleIcon" : "HostIcon");
        Describe(Split, Strings.SplitTitle);
        Describe(More, Strings.More);
        Describe(ClosePane, Strings.ClosePane);
        Caption.Click += (_, _) => Invoked?.Invoke("select", Caption);
        Tapped += (_, e) =>
        {
            if (!Top && !e.Handled && !OnButtons(e.GetPosition(Actions).X)) Invoked?.Invoke("select", Caption);
        };
        AddHandler(DoubleTappedEvent, new DoubleTappedEventHandler((_, e) =>
        {
            if (OnButtons(e.GetPosition(Actions).X)) return;
            e.Handled = true;
            Invoked?.Invoke("zoom", Caption);
        }), true);
        RightTapped += (_, e) => { e.Handled = true; Invoked?.Invoke("more", Caption); };
        Caption.KeyDown += (_, e) =>
        {
            if (e.Key != Windows.System.VirtualKey.Application) return;
            e.Handled = true;
            Invoked?.Invoke("more", Caption);
        };
        Split.Click += (_, _) => Invoked?.Invoke("split", Split);
        Zoom.Click += (_, _) => Invoked?.Invoke("zoom", Zoom);
        More.Click += (_, _) => Invoked?.Invoke("more", More);
        ClosePane.Click += (_, _) => Invoked?.Invoke("close", ClosePane);
    }

    private bool OnButtons(double x) => x >= 0 && x < Actions.ActualWidth;

    internal IEnumerable<FrameworkElement> Hits()
    {
        // With only one pane the system keeps the entire caption drag area.
        if (multiplePanes && Caption.ActualWidth > 0) yield return Caption;
        if (Actions.ActualWidth > 0) yield return Actions;
    }

    private static double MeasureText(TextBlock label, string value)
    {
        label.Text = value;
        label.MaxWidth = double.PositiveInfinity;
        label.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
        return label.DesiredSize.Width;
    }

    // pinned reserves space even without pointer hover. Transient controls
    // only clip the trailing end of the already measured text.
    internal string Present(double width, double inset, bool active, bool multiple, bool zoom, bool show,
        bool contrast, Brush paper)
    {
        multiplePanes = multiple;
        var request = PaneLabel(Row);
        request["ask"] = "paneTitle";
        request["width"] = width;
        request["available"] = Width;
        request["directory"] = Row.State.Str("directory");
        request["active"] = active;
        request["multiple"] = multiple;
        request["zoom"] = zoom;
        request["showButtons"] = show;
        var result = Native.Layout(request);
        var captions = result.Field("captions");
        if (captions.ValueKind != JsonValueKind.Array) return Row.Caption;
        var buttons = result.Field("buttons").EnumerateArray().Select(b => b.GetString()).ToArray();
        Split.Visibility = Shown(buttons.Contains("split"));
        More.Visibility = Shown(buttons.Contains("more"));
        Zoom.Visibility = Shown(buttons.Contains("zoom"));
        ClosePane.Visibility = Shown(buttons.Contains("close"));
        ZoomGlyph.Glyph = zoom ? "\uE73F" : "\uE740";
        Describe(Zoom, Strings.ZoomPane(zoom));
        Indicator.BorderThickness = Row.NeedsAttention ? new Thickness(1) : new Thickness(0, active && multiple && !Top ? 2 : 0, 0, 0);
        Boundary.BorderThickness = contrast ? new Thickness(1) : default;
        Paper.Background = Top ? null : paper;
        Wash.Visibility = Shown(!Top && buttons.Length > 0);
        Label.Style = StyleFor(active ? "ActivePaneTitle" : "Subtle");
        double room = Math.Max(0, Width - inset - 8);
        double textLimit = Math.Max(0, room - buttons.Length * 27);
        Caption.Margin = new Thickness(inset, 0, 0, 0);
        Caption.MaxWidth = textLimit;
        double space = Math.Max(0, room - result.Field("pinned").GetArrayLength() * 27 - 24);
        double used = 0;
        foreach (var value in captions.EnumerateArray())
        {
            used = MeasureText(Label, value.GetString() ?? "");
            if (used <= space) break;
        }
        Label.MaxWidth = space;
        Directory.Text = result.Str("directory");
        Directory.MaxWidth = Math.Max(0, space - used - 8);
        Directory.Visibility = Shown(Directory.MaxWidth > 0 && Directory.Text.Length > 0);
        Caption.Clip = new RectangleGeometry { Rect = new Rect(0, 0, textLimit, Height) };
        string name = captions[0].GetString() ?? Row.Caption;
        AutomationProperties.SetName(Caption, name);
        return name;
    }

    private static Visibility Shown(bool visible) => visible ? Visibility.Visible : Visibility.Collapsed;
}
