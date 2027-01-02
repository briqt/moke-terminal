// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Windows.System.Power;
using Windows.UI.ViewManagement;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private readonly ToggleSwitch terminalTransparent = SwitchControl();
    private readonly Slider terminalOpacity = new()
    {
        Width = 160, Minimum = 10, Maximum = 100, StepFrequency = 1, Value = 30
    };
    private readonly DispatcherTimer opacityDelay = new() { Interval = TimeSpan.FromMilliseconds(250) };
    private readonly Border previewPlane = new() { IsHitTestVisible = false };
    private readonly TerminalSurface previewSurface;
    private bool materialAvailable, watchingPower;
    private FrameworkElement? opacityRow;

    private void SetUpMaterial(JsonElement data)
    {
        system.AdvancedEffectsEnabledChanged += EffectsChanged;
        if (!data.Flag("drawingSurface")) return;
        materialAvailable = true;
        var group = terminalGroup;
        Setting(group, terminalTransparent, Strings.TerminalTransparent, "\uE81E");
        terminalTransparent.IsOn = data.Flag("terminalTransparent");
        terminalOpacity.Value = data.Int("terminalOpacity", 30);
        var opacityValue = new TextBlock { Text = "100%", VerticalAlignment = VerticalAlignment.Center, TextAlignment = TextAlignment.Right };
        opacityValue.Measure(new Windows.Foundation.Size(double.PositiveInfinity, double.PositiveInfinity));
        opacityValue.MinWidth = opacityValue.DesiredSize.Width;
        AutomationProperties.SetName(terminalOpacity, Strings.Opacity);
        var slider = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 10 };
        slider.Children.Add(terminalOpacity);
        slider.Children.Add(opacityValue);
        opacityRow = Setting(group, new ContentControl { Content = slider, IsTabStop = false },
            Strings.Opacity, "\uE793");
        opacityValue.Text = $"{terminalOpacity.Value:0}%";
        opacityDelay.Tick += (_, _) => SaveOpacity();
        terminalOpacity.ValueChanged += (_, _) =>
        {
            opacityValue.Text = $"{terminalOpacity.Value:0}%";
            if (loading) return;
            Resize(true);
            opacityDelay.Stop();
            opacityDelay.Start();
        };
        terminalTransparent.Toggled += (_, _) =>
        {
            if (loading) return;
            RetryMaterial();
            UpdateMaterialControls();
            Save("terminalTransparent", terminalTransparent.IsOn);
            Resize(true);
        };
        UpdateMaterialControls();
    }

    private void WatchPower(bool watch)
    {
        if (watchingPower == watch) return;
        try
        {
            if (watch) PowerManager.EnergySaverStatusChanged += PowerChanged;
            else PowerManager.EnergySaverStatusChanged -= PowerChanged;
            watchingPower = watch;
        }
        catch (Exception ex) { Native.OutputDebugString($"Power events unavailable {ex.HResult}"); }
    }

    private void SaveOpacity()
    {
        if (!opacityDelay.IsEnabled) return;
        opacityDelay.Stop();
        Save("terminalOpacity", (int)Math.Round(terminalOpacity.Value));
    }

    private void UpdateMaterialControls()
    {
        if (opacityRow == null) return;
        WatchPower(transparent.IsOn && terminalTransparent.IsOn);
        terminalTransparent.IsEnabled = transparent.IsOn;
        opacityRow.Visibility = terminalTransparent.IsOn ? Visibility.Visible : Visibility.Collapsed;
        terminalOpacity.IsEnabled = transparent.IsOn;
    }

    private void EffectsChanged(UISettings sender, object args) => RefreshEffects();
    private void PowerChanged(object? sender, object args) => RefreshEffects();
    private void RefreshEffects() => DispatcherQueue.TryEnqueue(() =>
    {
        if (host.Closing) return;
        RetryMaterial();
        UpdateBackdrop();
        Resize(true);
    });

    private void StopMaterial(bool flush)
    {
        system.AdvancedEffectsEnabledChanged -= EffectsChanged;
        if (!materialAvailable) return;
        WatchPower(false);
        if (flush) SaveOpacity();
        else opacityDelay.Stop();
    }

    private void RetryMaterial()
    {
        previewSurface.RetryMaterial();
        foreach (var pane in panes) pane.RetryMaterial();
    }

    internal bool MaterialEnabled => materialAvailable && terminalTransparent.IsOn &&
        transparent.IsOn && !accessibility.HighContrast;

    internal bool AllowMaterial(bool shown) =>
        MaterialEnabled && (active || shown) && mica != null && system.AdvancedEffectsEnabled &&
        Native.GetSystemMetrics(0x1000) == 0 && PowerManager.EnergySaverStatus != EnergySaverStatus.On;

    internal uint MaterialOpacity => active ? (uint)Math.Round(terminalOpacity.Value) : 100u;
}
