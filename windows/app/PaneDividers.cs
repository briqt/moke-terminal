// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using Microsoft.UI.Input;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Windows.Foundation;

namespace MokeTerminal;

internal sealed partial class DividerGrip : Grid
{
    internal DividerGrip(bool vertical)
    {
        Background = new SolidColorBrush(Microsoft.UI.Colors.Transparent);
        ProtectedCursor = InputSystemCursor.Create(vertical ? InputSystemCursorShape.SizeWestEast : InputSystemCursorShape.SizeNorthSouth);
    }
}

public sealed partial class MainWindow
{
    private sealed record SeparatorDrag(PaneLayout Frame, DividerGrip Grip, int Index, bool Vertical,
        int Start, ulong? Revision, SessionRow Row, uint Pointer);
    private SeparatorDrag? separatorDrag;

    private void CancelSeparator()
    {
        if (separatorDrag is not { } drag) return;
        separatorDrag = null;
        SizeLayer.Children.Clear();
        drag.Grip.ReleasePointerCaptures();
    }

    private static void PlaceAt(Canvas layer, FrameworkElement element, double x, double y, double width, double height)
    {
        Canvas.SetLeft(element, x);
        Canvas.SetTop(element, y);
        element.Width = Math.Max(0, width);
        element.Height = Math.Max(0, height);
        layer.Children.Add(element);
    }

    private static Border Seam() => new() { Style = StyleFor("PaneSeam"), IsHitTestVisible = false };

    private void ShowDividers()
    {
        if (separatorDrag != null) return;
        DividerLayer.Children.Clear();
        CaptionLines.Children.Clear();
        if (layout is not { } frame || offTerminal) return;
        double scale = frame.Scale;
        foreach (var (line, vertical) in frame.Lines)
        {
            double x = line.Left / scale, y = Math.Max(0, line.Top) / scale;
            double w = line.Width / scale, h = line.Bottom / scale - y;
            if (vertical && line.Top < 0)
                PlaceAt(CaptionLines, Seam(), PageContent.TransformToVisual(Root).TransformPoint(default).X + x,
                    0, w, TitleHeight.Height.Value);
            PlaceAt(DividerLayer, Seam(), x, y, w, h);
            var grip = new DividerGrip(vertical);
            if (vertical) PlaceAt(DividerLayer, grip, x + w / 2 - 4, y, 8, h);
            else PlaceAt(DividerLayer, grip, x, y + h / 2 - 4, w, 8);
            grip.PointerPressed += StartSeparator;
            grip.PointerMoved += MoveSeparator;
            grip.PointerReleased += FinishSeparator;
            grip.PointerCaptureLost += (_, _) => { if (separatorDrag?.Grip == grip) CancelSeparator(); };
            grip.DoubleTapped += (_, e) =>
            {
                if (!CanArrange || layout == null || current == null) return;
                int i = DividerAt(layout, e.GetPosition(PageContent));
                if (i < 0) return;
                CancelSeparator();
                var args = layout.Measurements();
                args["divider"] = i;
                EditLayout(current, "equalizePair", args);
                e.Handled = true;
            };
        }
    }

    private static int DividerAt(PaneLayout frame, Point point) => frame.Ask(new()
    {
        ["ask"] = "divider",
        ["point"] = new System.Text.Json.Nodes.JsonArray((int)Math.Floor(point.X * frame.Scale), (int)Math.Floor(point.Y * frame.Scale))
    }).Int("divider", -1);

    private static int AxisPosition(Point point, bool vertical, double scale) =>
        (int)Math.Floor((vertical ? point.X : point.Y) * scale);

    private void StartSeparator(object sender, PointerRoutedEventArgs e)
    {
        if (!CanArrange || separatorDrag != null || layout == null || current == null || sender is not DividerGrip grip) return;
        var point = e.GetCurrentPoint(PageContent);
        if (!point.Properties.IsLeftButtonPressed) return;
        int index = DividerAt(layout, point.Position);
        if (index < 0 || !grip.CapturePointer(e.Pointer)) return;
        bool vertical = layout.Lines[index].Vertical;
        separatorDrag = new(layout, grip, index, vertical, AxisPosition(point.Position, vertical, layout.Scale),
            tabs.Revision, current, e.Pointer.PointerId);
        e.Handled = true;
    }

    private void MoveSeparator(object sender, PointerRoutedEventArgs e)
    {
        if (separatorDrag is not { } drag || drag.Pointer != e.Pointer.PointerId) return;
        e.Handled = true;
        var frame = drag.Frame;
        double scale = frame.Scale;
        int delta = AxisPosition(e.GetCurrentPoint(PageContent).Position, drag.Vertical, scale) - drag.Start;
        SizeLayer.Children.Clear();
        if (delta == 0) return;
        var answer = frame.Ask(new() { ["ask"] = "resize", ["divider"] = drag.Index, ["delta"] = delta });
        if (answer.Field("panes") is not { ValueKind: JsonValueKind.Array } rects) return;
        var guide = PaneRect.Read(answer.Field("dividers")[drag.Index].Field("rect"));
        PlaceAt(SizeLayer, new Border { Style = StyleFor("PaneGuide") },
            guide.Left / scale, Math.Max(0, guide.Top) / scale, guide.Width / scale, (guide.Bottom - Math.Max(0, guide.Top)) / scale);
        foreach (var pane in rects.EnumerateArray())
        {
            var rect = PaneRect.Read(pane.Field("rect"));
            var (cols, rows) = frame.GridSize(rect);
            var label = new TextBlock { Text = $"{cols} × {rows}", Style = StyleFor("StripText") };
            var card = new Grid { Style = StyleFor("NoticeStyle"), Padding = new Thickness(12, 0, 12, 0), Children = { label } };
            card.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
            var slot = frame.Slots[pane.Number("view")];
            PlaceAt(SizeLayer, card, ((slot.Left + slot.Right) / scale - card.DesiredSize.Width) / 2,
                ((slot.Top + frame.Strip + slot.Bottom) / scale - card.DesiredSize.Height) / 2,
                card.DesiredSize.Width, card.DesiredSize.Height);
        }
    }

    private void FinishSeparator(object sender, PointerRoutedEventArgs e)
    {
        if (separatorDrag is not { } drag || drag.Pointer != e.Pointer.PointerId) return;
        e.Handled = true;
        int delta = AxisPosition(e.GetCurrentPoint(PageContent).Position, drag.Vertical, drag.Frame.Scale) - drag.Start;
        CancelSeparator();
        if (delta == 0 || !CanArrange || current != drag.Row || tabs.Revision != drag.Revision) return;
        var args = drag.Frame.Measurements();
        args["divider"] = drag.Index;
        args["delta"] = delta;
        EditLayout(drag.Row, "resize", args);
    }
}
