// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Windows.System;
using static MokeTerminal.MainWindow;

namespace MokeTerminal;

public sealed partial class PaneView : UserControl
{
    private readonly MainWindow window;
    private readonly Host host;
    private readonly nint hwnd;
    private readonly TerminalSurface surface;
    private SessionRow? current;
    private ulong bound => surface.Bound;
    private bool attached => bound != 0;
    private bool active => window.Active;
    private bool modal => window.Modal;
    private bool offTerminal => window.OffTerminal;
    internal SessionRow? Session => current;
    internal ulong Bound => bound;
    internal bool MenuOpen => menu.IsOpen;
    internal bool ConfirmingPaste => pendingPaste != null;
    internal RemoteChoices? Chooser => chooser;

    internal PaneView(MainWindow window, Host host, nint hwnd)
    {
        this.window = window;
        this.host = host;
        this.hwnd = hwnd;
        InitializeComponent();
        surface = new(window, host, hwnd, Panel, TerminalPlane, TerminalPaper);
        AutomationProperties.SetName(Terminal, Strings.Terminal);
        AutomationProperties.SetName(Panel, Strings.Output);
        Terminal.PointerEntered += (_, e) => TrackLink(Pointer(e, 5));
        Terminal.PointerExited += (_, _) => TrackLink(null);
        Terminal.LosingFocus += (_, _) => SetFocus(false);
        Panel.SizeChanged += (_, _) => { Resize(); PositionPaste(); };
        edge.Tick += (_, _) => { if (attached && !host.Closing) Native.moke_pointer(host.Handle, bound, drag); };
        if (MainWindow.Splits)
        {
            AddHandler(PointerPressedEvent, new Microsoft.UI.Xaml.Input.PointerEventHandler((_, _) => ActivatePane()), true);
            GettingFocus += (_, e) =>
            {
                if (e.FocusState != FocusState.Keyboard || window.OwnsKeyboard(this) || current is not { } row) return;
                // WinUI can move focus while it recycles a list item. Asking
                // for UpdateLayout inside GettingFocus then fails. Honor only
                // keyboard traversal that actually landed on this pane.
                if (e.Direction is not (Microsoft.UI.Xaml.Input.FocusNavigationDirection.Next or
                    Microsoft.UI.Xaml.Input.FocusNavigationDirection.Previous)) return;
                var target = e.NewFocusedElement;
                long epoch = window.NavigationEpoch;
                DispatcherQueue.TryEnqueue(() =>
                {
                    if (!IsLoaded || epoch != window.NavigationEpoch || current != row ||
                        !ReferenceEquals(Microsoft.UI.Xaml.Input.FocusManager.GetFocusedElement(XamlRoot), target)) return;
                    window.ActivatePane(this, row, focus: false);
                    RestoreFocus();
                });
            };
        }
        SetupMenu();
        SetupLogin();
        strip = new(window, PlaceStrip);
        host.Drained += PlaceStrip;
        SizeChanged += (_, _) => PlaceStrip();
        ActualThemeChanged += (_, _) => InvertStrip();
        InvertStrip();
    }

    private void ActivatePane()
    {
        if (attached && current is { } row) window.ActivatePane(this, row);
    }

    internal bool Bind(SessionRow row)
    {
        if (host.Closing) return false;
        if (bound == row.Id) { current = row; return true; }
        if (current != null && current != row) Unbind();
        if (!surface.Bind(row.Id)) return false;
        current = row;
        return true;
    }

    // Even a null input handle selects the view. Attaching a sibling
    // must never take ownership of the keyboard or clipboard.
    internal bool SelectInput() => focus || (attached && surface.BindingStatus(Native.moke_focus(host.Handle, bound, 0)));

    internal bool Pause()
    {
        Leave();
        return surface.Detach();
    }

    internal bool Detach()
    {
        Unbind();
        return surface.Detach();
    }

    private void Unbind()
    {
        Leave();
        ClearLogin();
        Terminal.IsTabStop = Terminal.IsHitTestVisible = true;
        window.ClearSessionNotices(pane.Row);
        pane = default;
        dismissedControl = default;
        window.ClearSessionNotices(noticeSource);
        noticeSource = null;
        noticeKey = default;
        current = null;
        ShowNotice(null, null);
    }

    internal void YieldInput()
    {
        SetFocus(false);
        CancelDrop();
        if (button != 0)
        {
            CancelDrag();
            Terminal.ReleasePointerCaptures();
        }
        ClearPaste();
        ++inputEpoch;
        if (menu.IsOpen) menu.Hide();
        keyboard.Leave(current?.Remote != null);
        focus = false;
        clicks = 0;
        overPanel = null;
    }

    private void Leave()
    {
        YieldInput();
        CloseFind(false, notify: !host.Closing);
    }

    internal void SetSplitEdge()
    {
        TerminalPaper.CornerRadius = TerminalEdge.CornerRadius = LoginPane.CornerRadius = ChoosePane.CornerRadius = default;
        TerminalEdge.BorderThickness = LoginPane.BorderThickness = ChoosePane.BorderThickness = default;
    }

    internal void Resize(bool moved = false) => surface.Resize(moved);
    internal void RetryMaterial() => surface.RetryMaterial();
    internal void ActivationChanged(bool on) => surface.ActivationChanged(on);

    internal ulong Stop()
    {
        Unbind();
        edge.Stop();
        host.Drained -= PlaceStrip;
        strip.Stop();
        return surface.Stop();
    }


    internal void SetEdge(bool docked)
    {
        SetPaneEdge(TerminalEdge, docked);
        TerminalPaper.CornerRadius = TerminalEdge.CornerRadius;
        SetPaneEdge(LoginPane, docked);
        SetPaneEdge(ChoosePane, docked);
    }

    internal void SetPaper(Brush brush) => TerminalPaper.Background = brush;

    internal void Refresh()
    {
        if (current?.Hidden == true || window.Browsing) Unbind();
        UpdateNotice();
        UpdateConnection();
    }

    internal bool Receive(SessionRow row, string kind, JsonElement value)
    {
        switch (kind)
        {
            case "find": FindEvent(row.Id, value); break;
            case "openLink": OpenLink(row.Id, value.GetString()); break;
            case "pasteConfirm": PasteEvent(row.Id, value); break;
            default: return false;
        }
        return true;
    }

    internal bool IsTerminal(Control target) => target == Terminal;

    internal void FocusTerminal()
    {
        if (!window.OwnsKeyboard(this) || offTerminal || modal || host.Closing || window.SidebarOpen) return;
        if (!CanType)
        {
            if (chooser != null) { chooser.FocusList(); return; }
            (paneFocus ?? strip.FirstButton)?.Focus(FocusState.Programmatic);
            return;
        }
        Terminal.Focus(FocusState.Programmatic);
        RestoreFocus();
    }
}
