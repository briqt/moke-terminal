// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Input;
using Windows.System;

namespace MokeTerminal;

public sealed partial class PaneView
{
    private uint button;
    private readonly DispatcherTimer edge = new() { Interval = TimeSpan.FromMilliseconds(45) };
    private Native.Pointer drag;

    private Native.Pointer Pointer(PointerRoutedEventArgs e, uint action)
    {
        var p = e.GetCurrentPoint(Panel);
        var m = e.KeyModifiers;
        var scale = XamlRoot.RasterizationScale;
        return new Native.Pointer
        {
            X = (int)Math.Floor(p.Position.X * scale),
            Y = (int)Math.Floor(p.Position.Y * scale),
            Delta = p.Properties.MouseWheelDelta,
            Action = action,
            Button = button,
            Modifiers = ((m & VirtualKeyModifiers.Shift) != 0 ? 4u : 0u) |
                ((m & VirtualKeyModifiers.Control) != 0 ? 8u : 0u) | ((m & VirtualKeyModifiers.Menu) != 0 ? 16u : 0u)
        };
    }
    private uint clicks;
    private long lastDown;
    private int downX, downY;

    private void Pressed(object sender, PointerRoutedEventArgs e)
    {
        if (!attached || host.Closing || button != 0) return;
        ActivatePane();
        if (!window.OwnsKeyboard(this)) return;
        var p = e.GetCurrentPoint(Panel);
        button = p.Properties.IsLeftButtonPressed ? 1u : p.Properties.IsMiddleButtonPressed ? 2u :
            p.Properties.IsRightButtonPressed ? 3u : 0u;
        if (button == 0) return;
        e.Handled = true;
        Terminal.Focus(FocusState.Pointer);
        RestoreFocus();
        var packet = Pointer(e, 1);
        if (button == 1)
        {
            var now = Environment.TickCount64;
            if (clicks >= 3 || now - lastDown > Native.GetDoubleClickTime() ||
                Math.Abs(packet.X - downX) * 2 > Native.GetSystemMetricsForDpi(36, surface.Last.Dpi) ||
                Math.Abs(packet.Y - downY) * 2 > Native.GetSystemMetricsForDpi(37, surface.Last.Dpi)) clicks = 0;
            lastDown = now;
            downX = packet.X;
            downY = packet.Y;
            packet.Clicks = ++clicks;
        }
        else clicks = 0;
        int status = Native.moke_pointer(host.Handle, bound, packet);
        if (status != 0)
        {
            if (status == Native.Pass && button == 3)
            {
                ShowLinkMenu(p.Position, packet);
            }
            clicks = 0;
            button = 0;
        }
        else Terminal.CapturePointer(e.Pointer);
    }
    private void Moved(object sender, PointerRoutedEventArgs e)
    {
        if (!attached || host.Closing) return;
        // The pointer stack can deliver a move after button-up but before capture loss.
        if (button == 1 && !e.GetCurrentPoint(Panel).Properties.IsLeftButtonPressed)
        {
            edge.Stop();
            return;
        }
        drag = Pointer(e, 0);
        if (button == 0) TrackLink(drag);
        e.Handled = Native.moke_pointer(host.Handle, bound, drag) == 0;
        if (button == 1 && (drag.Y < 0 || drag.Y >= surface.Last.Height)) edge.Start(); else edge.Stop();
    }
    private void Wheel(object sender, PointerRoutedEventArgs e)
    {
        if (attached && !host.Closing && !e.GetCurrentPoint(Panel).Properties.IsHorizontalMouseWheel)
            e.Handled = Native.moke_pointer(host.Handle, bound, Pointer(e, 3)) == 0;
    }
    private void Released(object sender, PointerRoutedEventArgs e)
    {
        if (button == 0 || host.Closing) return;
        Native.moke_pointer(host.Handle, bound, Pointer(e, 2));
        button = 0;
        TrackLink(Pointer(e, 5));
        edge.Stop();
        Terminal.ReleasePointerCapture(e.Pointer);
        e.Handled = true;
    }
    private void LostPointer(object sender, PointerRoutedEventArgs e) => CancelDrag();
    private void CancelDrag()
    {
        if (button != 0 && attached && !host.Closing)
            Native.moke_pointer(host.Handle, bound, new Native.Pointer { Action = 4, Button = button });
        button = 0;
        edge.Stop();
    }
}
