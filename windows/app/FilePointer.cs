// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using Microsoft.UI.Input;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Data;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Windows.Foundation;
using Windows.System;

namespace MokeTerminal;

public sealed partial class FileInspector
{
    private sealed record Press(uint Id, Point Start, double Scroll, bool Extend, ulong Revision);
    private Press? press;

    private void SetupPointerSelection()
    {
        Files.AddHandler(PointerPressedEvent, new PointerEventHandler((_, e) =>
        {
            var p = e.GetCurrentPoint(Files);
            if (Busy || e.Pointer.PointerDeviceType != PointerDeviceType.Mouse || !p.Properties.IsLeftButtonPressed) return;
            for (var at = e.OriginalSource as DependencyObject; at != null && at != Files; at = VisualTreeHelper.GetParent(at))
                if (at is ScrollBar || at == Up) return;
            press = new(e.Pointer.PointerId, p.Position, scroller?.VerticalOffset ?? 0, Down(VirtualKey.Control), listing.Revision);
        }), true);
        Files.AddHandler(PointerMovedEvent, new PointerEventHandler((_, e) =>
        {
            if (press is not { } down || down.Id != e.Pointer.PointerId) return;
            var p = e.GetCurrentPoint(Files);
            if (!p.Properties.IsLeftButtonPressed || down.Revision != listing.Revision)
            {
                EndPointerSelection();
                return;
            }
            double x = Math.Clamp(p.Position.X, 0, Files.ActualWidth);
            double y = Math.Clamp(p.Position.Y, 0, Files.ActualHeight);
            if (SelectionArea.Visibility != Visibility.Visible)
            {
                if (Math.Abs(x - down.Start.X) < 5 && Math.Abs(y - down.Start.Y) < 5) return;
                if (!Files.CapturePointer(e.Pointer)) return;
                Command("interaction", new() { ["reason"] = "drag", ["active"] = true });
                SelectionArea.Visibility = Visibility.Visible;
            }
            e.Handled = true;
            double top = Math.Clamp(down.Start.Y + down.Scroll - (scroller?.VerticalOffset ?? 0), 0, Files.ActualHeight);
            Microsoft.UI.Xaml.Controls.Canvas.SetLeft(SelectionArea, Math.Min(x, down.Start.X));
            Microsoft.UI.Xaml.Controls.Canvas.SetTop(SelectionArea, Math.Min(y, top));
            SelectionArea.Width = Math.Abs(x - down.Start.X);
            SelectionArea.Height = Math.Abs(y - top);
        }), true);
        Files.AddHandler(PointerReleasedEvent, new PointerEventHandler((_, e) =>
        {
            if (press is not { } down || down.Id != e.Pointer.PointerId) return;
            if (SelectionArea.Visibility == Visibility.Visible && down.Revision == listing.Revision)
            {
                e.Handled = true;
                double start = down.Start.Y + down.Scroll - HeaderHeight;
                double end = e.GetCurrentPoint(Files).Position.Y + (scroller?.VerticalOffset ?? 0) - HeaderHeight;
                int first = Math.Max(0, (int)Math.Floor(Math.Min(start, end) / 32));
                int last = Math.Min(keys.Length - 1, (int)Math.Floor(Math.Max(start, end) / 32));
                if (!down.Extend && keys.Length > 0) Files.DeselectRange(EntireList());
                if (last >= first) Files.SelectRange(new ItemIndexRange(first, (uint)(last - first + 1)));
            }
            EndPointerSelection();
        }), true);
        Files.PointerCaptureLost += (_, _) =>
        {
            if (SelectionArea.Visibility == Visibility.Visible) EndPointerSelection();
        };
    }

    private void EndPointerSelection()
    {
        press = null;
        if (SelectionArea.Visibility != Visibility.Visible) return;
        SelectionArea.Visibility = Visibility.Collapsed;
        Files.ReleasePointerCaptures();
        Command("interaction", new() { ["reason"] = "drag", ["active"] = false });
    }
}
