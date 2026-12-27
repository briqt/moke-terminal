// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using Microsoft.UI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Windowing;
using Windows.Foundation;
using Windows.Graphics;
using Windows.System;
using WinRT;
using WinRT.Interop;

namespace MokeTerminal;

public sealed partial class MainWindow : Window
{
    private const ulong View = 1;
    private readonly Host host;
    private readonly nint hwnd;
    private TerminalKeys? keys;
    private bool attached, active, focus, done, hasSelection, pasteOnClose;
    private string? failureCode;
    private nint lastInput;
    private readonly Windows.UI.ViewManagement.AccessibilitySettings accessibility = new();
    private readonly DispatcherTimer closeDeadline = new() { Interval = TimeSpan.FromSeconds(5) };
    private uint button;
    private char high;
    private Native.Size last;
    private readonly MenuFlyout menu = new();
    private readonly MenuFlyoutItem copy = new();
    private readonly MenuFlyoutItem paste = new();
    private readonly DispatcherTimer edge = new() { Interval = TimeSpan.FromMilliseconds(45) };
    private Native.Pointer drag;
    private readonly DispatcherTimer dismiss = new() { Interval = TimeSpan.FromSeconds(4) };

    private static bool Chinese => System.Globalization.CultureInfo.CurrentUICulture.TwoLetterISOLanguageName == "zh";

