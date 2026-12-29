// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Runtime.InteropServices;
using System.Runtime.InteropServices.Marshalling;
using Microsoft.UI.Content;
using Microsoft.UI.Input;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Hosting;
using WinRT;

namespace MokeTerminal;

// Microsoft.UI.Input.InputPreTranslateSource.Interop.h (C++ bool is one byte).
[GeneratedComInterface, Guid("9A4B69AA-E3BE-4590-95F5-3AAA7B12B260")]
internal unsafe partial interface IKeyHandler
{
    [PreserveSig] int OnDirectMessage(nint source, KeyMessage* msg, uint modifiers, byte* handled);
    [PreserveSig] int OnTreeMessage(nint source, KeyMessage* msg, uint modifiers, byte* handled);
}

[StructLayout(LayoutKind.Sequential)]
internal struct KeyMessage
{
    public nint Window;
    public uint Message;
    public nuint WParam;
    public nint LParam;
    public uint Time;
    public int X, Y;
    public uint Private;
}

[GeneratedComClass]
internal sealed unsafe partial class TerminalKeys : IKeyHandler, IDisposable
{
    private readonly InputPreTranslateKeyboardSource source;
    private readonly Func<Native.Key, bool> route;
    internal bool Bound { get; private set; }

    internal TerminalKeys(UIElement root, Func<Native.Key, bool> route)
    {
        this.route = route;
        var env = root.XamlRoot.ContentIslandEnvironment;
        var islands = ContentIsland.FindAllForCurrentThread();
        var island = ContentIsland.GetByVisual(ElementCompositionPreview.GetElementVisual(root))
            ?? islands.FirstOrDefault(i => ReferenceEquals(i.Environment, env))
            ?? islands.SingleOrDefault(i => i.Environment.AppWindowId.Value == env.AppWindowId.Value)
            ?? throw new InvalidOperationException($"No ContentIsland among {islands.Count()}");
        source = InputPreTranslateKeyboardSource.GetForIsland(island)
            ?? throw new InvalidOperationException("No keyboard source");
        void* handler = ComInterfaceMarshaller<IKeyHandler>.ConvertToUnmanaged(this);
        try { SetHandler(handler); Bound = true; }
        finally { ComInterfaceMarshaller<IKeyHandler>.Free(handler); }
    }

    private void SetHandler(void* handler)
    {
        var iid = new Guid("C3244A48-DCB4-416C-901A-FFC5E50C2FFA");
        var owner = ((IWinRTObject)source).NativeObject;
        nint interop = 0;
        try
        {
            Marshal.ThrowExceptionForHR(Marshal.QueryInterface(owner.ThisPtr, in iid, out interop));
            var set = (delegate* unmanaged[Stdcall]<nint, void*, int>)(*(nint**)interop)[3];
            Marshal.ThrowExceptionForHR(set(interop, handler));
        }
        finally
        {
            GC.KeepAlive(owner);
            if (interop != 0) Marshal.Release(interop);
        }
    }

    public void Dispose()
    {
        if (!Bound) return;
        Bound = false;
        try { SetHandler(null); } catch (Exception ex) { Native.OutputDebugString($"Keyboard detach {ex.HResult}\\n"); }
    }

    public int OnDirectMessage(nint source, KeyMessage* msg, uint modifiers, byte* handled)
        => Route(msg, modifiers, handled);
    public int OnTreeMessage(nint source, KeyMessage* msg, uint modifiers, byte* handled)
        => Route(msg, modifiers, handled);

    private int Route(KeyMessage* msg, uint modifiers, byte* handled)
    {
        try
        {
            if (Bound && msg != null && handled != null && *handled == 0 &&
                msg->Message is 0x100 or 0x101 or 0x104 or 0x105 &&
                route(new Native.Key
                {
                    Message = msg->Message,
                    Vk = (uint)msg->WParam,
                    Flags = (uint)msg->LParam,
                    Modifiers = modifiers
                }))
                *handled = 1;
            return 0;
        }
        catch (Exception ex) { return ex.HResult; }
    }
}
