// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using Windows.System;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private Native.Pointer? overPanel;

    private void TrackLink(Native.Pointer? position)
    {
        var old = overPanel;
        overPanel = position;
        if (!attached || host.Closing) return;
        var next = position ?? default;
        if ((next.Modifiers & 8) == 0 && ((old?.Modifiers ?? 0) & 8) == 0) return;
        next.Action = 5;
        next.Button = 0;
        Native.moke_pointer(host.Handle, bound, next);
    }

    private void LinkModifier(bool down)
    {
        if (overPanel is not { } p || (down && button != 0)) return;
        p.Modifiers = down ? p.Modifiers | 8u : p.Modifiers & ~8u;
        TrackLink(p);
    }

    private async void OpenLink(ulong view, string? target)
    {
        if (view != bound || !active || host.Closing || offTerminal || modal ||
            !Uri.TryCreate(target, UriKind.Absolute, out var uri) || uri.Scheme is not ("http" or "https")) return;
        try { await Launcher.LaunchUriAsync(uri); }
        catch (Exception) { } // The system may have no registered handler.
    }
}
