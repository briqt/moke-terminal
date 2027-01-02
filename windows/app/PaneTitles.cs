// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Runtime.InteropServices;
using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Input;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Windows.Foundation;

namespace MokeTerminal;

internal static unsafe partial class Native
{
    [StructLayout(LayoutKind.Sequential)]
    internal struct PixelPoint { internal int X, Y; }
    [LibraryImport("user32")] internal static partial int GetCursorPos(out PixelPoint point);
    [LibraryImport("user32")] internal static partial int ScreenToClient(nint hwnd, ref PixelPoint point);
}

public sealed partial class PaneView
{
    internal void NamePane(string name, bool announce)
    {
        AutomationProperties.SetName(this, name);
        AutomationProperties.SetName(Terminal, name);
        if (!announce) return;
        AutomationProperties.SetLiveSetting(Terminal, AutomationLiveSetting.Polite);
        (FrameworkElementAutomationPeer.FromElement(Terminal) ?? FrameworkElementAutomationPeer.CreatePeerForElement(Terminal))
            ?.RaiseAutomationEvent(AutomationEvents.LiveRegionChanged);
    }
}

public sealed partial class MainWindow
{
    private readonly Dictionary<ulong, PaneTitle> titles = [];
    private ulong announcedPane;
    private ulong? menuPane, pointerPane;
    private MenuFlyout? paneMenu;
    private bool touchTitles, holdingPointer;
    private long lastCloseClick;

    private void SetupPaneTitles()
    {
        PageContent.SizeChanged += (_, _) => ResizePanes();
        Root.PointerEntered += (_, _) => TrackTitlePointer(touchTitles);
        Root.AddHandler(UIElement.PointerMovedEvent, new PointerEventHandler((_, e) =>
        {
            if (e.Pointer.PointerDeviceType == PointerDeviceType.Mouse && !holdingPointer)
                TrackTitlePointer(false);
        }), true);
        Root.AddHandler(UIElement.PointerPressedEvent, new PointerEventHandler((_, e) =>
        {
            TrackTitlePointer(e.Pointer.PointerDeviceType == PointerDeviceType.Touch);
            holdingPointer = true;
        }), true);
        void Released(object sender, PointerRoutedEventArgs e)
        {
            holdingPointer = false;
            TrackTitlePointer(touchTitles);
        }
        Root.AddHandler(UIElement.PointerReleasedEvent, new PointerEventHandler(Released), true);
        Root.AddHandler(UIElement.PointerCaptureLostEvent, new PointerEventHandler(Released), true);
        Root.PointerExited += (_, _) => TrackTitlePointer(touchTitles);
        var source = InputNonClientPointerSource.GetForWindowId(AppWindow.Id);
        source.PointerMoved += (_, _) => TrackTitlePointer(false);
        source.PointerExited += (_, _) => TrackTitlePointer(touchTitles);
    }

    // Non-client caption space belongs to the window. Include it in hover
    // tracking without claiming its clicks or the system drag gesture.
    private ulong? PointerOwner()
    {
        if (!active || offTerminal || expandOnce || Root.XamlRoot == null || layout == null ||
            Native.GetCursorPos(out var point) == 0 || Native.ScreenToClient(hwnd, ref point) == 0) return null;
        double scale = layout.Scale;
        var origin = PageContent.TransformToVisual(Root).TransformPoint(default);
        int x = point.X - (int)Math.Round(origin.X * scale);
        int y = point.Y - (int)Math.Round(origin.Y * scale);
        if (point.Y < 0 || y < 0 && (layout.Separate || point.X < AppWindow.TitleBar.LeftInset + Tools.Width * scale ||
            point.X >= Root.ActualWidth * scale - AppWindow.TitleBar.RightInset)) return null;
        foreach (var (id, rect) in layout.Slots)
            if (x >= rect.Left && x < rect.Right && (rect.Top < 0 || y >= rect.Top) && y < rect.Bottom) return id;
        return null;
    }

    private void TrackTitlePointer(bool touch)
    {
        if (holdingPointer || host.Closing || layout == null || offTerminal) return;
        var id = touch ? null : PointerOwner();
        if (touch == touchTitles && id == pointerPane) return;
        pointerPane = id;
        touchTitles = touch;
        UpdatePaneTitles();
    }

    private PaneTitle NewTitle(SessionRow row)
    {
        var title = new PaneTitle(row);
        title.GotFocus += (_, _) => UpdatePaneTitles();
        title.LostFocus += (_, _) => DispatcherQueue.TryEnqueue(UpdatePaneTitles);
        title.Invoked += (action, anchor) =>
        {
            if (!CanArrange || !Alive(row) || Owner(row.Id) == null) return;
            switch (action)
            {
                case "select": Switch(row); break;
                case "zoom": Zoom(row); break;
                case "close":
                    if (Environment.TickCount64 - lastCloseClick <= Native.GetDoubleClickTime()) return;
                    lastCloseClick = Environment.TickCount64;
                    RequestClose(row);
                    break;
                default: ShowPaneMenu(row, anchor, action == "split"); break;
            }
        };
        titles.Add(row.Id, title);
        return title;
    }

