// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using Microsoft.UI.Composition;
using Microsoft.UI.Composition.SystemBackdrops;
using Microsoft.UI.Xaml;
using WinRT;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private MicaController? mica;
    private SystemBackdropConfiguration? backdropConfig;

    private void UpdateBackdrop()
    {
        if (host.Closing) return;
        if (transparencyNote != null)
        {
            transparencyNote.Visibility = system.AdvancedEffectsEnabled ? Visibility.Collapsed : Visibility.Visible;
            Microsoft.UI.Xaml.Automation.AutomationProperties.SetHelpText(transparent,
                system.AdvancedEffectsEnabled ? "" : Strings.NoTransparency);
        }
        Chrome.Visibility = Visibility.Visible;
        if (!transparent.IsOn || accessibility.HighContrast || !MicaController.IsSupported())
        {
            mica?.Dispose();
            mica = null;
            backdropConfig = null;
            return;
        }

        try
        {
            bool light = Frame.ActualTheme == ElementTheme.Light;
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
            // Let the system choose its tint and respond to power and focus changes.
            Chrome.Visibility = system.AdvancedEffectsEnabled ? Visibility.Collapsed : Visibility.Visible;
        }
        catch (Exception ex)
        {
            Native.OutputDebugString($"Window backdrop unavailable {ex.HResult}\n");
            mica?.Dispose();
            mica = null;
        }
    }
}
