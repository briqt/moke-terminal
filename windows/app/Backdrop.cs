// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using Microsoft.UI.Composition;
using Microsoft.UI.Composition.SystemBackdrops;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Media;
using WinRT;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private MicaController? mica;
    private SystemBackdropConfiguration? backdropConfig;

    private void UpdateBackdrop()
    {
        if (host.Closing) return;
        Chrome.Visibility = Visibility.Visible;
        if (!transparent.IsOn || accessibility.HighContrast || !MicaController.IsSupported())
        {
            mica?.Dispose();
            mica = null;
            backdropConfig = null;
            return;
        }

        // Use the same frame color when composition falls back to a solid fill.
        try
        {
            bool light = Frame.ActualTheme == ElementTheme.Light;
            var baseColor = ((SolidColorBrush)Chrome.Background).Color;
            backdropConfig ??= new SystemBackdropConfiguration { IsInputActive = active };
            backdropConfig.Theme = light ? SystemBackdropTheme.Light : SystemBackdropTheme.Dark;
            if (mica == null)
            {
                mica = new MicaController();
                mica.SetSystemBackdropConfiguration(backdropConfig);
                if (!mica.AddSystemBackdropTarget(this.As<ICompositionSupportsSystemBackdrop>()))
                {
                    mica.Dispose();
                    mica = null;
                    return;
                }
            }
            mica.FallbackColor = mica.TintColor = baseColor;
            mica.TintOpacity = light ? 0.84f : 0.93f;
            mica.LuminosityOpacity = 1;
            Chrome.Visibility = Visibility.Collapsed;
        }
        catch (Exception ex)
        {
            Native.OutputDebugString($"Window backdrop unavailable {ex.HResult}\n");
            mica?.Dispose();
            mica = null;
        }
    }
}