    internal MainWindow(Host processHost)
    {
        InitializeComponent();
        hwnd = WindowNative.GetWindowHandle(this);
        host = processHost;
        SessionsLabel.Text = Chinese ? "会话" : "Sessions";
        copy.Text = Chinese ? "复制" : "Copy";
        paste.Text = Chinese ? "粘贴" : "Paste";
        SystemBackdrop = new MicaBackdrop();
        ExtendsContentIntoTitleBar = true;
        SetTitleBar(TitleRow);
        WindowBounds.Attach(hwnd, () => DispatcherQueue.TryEnqueue(() => { if (!done) { CaptionColors(); Layout(Root.ActualWidth); Resize(true); } }));
        var area = DisplayArea.GetFromWindowId(AppWindow.Id, DisplayAreaFallback.Primary).WorkArea;
        uint dpi = Native.GetDpiForWindow(hwnd);
        int Px(int dip) => (int)((dip * dpi + 48) / 96);
        AppWindow.TitleBar.PreferredHeightOption = TitleBarHeightOption.Tall;
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(Terminal, Chinese ? "终端" : "Terminal");
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(Panel, Chinese ? "终端内容" : "Terminal output");

        host.Failed += ShowError;
        host.Check(Native.moke_measure(dpi, 120, 30, 21, out var initial));
        int width = Px(248) + Px(1) + (int)initial.Width;
        int height = Math.Max(Px(48), AppWindow.TitleBar.Height) + Px(1) + (int)initial.Height;
        AppWindow.ResizeClient(new SizeInt32(Math.Min(width, area.Width - Px(32)),
                                             Math.Min(height, area.Height - Px(40))));
        Root.SizeChanged += (_, e) => Layout(e.NewSize.Width);
        SelectedSession.PointerPressed += (_, e) =>
        {
            e.Handled = true;
            Terminal.Focus(FocusState.Pointer);
        };
        host.Received += msg =>
        {
            if (msg.TryGetProperty("event", out var kind))
            {
                switch (kind.GetString())
                {
                    case "title":
                        SessionTitle.Text = SideTitle.Text = msg.GetProperty("value").GetString();
                        Title = SideTitle.Text;
                        break;
                    case "directory":
                        Location.Text = SideLocation.Text = msg.GetProperty("value").GetString();
                        break;
                    case "selection": hasSelection = msg.GetProperty("value").GetBoolean(); break;
                    case "exit": Shutdown(); break;
                    case "recovered":
                        if (failureCode == "render") Failure.Visibility = Visibility.Collapsed;
                        break;
                    case "error": ShowError(msg.GetProperty("code").GetString()); break;
                }
            }
            else if (msg.GetProperty("status").GetString() == "error")
                ShowError(msg.GetProperty("code").GetString());
        };
        host.Stopped += Finish;
        closeDeadline.Tick += (_, _) => {
            Native.OutputDebugString("Terminal shutdown timed out\n");
            Finish();
        };
        dismiss.Tick += (_, _) =>
        {
            dismiss.Stop();
            Failure.Visibility = Visibility.Collapsed;
        };
        AppWindow.Closing += (_, e) =>
        {
            if (done) return;
            e.Cancel = true;
            Shutdown();
        };
        Activated += (_, e) =>
        {
            active = e.WindowActivationState != WindowActivationState.Deactivated;
            SetFocus(active && Terminal.FocusState != FocusState.Unfocused);
            if (active) DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.High, RestoreFocus);
        };
        // A text control can ask TSF to commit the old document before LostFocus.
        Terminal.LosingFocus += (_, _) => SetFocus(false);
        Panel.Loaded += Start;
        Panel.SizeChanged += (_, _) => Resize();
        Root.ActualThemeChanged += (_, _) => { CaptionColors(); Resize(); };
        Root.Loaded += (_, _) => CaptionColors();
        AppWindow.Changed += (_, e) => Resize(e.DidPositionChange);
        copy.Click += (_, _) => { if (!host.Closing) host.Send("copy", View); };
        paste.Click += (_, _) => pasteOnClose = !host.Closing;
        menu.Items.Add(copy);
        menu.Items.Add(paste);
        menu.Closed += (_, _) =>
        {
            if (host.Closing) return;
            Terminal.Focus(FocusState.Programmatic);
            RestoreFocus();
            if (pasteOnClose && focus) host.Send("paste", View);
            pasteOnClose = false;
        };
        edge.Tick += (_, _) => { if (!host.Closing) Native.moke_pointer(host.Handle, View, drag); };
    }

    private void CaptionColors()
    {
        var caption = AppWindow.TitleBar;
        if (accessibility.HighContrast)
        {
            caption.ButtonForegroundColor = caption.ButtonInactiveForegroundColor = null;
            caption.ButtonHoverForegroundColor = caption.ButtonHoverBackgroundColor = null;
            return;
        }
        bool light = Root.ActualTheme == ElementTheme.Light;
        caption.ButtonForegroundColor = light ? Colors.Black : Colors.White;
        caption.ButtonInactiveForegroundColor = light ? Colors.DimGray : Colors.LightGray;
        caption.ButtonHoverForegroundColor = caption.ButtonForegroundColor;
        caption.ButtonHoverBackgroundColor = light ? Colors.Gainsboro : Colors.DarkSlateGray;
    }

    private void Layout(double width)
    {
        if (Root.XamlRoot == null || width <= 0 || done) return;
        double scale = Root.XamlRoot.RasterizationScale;
        var title = AppWindow.TitleBar;
        TitleHeight.Height = new GridLength(title.Height > 0 ? title.Height / scale : 48);
        double left = title.LeftInset / scale, right = title.RightInset / scale;
        host.Check(Native.moke_measure((uint)Math.Round(96 * scale), 80, 1, 21, out var compactGrid));
        bool compact = width < 249 + compactGrid.Width / scale;
        double sidebar = compact ? 48 : 248;
        SidebarWidth.Width = new GridLength(sidebar);
        Heading.Margin = new Thickness(Math.Max(sidebar, left) + 14, 0, right, 0);
        SessionTitle.MaxWidth = Math.Max(32, (width - Math.Max(sidebar, left) - right - 46) * 0.65);
        SessionInfo.Visibility = Section.Visibility = compact ? Visibility.Collapsed : Visibility.Visible;
        Resize();
    }

    private void ShowError(string? code)
    {
        failureCode = code;
        FailureText.Text = code switch
        {
            "ime" => Chinese ? "输入法不可用" : "Text input is unavailable.",
            "no_text" => Chinese ? "剪贴板里没有文字" : "The clipboard contains no text.",
            "clipboard" => Chinese ? "剪贴板不可用" : "The clipboard is unavailable.",
            "render" or "surface" => Chinese ? "无法显示终端" : "Could not display the terminal.",
            "start" => Chinese ? "无法打开终端" : "Could not start the shell.",
            "changed" => Chinese ? "选中的文字已变化" : "The selection changed.",
            "busy" => Chinese ? "终端正忙，请重试" : "The terminal is busy. Try again.",
            "too_large" => Chinese ? "粘贴内容过长" : "The text is too long to paste.",
            _ => Chinese ? "操作失败" : "Terminal operation failed."
        };
        Failure.Visibility = Visibility.Visible;
        var peer = Microsoft.UI.Xaml.Automation.Peers.FrameworkElementAutomationPeer.FromElement(FailureText)
            ?? Microsoft.UI.Xaml.Automation.Peers.FrameworkElementAutomationPeer.CreatePeerForElement(FailureText);
        peer?.RaiseAutomationEvent(Microsoft.UI.Xaml.Automation.Peers.AutomationEvents.LiveRegionChanged);
        dismiss.Stop();
        if (code is "no_text" or "clipboard" or "busy" or "changed" or "too_large") dismiss.Start();
    }

    private async void Start(object sender, RoutedEventArgs args)
    {
        await System.Threading.Tasks.Task.Yield();
        if (attached || host.Closing) return;
        try
        {
            keys = new TerminalKeys(Root, RouteKey);
            if (!host.Check(Native.moke_surface(host.Handle, View, hwnd, ((IWinRTObject)Panel).NativeObject.ThisPtr))) return;
            attached = true;
            Root.XamlRoot.Changed += (_, _) => Layout(Root.ActualWidth);
            Layout(Root.ActualWidth);
            host.Send("open", View);
            Terminal.Focus(FocusState.Programmatic);
            SetFocus(active);
        }
        catch (Exception e) { Native.OutputDebugString($"Terminal setup {e.HResult}\n"); ShowError("start"); }
    }
    private bool RouteKey(Native.Key key)
    {
        if (host.Closing) return false;
        if (!focus) RestoreFocus();
        if (!focus) return false;
        if (key.Vk == 93 || (key.Vk == 121 && (key.Modifiers & 28) == 4))
        {
            if (key.Message is 256 or 260) DispatcherQueue.TryEnqueue(() =>
            {
                if (host.Closing || !focus) return;
                copy.IsEnabled = hasSelection;
                menu.ShowAt(Panel, new Point(16, 12));
            });
            return true;
        }
        var status = Native.moke_key(host.Handle, View, key);
        if (status == Native.Pass) return false;
        host.Check(status);
        return true;
    }

    private void Resize(bool moved = false)
    {
        if (!attached || host.Closing) return;
        double scale = Root.XamlRoot.RasterizationScale;
        var org = Panel.TransformToVisual(null).TransformPoint(new Point(0, 0));
        bool show = Native.IsIconic(hwnd) == 0;
        var size = new Native.Size
        {
            X = (int)Math.Round(org.X * scale),
            Y = (int)Math.Round(org.Y * scale),
            Width = show ? (uint)Math.Round(Panel.ActualWidth * scale) : 0,
            Height = show ? (uint)Math.Round(Panel.ActualHeight * scale) : 0,
            Dpi = (uint)Math.Round(scale * 96),
            Light = accessibility.HighContrast ? 2u : Root.ActualTheme == ElementTheme.Light ? 1u : 0u
        };
        if (!moved && size.Equals(last)) return;
        int status = Native.moke_resize(host.Handle, View, size);
        if (status == Native.Busy) DispatcherQueue.TryEnqueue(() => Resize(moved));
        else if (host.Check(status)) last = size;
    }
    private void Finish()
    {
        if (done) return;
        done = true;
        closeDeadline.Stop();
        dismiss.Stop();
        edge.Stop();

        keys?.Dispose();
        Close();
    }
    private void Shutdown()
    {
        if (!closeDeadline.IsEnabled) closeDeadline.Start();
        if (host.Closing) return;
        edge.Stop();
        SetFocus(false);
        keys?.Dispose();
        if (attached) host.Check(Native.moke_surface(host.Handle, View, 0, 0));
        attached = false;
        host.Shutdown();
    }
    private void RestoreFocus()
    {
        if (active && Terminal.FocusState != FocusState.Unfocused) SetFocus(true);
    }

    private void SetFocus(bool on)
    {
        if (!attached || host.Closing) return;
        var input = Native.GetFocus();
        if (on && input == 0 && Native.IsChild(hwnd, lastInput) != 0) input = lastInput;
        if (on && (input == 0 || (input != hwnd && Native.IsChild(hwnd, input) == 0))) return;
        if (on == focus && (!on || input == lastInput)) return;
        int status = Native.moke_focus(host.Handle, View, on ? input : 0);
        if (status == Native.Busy)
        {
            DispatcherQueue.TryEnqueue(() => SetFocus(active && Terminal.FocusState != FocusState.Unfocused));
            return;
        }
        if (!host.Check(status)) return;
        if (on) lastInput = input;
        focus = on;
        high = default;
    }
    private void GotTerminal(object sender, RoutedEventArgs args) => SetFocus(active);
    private void LostTerminal(object sender, RoutedEventArgs args) => SetFocus(false);

    private void Character(UIElement sender, CharacterReceivedRoutedEventArgs e)
    {
        if (!focus || host.Closing) return;
        char c = e.Character;
        if (char.IsControl(c)) return;
        if (char.IsHighSurrogate(c)) { high = c; return; }
        var value = char.IsLowSurrogate(c) ? high == 0 ? "" : new string([high, c]) : c.ToString();
        high = default;
        if (value.Length != 0) host.Text(View, value);
        e.Handled = true;
    }
    private Native.Pointer Pointer(PointerRoutedEventArgs e, uint action)
    {
        var p = e.GetCurrentPoint(Panel);
        var m = e.KeyModifiers;
        var scale = Root.XamlRoot.RasterizationScale;
        return new Native.Pointer
        {
            X = (int)Math.Floor(p.Position.X * scale),
            Y = (int)Math.Floor(p.Position.Y * scale),
            Delta = p.Properties.MouseWheelDelta,
            Action = action,
            Button = button,
            Modifiers = ((m & VirtualKeyModifiers.Shift) != 0 ? 4u : 0u) |
                ((m & VirtualKeyModifiers.Control) != 0 ? 8u : 0u) | ((m & VirtualKeyModifiers.Menu) != 0 ? 16u : 0u)
        };
    }
    private void Pressed(object sender, PointerRoutedEventArgs e)
    {
        if (!attached || host.Closing || button != 0) return;
        var p = e.GetCurrentPoint(Panel);
        button = p.Properties.IsLeftButtonPressed ? 1u : p.Properties.IsMiddleButtonPressed ? 2u :
            p.Properties.IsRightButtonPressed ? 3u : 0u;
        if (button == 0) return;
        e.Handled = true;
        Terminal.Focus(FocusState.Pointer);
        RestoreFocus();
        var packet = Pointer(e, 1);
        if (Native.moke_pointer(host.Handle, View, packet) == Native.Pass)
        {
            if (button == 3)
            {
                copy.IsEnabled = hasSelection;
                menu.ShowAt(Panel, p.Position);
            }
            button = 0;
        }
        else Terminal.CapturePointer(e.Pointer);
    }
    private void Moved(object sender, PointerRoutedEventArgs e)
    {
        if (!attached || host.Closing) return;
        // The pointer stack can deliver a move after button-up but before capture loss.
        if (button == 1 && !e.GetCurrentPoint(Panel).Properties.IsLeftButtonPressed)
        {
            edge.Stop();
            return;
        }
        drag = Pointer(e, 0);
        e.Handled = Native.moke_pointer(host.Handle, View, drag) == 0;
        if (button == 1 && (drag.Y < 0 || drag.Y >= last.Height)) edge.Start(); else edge.Stop();
    }
    private void Wheel(object sender, PointerRoutedEventArgs e)
    {
        if (attached && !host.Closing && !e.GetCurrentPoint(Panel).Properties.IsHorizontalMouseWheel)
            e.Handled = Native.moke_pointer(host.Handle, View, Pointer(e, 3)) == 0;
    }
    private void Released(object sender, PointerRoutedEventArgs e)
    {
        if (button == 0 || host.Closing) return;
        Native.moke_pointer(host.Handle, View, Pointer(e, 2));
        button = 0;
        edge.Stop();
        Terminal.ReleasePointerCapture(e.Pointer);
        e.Handled = true;
    }
    private void LostPointer(object sender, PointerRoutedEventArgs e)
    {
        if (button != 0 && !host.Closing) Native.moke_pointer(host.Handle, View, Pointer(e, 4));
        button = 0;
        edge.Stop();
    }
}
