// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Numerics;
using System.Runtime.InteropServices;
using System.Text.Json;
using Microsoft.Graphics.DirectX;
using Microsoft.UI.Composition;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Hosting;
using Windows.System.Power;
using Windows.UI.ViewManagement;
using WinRT;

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
    private readonly Dictionary<ulong, PaperSurface> retiring = [];
    private CompositionGraphicsDevice? paperDevice;
    private PaperSurface? paperSurface;
    private ulong nextSurface;
    private bool materialAvailable, materialFailed, watchingPower;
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
            Resize(true);
            opacityDelay.Stop();
            opacityDelay.Start();
        };
        terminalTransparent.Toggled += (_, _) =>
        {
            materialFailed = false;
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
        materialFailed = false;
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
        RetirePaper();
        ForgetDevice();
    }

    private void FinishMaterial()
    {
        // The native host has joined its drawing thread. Releases queued
        // during shutdown no longer travel through the ordinary event loop.
        foreach (var token in retiring.Keys.ToArray()) ReleasePaper(token);
    }

    private void DeviceChanged(CompositionGraphicsDevice sender, object args) =>
        DispatcherQueue.TryEnqueue(() =>
        {
            if (host.Closing || !ReferenceEquals(sender, paperDevice)) return;
            RecoverPaper();
        });

    private void RecoverPaper()
    {
        // Retry a working surface once. A failure before the first frame
        // stays on the opaque path until activation or a settings change.
        materialFailed = paperSurface is { Shown: false };
        RetirePaper();
        ForgetDevice();
        Resize(true);
    }

    private void ForgetDevice()
    {
        if (paperDevice is not { } device) return;
        paperDevice = null;
        device.RenderingDeviceReplaced -= DeviceChanged;
        if (!retiring.Values.Any(s => ReferenceEquals(device, s.Device))) device.Dispose();
    }

    private void ReleasePaper(ulong token)
    {
        if (!retiring.Remove(token, out var released)) return;
        released.Surface.Dispose();
        if (!ReferenceEquals(paperDevice, released.Device) &&
            !retiring.Values.Any(s => ReferenceEquals(released.Device, s.Device)))
            released.Device.Dispose();
    }

    private bool UseMaterial(Native.Size target) =>
        materialAvailable && terminalTransparent.IsOn && transparent.IsOn && !materialFailed &&
        target.Width > 0 && target.Height > 0 && !accessibility.HighContrast && (active || paperSurface != null) &&
        mica != null && system.AdvancedEffectsEnabled && Native.GetSystemMetrics(0x1000) == 0 &&
        PowerManager.EnergySaverStatus != EnergySaverStatus.On;

    // The UI owns composition objects. The screen thread holds its own agile reference
    // and signals release only after the last outstanding EndDraw.
    private void RetirePaper()
    {
        if (paperSurface is not { } old) return;
        paperSurface = null;
        TerminalPaper.Visibility = Visibility.Visible;
        old.Detach();
        if (old.Submitted) retiring.Add(old.Token, old);
        else old.Surface.Dispose();
    }

    private void PaperEvent(string kind, ulong token)
    {
        if (kind == "surfaceReleased")
        {
            // A retired view can release its idle surface before the window
            // receives the close result that would normally detach it.
            if (paperSurface?.Token == token) RetirePaper();
            ReleasePaper(token);
            return;
        }
        if (paperSurface is not { } currentPaper || currentPaper.Token != token) return;
        if (kind == "surfaceReady")
        {
            try
            {
                currentPaper.Show();
                if (bound != Native.Preview) TerminalPaper.Visibility = Visibility.Collapsed;
                return;
            }
            catch (Exception ex) { Native.OutputDebugString($"Material attachment failed {ex.HResult}"); }
        }
        RecoverPaper();
    }

    private int DrawSurface(Native.Size target)
    {
        try
        {
            if (UseMaterial(target))
            {
                var plane = bound == Native.Preview ? previewPlane : TerminalPlane;
                var compositor = ElementCompositionPreview.GetElementVisual(plane).Compositor;
                if (paperDevice == null)
                {
                    paperDevice = PaperSurface.CreateDevice(compositor);
                    paperDevice.RenderingDeviceReplaced += DeviceChanged;
                }
                if (paperSurface == null || !paperSurface.Fits(target))
                {
                    RetirePaper();
                    paperSurface = new PaperSurface(compositor, paperDevice, plane, ++nextSurface, target);
                }
                paperSurface.Fit(target);
                var result = Native.moke_material_resize(host.Handle, bound, target,
                    ((IWinRTObject)paperSurface.Surface).NativeObject.ThisPtr,
                    active ? (uint)Math.Round(terminalOpacity.Value) : 100u, paperSurface.Token);
                GC.KeepAlive(paperSurface);
                // A closing host need not deliver another event. Keep its
                // references until native destruction confirms the thread exit.
                if (result is 0 or Native.Closed) paperSurface.Submitted = true;
                if (result is 0 or Native.Closed or Native.Busy) return result;
                materialFailed = true;
            }
        }
        catch (Exception ex)
        {
            Native.OutputDebugString($"Material unavailable {ex.HResult}");
            materialFailed = true;
        }
        RetirePaper();
        if (materialFailed || !terminalTransparent.IsOn || !transparent.IsOn) ForgetDevice();
        return Native.moke_resize(host.Handle, bound, target);
    }
}