    private void ShowPaneMenu(SessionRow row, FrameworkElement anchor, bool splitOnly)
    {
        if (paneMenu != null) return;
        var menu = new MenuFlyout();
        long epoch = navigationEpoch;
        Action? action = null;
        void Choose(Action run) => action = run;
        PaneActions(menu, row, Choose, splitOnly);
        if (!splitOnly)
        {
            if (Owner(row.Id) is { CanFind: true } pane)
            {
                var item = new MenuFlyoutItem { Text = Strings.Find, KeyboardAcceleratorTextOverride = "Ctrl+Shift+F" };
                item.Click += (_, _) => Choose(() => { if (Switch(row)) pane.OpenFind(); });
                menu.Items.Add(item);
            }
            row.AddTerminalActions(menu, Choose);
        }
        if (menu.Items.Count == 0) return;
        menuPane = row.Id;
        paneMenu = menu;
        menu.Closed += (_, _) =>
        {
            menuPane = null;
            paneMenu = null;
            UpdatePaneTitles();
            if (!CanArrange || !Alive(row) || epoch != navigationEpoch) return;
            FocusTerminal();
            action?.Invoke();
        };
        UpdatePaneTitles();
        menu.ShowAt(anchor);
    }

    private void UpdatePaneTitles()
    {
        if (!Splits || host.Closing || Root.XamlRoot == null) return;
        bool display = !offTerminal && current != null && revealing == null;
        Heading.Visibility = display && layout?.Separate == true ? Visibility.Visible : Visibility.Collapsed;
        foreach (var (id, title) in titles.ToArray())
        {
            if (display && Owner(id) != null && Alive(title.Row)) continue;
            if (menuPane == id) paneMenu?.Hide();
            (title.Parent as Canvas)?.Children.Remove(title);
            titles.Remove(id);
        }
        ScheduleCaptionHits();
        bool mark = display && layout != null && current != null &&
            layout.Slots.TryGetValue(current.Id, out var selectedSlot) && selectedSlot.Top < 0;
        ActiveCaption.Visibility = mark ? Visibility.Visible : Visibility.Collapsed;
        if (!display || current is not { } selected) return;
        var tab = tabs.Get(selected.Id);
        var visible = panes.Where(p => p.Bound != 0 && p.Session != null && Alive(p.Session)).ToArray();
        var keys = titles.Values.FirstOrDefault(t => t.Keyboard)?.Row.Id;
        var shown = Native.Layout(new()
        {
            ["ask"] = "paneButtons", ["views"] = new JsonArray([.. visible.Select(p => (JsonNode)p.Bound)]),
            ["foreground"] = active, ["current"] = selected.Id, ["menu"] = menuPane,
            ["pointer"] = pointerPane, ["touch"] = touchTitles, ["keyboard"] = keys,
            ["reader"] = AutomationPeer.ListenerExists(AutomationEvents.AutomationFocusChanged)
        }).Field("views");
        var buttons = shown.ValueKind == JsonValueKind.Array
            ? shown.EnumerateArray().Select(id => id.GetUInt64()).ToHashSet() : [];
        double scale = Root.XamlRoot.RasterizationScale;
        double start = PageContent.TransformToVisual(Root).TransformPoint(default).X;
        double end = Root.ActualWidth - AppWindow.TitleBar.RightInset / scale - FileToolWidth -
            (FindButton.Visibility == Visibility.Visible ? FindButton.Width + 8 : 0);
        var paper = PaperBrush();
        foreach (var pane in visible)
        {
            var row = pane.Session!;
            var title = titles.GetValueOrDefault(row.Id) ?? NewTitle(row);
            var rect = layout?.Slots.GetValueOrDefault(row.Id) ??
                new PaneRect(0, -1, (int)Math.Round(PageContent.ActualWidth * scale), 0);
            bool top = title.Top = rect.Top < 0;
            var layer = top ? CaptionLayer : PaneLayer;
            if (title.Parent != layer)
            {
                (title.Parent as Canvas)?.Children.Remove(title);
                layer.Children.Add(title);
            }
            double left = rect.Left / scale;
            double width = rect.Width / scale;
            double x = top ? Math.Max(start + left, Tools.Width + Tools.Margin.Left) : left;
            title.Width = top ? Math.Max(0, Math.Min(start + left + width, end) - x) : width;
            title.Height = top ? TitleHeight.Height.Value : layout!.Strip / scale;
            Canvas.SetLeft(title, x);
            Canvas.SetTop(title, top ? 0 : rect.Top / scale);
            bool multiple = tab is { Views.Length: > 1 };
            double pad = layout == null ? 14 : layout.PadWidth / (2 * scale);
            var name = title.Present(width, pad, row == selected, multiple, tab?.Zoom == row.Id,
                buttons.Contains(row.Id), accessibility.HighContrast, paper);
            if (top && row == selected)
            {
                // Reserve system controls for text and buttons only. The
                // non-interactive top edge spans the complete pane.
                ActiveCaption.Margin = new Thickness(start + left, 0, 0, 0);
                ActiveCaption.Width = width;
            }
            if (tab is { Views.Length: > 1 })
                name = Strings.PaneName(name, Array.IndexOf(tab.Views, row.Id) + 1, tab.Views.Length);
            pane.NamePane(name, row == selected && announcedPane != selected.Id);
        }
        announcedPane = selected.Id;
    }
}
