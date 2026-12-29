// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Media;
using Windows.UI.ViewManagement;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private string schemeDark = "default", schemeLight = "default_light";

    private void RestoreColors(JsonElement data)
    {
        if (data.Str("schemeDark") is { Length: > 0 } dark) schemeDark = dark;
        if (data.Str("schemeLight") is { Length: > 0 } light) schemeLight = light;
    }

    // The terminals follow on their own thread, also those out of sight. The
    // sessions of a new window wait until its theme applies, see Start.
    private void ShowAppearance()
    {
        if (host.Closing) return;
        CaptionColors();
        UpdateBackdrop();
        ShowPaper();
        if (keys == null) return;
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
    private void ShowPaper() => TerminalPaper.Background = accessibility.HighContrast
        ? new SolidColorBrush(system.UIElementColor(UIElementType.Window))
        : Brush(SchemeColors(Root.ActualTheme == ElementTheme.Light ? schemeLight : schemeDark)[17]);
}
