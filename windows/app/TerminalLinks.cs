// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Windows.Foundation;
using Windows.System;

namespace MokeTerminal;

internal static partial class Strings
{
    internal static string OpenLink => Zh ? "打开链接" : "Open link";
    internal static string CopyLink => Zh ? "复制链接" : "Copy link";
}

public sealed partial class MainWindow
{
    private Native.Pointer? overPanel;
    private readonly MenuFlyoutItem openLink = new() { Text = Strings.OpenLink };
    private readonly MenuFlyoutItem copyLink = new() { Text = Strings.CopyLink };
    private readonly MenuFlyoutSeparator afterLink = new();
    private string menuLink = "";

    private void SetupLinkMenu()
    {
        openLink.Click += (_, _) => menuAction = "openLink";
        copyLink.Click += (_, _) => menuAction = "copyLink";
        menu.Items.Add(openLink);
        menu.Items.Add(copyLink);
        menu.Items.Add(afterLink);
    }

    private void ShowLink(string link, bool opens)
    {
        menuLink = link;
        copyLink.Visibility = afterLink.Visibility = link.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
        openLink.Visibility = link.Length > 0 && opens ? Visibility.Visible : Visibility.Collapsed;
    }

    // The host looks the link up in the picture that was clicked, then the menu opens.
    private void ShowLinkMenu(Point point, Native.Pointer at)
    {
        ulong view = bound;
        long epoch = inputEpoch;
        if (!host.Send("link", view, new() { ["x"] = at.X, ["y"] = at.Y }, result =>
        {
            if (view != bound || epoch != inputEpoch || !active || offTerminal || modal) return;
            var link = result.Field("data").Field("link");
            ShowMenu(point, link.Str("url"), link.Flag("opens"));
        })) ShowMenu(point);
    }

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
