// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Numerics;
using System.Runtime.InteropServices;
using Microsoft.Graphics.DirectX;
using Microsoft.UI.Composition;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Hosting;
using WinRT;

namespace MokeTerminal;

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
