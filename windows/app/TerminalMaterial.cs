// Copyright (C) 2026 briqt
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
    private readonly Dictionary<ulong, CompositionDrawingSurface> retiring = [];
    private CompositionGraphicsDevice? paperDevice;
    private PaperSurface? paperSurface;
    private ulong nextSurface;
    private bool materialAvailable, materialFailed;
    private FrameworkElement? opacityRow;

    private void SetUpMaterial(JsonElement data)
    {
        if (!data.Flag("drawingSurface")) return;
        materialAvailable = true;
        var group = Group(appearance, Strings.Terminal);
        Setting(group, terminalTransparent, Strings.TerminalTransparent, "\uE81E");
        terminalTransparent.IsOn = data.Flag("terminalTransparent");
        terminalOpacity.Value = data.Int("terminalOpacity", 30);
        var opacityValue = new TextBlock { VerticalAlignment = VerticalAlignment.Center };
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
        system.AdvancedEffectsEnabledChanged += EffectsChanged;
        PowerManager.EnergySaverStatusChanged += PowerChanged;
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
        terminalTransparent.IsEnabled = transparent.IsOn;
        opacityRow.Visibility = terminalTransparent.IsOn ? Visibility.Visible : Visibility.Collapsed;
        terminalOpacity.IsEnabled = transparent.IsOn;
    }

    private void EffectsChanged(UISettings sender, object args) => RefreshEffects();
    private void PowerChanged(object? sender, object args) => RefreshEffects();
    private void RefreshEffects() => DispatcherQueue.TryEnqueue(() =>
    {
        if (host.Closing) return;
        UpdateBackdrop();
        Resize(true);
    });

    private void StopMaterial(bool flush)
    {
        if (!materialAvailable) return;
        system.AdvancedEffectsEnabledChanged -= EffectsChanged;
        PowerManager.EnergySaverStatusChanged -= PowerChanged;
        if (flush) SaveOpacity();
        else opacityDelay.Stop();
        RetirePaper();
    }

    private bool UseMaterial(Native.Size target) =>
        materialAvailable && terminalTransparent.IsOn && transparent.IsOn && !materialFailed &&
        target.Width > 0 && target.Height > 0 && target.Light != 2 && active &&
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
        if (old.Submitted) retiring.Add(old.Token, old.Surface);
        else old.Surface.Dispose();
    }

    private void PaperEvent(string kind, ulong token)
    {
        if (kind == "surfaceReleased")
        {
            if (retiring.Remove(token, out var released)) released.Dispose();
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
        materialFailed = true;
        paperDevice = null;
        Resize(true);
    }

    private int DrawSurface(Native.Size target)
    {
        try
        {
            if (UseMaterial(target))
            {
                var plane = bound == Native.Preview ? previewPlane : TerminalPlane;
                var compositor = ElementCompositionPreview.GetElementVisual(plane).Compositor;
                paperDevice ??= PaperSurface.CreateDevice(compositor);
                if (paperSurface == null || !paperSurface.Fits(target))
                {
                    RetirePaper();
                    paperSurface = new PaperSurface(compositor, paperDevice, plane, ++nextSurface, target);
                }
                paperSurface.Fit(target);
                var result = Native.moke_material_resize(host.Handle, bound, target,
                    ((IWinRTObject)paperSurface.Surface).NativeObject.ThisPtr,
                    (uint)Math.Round(terminalOpacity.Value), paperSurface.Token);
                if (result == 0) paperSurface.Submitted = true;
                if (result is 0 or Native.Busy) return result;
                materialFailed = true;
            }
        }
        catch (Exception ex)
        {
            Native.OutputDebugString($"Material unavailable {ex.HResult}");
            materialFailed = true;
        }
        RetirePaper();
        if (materialFailed) paperDevice = null;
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
    internal ulong Token { get; }
    internal bool Submitted;
    private bool shown;

    internal static unsafe CompositionGraphicsDevice CreateDevice(Compositor compositor)
    {
        if (Native.moke_material_device(out nint device) != 0) throw new InvalidOperationException();
        // ICompositorInterop.CreateGraphicsDevice, the first method after IUnknown.
        Guid iid = new("fab19398-6d19-4d8a-b752-8f096c396069");
        nint interop = 0, graphics = 0;
        try
        {
            Marshal.ThrowExceptionForHR(Marshal.QueryInterface(
                ((IWinRTObject)compositor).NativeObject.ThisPtr, ref iid, out interop));
            var create = (delegate* unmanaged[Stdcall]<nint, nint, out nint, int>)(*(void***)interop)[3];
            Marshal.ThrowExceptionForHR(create(interop, device, out graphics));
            return MarshalInspectable<CompositionGraphicsDevice>.FromAbi(graphics);
        }
        finally
        {
            if (graphics != 0) Marshal.Release(graphics);
            if (interop != 0) Marshal.Release(interop);
            Marshal.Release(device);
        }
    }

    internal PaperSurface(Compositor compositor, CompositionGraphicsDevice device,
        FrameworkElement target, ulong token, Native.Size size)
    {
        plane = target;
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
        if (shown) return;
        ElementCompositionPreview.SetElementChildVisual(plane, sprite);
        shown = true;
    }

    internal void Detach()
    {
        if (shown) ElementCompositionPreview.SetElementChildVisual(plane, null);
        sprite.Dispose();
        brush.Dispose();
        clip.Dispose();
    }
}
