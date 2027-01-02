// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using Microsoft.UI.Composition;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Hosting;
using Windows.Foundation;
using WinRT;

namespace MokeTerminal;

// A panel keeps its swap chain and material when the session changes.
// The settings preview has its own panel and never takes keyboard focus.
internal sealed class TerminalSurface(MainWindow window, Host host, nint hwnd,
    SwapChainPanel panel, Border plane, Border? paper = null)
{
    internal ulong Bound { get; private set; }
    internal Native.Size Last { get; private set; }
    private readonly Microsoft.UI.Dispatching.DispatcherQueue queue = panel.DispatcherQueue;
    private bool materialFailed;
    private readonly Dictionary<ulong, PaperSurface> retiring = [];
    private CompositionGraphicsDevice? paperDevice;
    private PaperSurface? paperSurface;

    internal bool BindingStatus(int status)
    {
        if (status == Native.Busy && MainWindow.Splits)
        {
            window.BindingBusy = true;
            return false;
        }
        return host.Check(status);
    }

    internal bool Bind(ulong id)
    {
        if (host.Closing) return false;
        if (id == Bound) return true;
        int status = Native.moke_surface(host.Handle, id, hwnd, ((IWinRTObject)panel).NativeObject.ThisPtr);
        GC.KeepAlive(panel);
        // Never route input to the previous view after a failed replacement.
        if (!BindingStatus(status))
        {
            if (status != Native.Busy) Bound = 0;
            return false;
        }
        Bound = id;
        Last = default;
        Resize();
        return true;
    }

    internal bool Detach()
    {
        if (Bound == 0) return true;
        if (host.Closing || !BindingStatus(Native.moke_surface(host.Handle, Bound, 0, 0))) return false;
        Stop();
        return true;
    }

    // At shutdown Host handles the final detach, including a busy queue.
    internal ulong Stop()
    {
        var id = Bound;
        Bound = 0;
        Last = default;
        RetirePaper();
        ForgetDevice();
        return id;
    }

    internal void RetryMaterial() => materialFailed = false;

    internal void ActivationChanged(bool active)
    {
        if (Bound == 0 || (paperSurface == null && !(active && window.MaterialEnabled))) return;
        if (active) RetryMaterial();
        Resize(true);
    }

    internal void Resize(bool moved = false)
    {
        if (Bound == 0 || host.Closing || panel.XamlRoot == null || window.SettingsVisible != (Bound == Native.Preview)) return;
        double scale = panel.XamlRoot.RasterizationScale;
        var org = panel.TransformToVisual(null).TransformPoint(new Point(0, 0));
        bool show = Native.IsIconic(hwnd) == 0;
        var size = new Native.Size
        {
            X = (int)Math.Round(org.X * scale),
            Y = (int)Math.Round(org.Y * scale),
            Width = show ? (uint)Math.Round(panel.ActualWidth * scale) : 0,
            Height = show ? (uint)Math.Round(panel.ActualHeight * scale) : 0,
            Dpi = (uint)Math.Round(scale * 96),
            Font = window.TerminalFont
        };
        if (!moved && size.Equals(Last)) return;
        if (Bound == Native.Preview && size.Width > 0)
        {
            window.MeasurePreview(scale);
            // SizeChanged will submit the frame after the sample reflows.
            if (size.Height != Math.Round(panel.Height * scale)) return;
        }
        int status = DrawSurface(size);
        if (status == Native.Busy) queue.TryEnqueue(() => Resize(moved));
        else if (host.Check(status)) Last = size;
    }

    internal void Finish()
    {
        // The native host has joined its drawing thread. Releases queued
        // during shutdown no longer travel through the ordinary event loop.
        foreach (var token in retiring.Keys.ToArray()) ReleasePaper(token);
    }

    private void DeviceChanged(CompositionGraphicsDevice sender, object args) =>
        queue.TryEnqueue(() =>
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
        !materialFailed && target.Width > 0 && target.Height > 0 &&
        window.AllowMaterial(paperSurface != null);

    // The UI owns composition objects. The screen thread holds its own agile reference
    // and signals release only after the last outstanding EndDraw.
    private void RetirePaper()
    {
        if (paperSurface is not { } old) return;
        paperSurface = null;
        if (paper != null) paper.Visibility = Visibility.Visible;
        old.Detach();
        if (old.Submitted) retiring.Add(old.Token, old);
        else old.Surface.Dispose();
    }

    internal void PaperEvent(string kind, ulong token)
    {
        if (kind == "surfaceReleased")
        {
            // Only native release of a retired surface permits disposal.
            // Reassigning its panel does not release a live surface.
            ReleasePaper(token);
            return;
        }
        if (paperSurface is not { } currentPaper || currentPaper.Token != token) return;
        if (kind == "surfaceReady")
        {
            try
            {
                currentPaper.Show();
                if (paper != null) paper.Visibility = Visibility.Collapsed;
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
                var compositor = ElementCompositionPreview.GetElementVisual(plane).Compositor;
                if (paperDevice == null)
                {
                    paperDevice = PaperSurface.CreateDevice(compositor);
                    paperDevice.RenderingDeviceReplaced += DeviceChanged;
                }
                if (paperSurface == null || !paperSurface.Fits(target))
                {
                    RetirePaper();
                    paperSurface = new PaperSurface(compositor, paperDevice, plane, host.NextSurface(), target);
                }
                paperSurface.Fit(target);
                var result = Native.moke_material_resize(host.Handle, Bound, target,
                    ((IWinRTObject)paperSurface.Surface).NativeObject.ThisPtr,
                    window.MaterialOpacity, paperSurface.Token);
                GC.KeepAlive(paperSurface);
                // A closing host need not deliver another event. Keep its
                // references until native destruction confirms the thread exit.
                if ((result is 0 or Native.Closed) && !paperSurface.Submitted)
                {
                    window.TrackPaper(paperSurface.Token, this);
                    paperSurface.Submitted = true;
                }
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
        if (materialFailed || !window.MaterialEnabled) ForgetDevice();
        return Native.moke_resize(host.Handle, Bound, target);
    }
}