internal sealed class PaperSurface
{
    private readonly FrameworkElement plane;
    private readonly SpriteVisual sprite;
    private readonly CompositionSurfaceBrush brush;
    private readonly InsetClip clip;
    private readonly int width, height;
    internal CompositionDrawingSurface Surface { get; }
    internal CompositionGraphicsDevice Device { get; }
    internal ulong Token { get; }
    internal bool Submitted;
    internal bool Shown { get; private set; }

    internal static unsafe CompositionGraphicsDevice CreateDevice(Compositor compositor)
    {
        if (Native.moke_material_device(out nint device) != 0) throw new InvalidOperationException();
        // ICompositorInterop.CreateGraphicsDevice, the first method after IUnknown.
        Guid iid = new("fab19398-6d19-4d8a-b752-8f096c396069");
        nint interop = 0, graphics = 0;
        try
        {
            Marshal.ThrowExceptionForHR(Marshal.QueryInterface(
                ((IWinRTObject)compositor).NativeObject.ThisPtr, in iid, out interop));
            var create = (delegate* unmanaged[Stdcall]<nint, nint, out nint, int>)(*(void***)interop)[3];
            Marshal.ThrowExceptionForHR(create(interop, device, out graphics));
            return MarshalInspectable<CompositionGraphicsDevice>.FromAbi(graphics);
        }
        finally
        {
            if (graphics != 0) Marshal.Release(graphics);
            if (interop != 0) Marshal.Release(interop);
            GC.KeepAlive(compositor);
            Marshal.Release(device);
        }
    }

    internal PaperSurface(Compositor compositor, CompositionGraphicsDevice device,
        FrameworkElement target, ulong token, Native.Size size)
    {
        plane = target;
        Device = device;
        Token = token;
        // Keep the same allocation during a sequence of window resizes. Never
        // resize a drawing surface while a frame could still be in flight.
        static int Capacity(uint n) => ((int)n + 255) & ~255;
        width = Capacity(size.Width);
        height = Capacity(size.Height);
        Surface = device.CreateDrawingSurface(new Windows.Foundation.Size(width, height),
            DirectXPixelFormat.B8G8R8A8UIntNormalized, DirectXAlphaMode.Premultiplied);
        brush = compositor.CreateSurfaceBrush(Surface);
        brush.Stretch = CompositionStretch.Fill;
        sprite = compositor.CreateSpriteVisual();
        sprite.Brush = brush;
        clip = compositor.CreateInsetClip();
        sprite.Clip = clip;
    }

    internal bool Fits(Native.Size s) => s.Width <= width && s.Height <= height;

    internal void Fit(Native.Size s)
    {
        float scale = 96f / s.Dpi;
        sprite.Size = new Vector2(width * scale, height * scale);
        clip.RightInset = (width - s.Width) * scale;
        clip.BottomInset = (height - s.Height) * scale;
    }

    internal void Show()
    {
        if (Shown) return;
        ElementCompositionPreview.SetElementChildVisual(plane, sprite);
        Shown = true;
    }

    internal void Detach()
    {
        if (Shown) ElementCompositionPreview.SetElementChildVisual(plane, null);
        sprite.Dispose();
        brush.Dispose();
        clip.Dispose();
    }
}
