// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using Microsoft.UI.Input;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Windows.Foundation;
using Windows.Graphics;

namespace MokeTerminal;

internal sealed partial class SidebarGrip : Grid
{
    internal SidebarGrip()
    {
        Background = new SolidColorBrush(Microsoft.UI.Colors.Transparent);
        ProtectedCursor = InputSystemCursor.Create(InputSystemCursorShape.SizeWestEast);
    }
}

public sealed partial class MainWindow
{
    private int sidebarWidth = 248, sidebarLimit;
    private bool collapsed, compact, narrow, expandOnce, dragging, measuringTools;
    private WeakReference<Control>? pageFocus;
    private readonly Flyout shellMenu = new() { Placement = FlyoutPlacementMode.BottomEdgeAlignedLeft };
    private readonly StackPanel choices = new() { MinWidth = 260, Spacing = 2 };
    private JsonElement catalog;
    private readonly List<(string Id, string Name)> shells = [];
    private string? launchChoice;

    private static void Describe(FrameworkElement control, string name)
    {
        AutomationProperties.SetName(control, name);
        ToolTipService.SetToolTip(control, name);
    }

    private bool SettingsPopupOpen => rightClick.IsDropDownOpen || shellChoice.IsDropDownOpen ||
        themes.IsDropDownOpen || folders.IsDropDownOpen ||
        VisualTreeHelper.GetOpenPopupsForXamlRoot(Root.XamlRoot)
            .Any(p => p.IsLightDismissEnabled || p.Child is MenuFlyoutPresenter or FlyoutPresenter);

    private void SetupControls()
    {
        Root.KeyDown += (_, e) =>
        {
            // Let text services, editors and flyouts handle Escape before the page.
            if (e.Handled || e.Key != Windows.System.VirtualKey.Escape || RemoteMenuOpen ||
                host.Closing || modal || shellMenu.IsOpen || menu.IsOpen ||
                sessions.Any(row => row.Editing || row.MenuOpen)) return;
            if (settings)
            {
                if (SettingsPopupOpen) return;
                e.Handled = true;
                shortcuts.Claim(27);
                if (!e.KeyStatus.WasKeyDown) BackFromSettings();
                return;
            }
            if (e.OriginalSource is TextBox or NumberBox) return;
            if (expandOnce)
            {
                e.Handled = true;
                if (!e.KeyStatus.WasKeyDown) ToggleSidebar();
            }
            else if (!offTerminal && current?.Remote?.Management != null)
            {
                e.Handled = true;
                shortcuts.Claim(27);
                if (!e.KeyStatus.WasKeyDown) CancelConnection(current);
            }
            else if (!offTerminal && chooser != null && current == chooser.Source)
            {
                e.Handled = true;
                shortcuts.Claim(27);
                if (e.KeyStatus.WasKeyDown) return;
                if (chooser.Editing) chooser.CancelName();
                else RequestClose(current);
            }
        };
        Describe(Add, Strings.New(""));
        Describe(Drop, Strings.Shells);
        Add.Click += (_, _) => Open();
        Drop.Click += (_, _) => ShowShells();
        shellMenu.Content = new ScrollViewer { Content = choices, IsTabStop = false, MaxHeight = 460 };
        shellMenu.FlyoutPresenterStyle = StyleFor("PickerStyle");
        shellMenu.Closed += (_, _) =>
        {
            if (launchChoice is { } id) Open(id);
            else if (expandOnce) FocusSidebar();
            else FocusTerminal();
            launchChoice = null;
        };
        // GotFocus can arrive after the overlay opens. Remember the page
        // control synchronously, before focus moves to the title or sidebar.
        PageContent.GettingFocus += (_, e) =>
        {
            if (settings) return;
            if (expandOnce && !modal) e.TrySetNewFocusedElement(SidebarStart);
            else if (!expandOnce && !e.Cancel && e.NewFocusedElement is Control control)
                pageFocus = new(control);
        };
        Toggle.Click += (_, _) => ToggleSidebar();
        Workspace.RegisterPropertyChangedCallback(SplitView.IsPaneOpenProperty, (_, _) =>
        {
            if (Workspace.IsPaneOpen || narrow || compact || host.Closing) return;
            // A pending light-dismiss can clear IsPaneOpen after a change of
            // display mode, without a corresponding PaneClosed in inline mode.
            DispatcherQueue.TryEnqueue(() =>
            {
                if (!host.Closing && !narrow && !compact && !Workspace.IsPaneOpen)
                    Workspace.IsPaneOpen = true;
            });
        });
        Workspace.PaneClosed += (_, _) =>
        {
            if (host.Closing || Workspace.IsPaneOpen || !expandOnce) return;
            DismissSidebar();
            ReturnToPage();
        };
        SettingsButton.Click += (_, _) => Settings(appearance);
        Splitter.Children.Add(new SidebarGrip());
        Splitter.PointerPressed += (_, e) =>
        {
            if (e.GetCurrentPoint(Root).Properties.IsLeftButtonPressed)
                e.Handled = dragging = Splitter.CapturePointer(e.Pointer);
        };
        Splitter.PointerMoved += (_, e) =>
        {
            if (!dragging || sidebarLimit < 200) return;
            sidebarWidth = Math.Clamp((int)Math.Round(e.GetCurrentPoint(Root).Position.X), 200, Math.Min(360, sidebarLimit));
            Layout(Root.ActualWidth);
            e.Handled = true;
        };
        Splitter.PointerReleased += (_, e) => Splitter.ReleasePointerCapture(e.Pointer);
        Splitter.PointerCaptureLost += (_, _) =>
        {
            if (!dragging) return;
            dragging = false;
            Save("sidebarWidth", sidebarWidth);
            Layout(Root.ActualWidth);
        };
    }

    // A floating sidebar covers the work area instead of sharing its edge.
    private static void SetPaneEdge(Border pane, bool hasLeftPane)
    {
        pane.CornerRadius = new CornerRadius(hasLeftPane ? 8 : 0, 0, 0, 0);
        pane.BorderThickness = new Thickness(hasLeftPane ? 1 : 0, 1, 0, 0);
    }

    private void Layout(double width)
    {
        if (Root.XamlRoot == null || width <= 0 || host.Closing) return;
        double scale = Root.XamlRoot.RasterizationScale;
        var title = AppWindow.TitleBar;
        TitleHeight.Height = new GridLength(WindowLayout.CaptionPixels(title.Height, scale) / scale);
        double left = title.LeftInset / scale, right = title.RightInset / scale;
        host.Check(Native.moke_measure((uint)Math.Round(96 * scale), 80, 1, (uint)font, out var grid));
        sidebarLimit = WindowLayout.SidebarLimit(width, scale, grid.Width);
        bool wasNarrow = narrow;
        narrow = sidebarLimit < sidebarWidth;
        if (narrow != wasNarrow) UpdateHeading();
        bool widened = expandOnce && !narrow;
        if (widened) expandOnce = false;
        Sidebar.TabFocusNavigation = expandOnce ? KeyboardNavigationMode.Cycle : KeyboardNavigationMode.Local;
        bool before = compact;
        compact = narrow ? !expandOnce : collapsed;
        bool docked = !narrow && !compact;
        SetPaneEdge(TerminalEdge, docked);
        TerminalPaper.CornerRadius = TerminalEdge.CornerRadius;
        SetPaneEdge(LoginPane, docked);
        SetPaneEdge(ChoosePane, docked);
        var mode = narrow ? SplitViewDisplayMode.Overlay : SplitViewDisplayMode.Inline;
        if (Workspace.DisplayMode != mode)
        {
            // Leave the old visual state before asking for the new one,
            // including open overlay -> open inline.
            Workspace.IsPaneOpen = false;
            Workspace.DisplayMode = mode;
        }
        Workspace.OpenPaneLength = Math.Min(sidebarWidth, Math.Max(0, width - 48));
        Workspace.IsPaneOpen = !compact;
        SidebarCover.Visibility = narrow ? Visibility.Visible : Visibility.Collapsed;
        Splitter.Visibility = docked && !settings ? Visibility.Visible : Visibility.Collapsed;
        Splitter.Margin = new Thickness(sidebarWidth - 4, 0, 0, 0);
        // Keep the full drag region but center its content on the standard caption buttons.
        const double captionGap = 2;
        Tools.Margin = new Thickness(left, 0, 0, captionGap);
        Tools.Width = docked ? sidebarWidth : 116;
        SettingsBack.Margin = new Thickness(left + 8, 0, right + 8, captionGap);
        FindButton.Margin = new Thickness(0, 0, right + 8, captionGap);
        Heading.Margin = new Thickness(left + Tools.Width + 14, 0, right + 44, captionGap);
        SessionTitle.MaxWidth = Math.Max(32, (width - left - Tools.Width - right - 46) * 0.65);
        ScheduleCaptionHits();
        if (before != compact) UpdateUndo();
        UpdateStrip();
        UpdateBadge();
        Resize();
        if (widened) ReturnToPage();
    }

    // Use the common parent because either set of caption buttons can be hidden.
    private void ScheduleCaptionHits()
    {
        if (measuringTools || host.Closing) return;
        measuringTools = true;
        Root.LayoutUpdated += UpdateCaptionHits;
        Root.InvalidateArrange();
    }

    private void UpdateCaptionHits(object? sender, object args)
    {
        if (Root.XamlRoot == null || (settings
            ? SettingsBack.ActualWidth <= 0 || SettingsBack.ActualHeight <= 0
            : Toggle.ActualHeight <= 0 || Drop.ActualWidth <= 0)) return;
        Root.LayoutUpdated -= UpdateCaptionHits;
        measuringTools = false;
        if (host.Closing) return;
        double scale = Root.XamlRoot.RasterizationScale;
        RectInt32 Hit(Button button)
        {
            var origin = button.TransformToVisual(null).TransformPoint(new Point(0, 0));
            var r = WindowLayout.Hit(origin.X, origin.Y, button.ActualWidth, button.ActualHeight, scale);
            return new RectInt32(r.X, r.Y, r.Width, r.Height);
        }
        RectInt32[] hits = settings ? [Hit(SettingsBack)] : [Hit(Toggle), Hit(Add), Hit(Drop)];
        if (!settings && FindButton.Visibility == Visibility.Visible && FindButton.ActualWidth > 0)
            hits = [.. hits, Hit(FindButton)];
        InputNonClientPointerSource.GetForWindowId(AppWindow.Id).SetRegionRects(NonClientRegionKind.Passthrough, hits);
    }

    private void UpdateBadge()
    {
        int count = sessions.Count(s => !s.Hidden && s.NeedsAttention);
        Badge.Visibility = compact && count > 0 ? Visibility.Visible : Visibility.Collapsed;
        var label = compact ? Strings.Expand : Strings.Collapse;
        AutomationProperties.SetName(Toggle, label);
        ToolTipService.SetToolTip(Toggle, compact && count > 0 ? Strings.Attention(count) : label);
    }

    private Button SidebarStart => HostsEntry.Visibility == Visibility.Visible ? HostsButton : SettingsButton;
    private void FocusSidebar() => SidebarStart.Focus(FocusState.Programmatic);

    private void ReturnToPage()
    {
        if (settings || host.Closing || modal || RemoteMenuOpen || shellMenu.IsOpen || sessions.Any(s => s.Editing || s.MenuOpen)) return;
        if (!RestoreControl(pageFocus)) RestorePageFocus();
    }

    private bool RestoreControl(WeakReference<Control>? previous)
    {
        if (previous == null || !previous.TryGetTarget(out var target) || !target.IsLoaded || !target.IsEnabled ||
            (target == Terminal && !CanType) || !target.Focus(FocusState.Programmatic)) return false;
        if (target == Terminal) RestoreFocus();
        return true;
    }

    private void DismissSidebar()
    {
        if (!expandOnce) return;
        expandOnce = false;
        Layout(Root.ActualWidth);
    }

    private void ToggleSidebar()
    {
        if (host.Closing || settings) return;
        if (narrow)
        {
            if (expandOnce)
            {
                DismissSidebar();
                ReturnToPage();
                return;
            }
            SetFocus(false);
            expandOnce = true;
            Layout(Root.ActualWidth);
            FocusSidebar();
            return;
        }
        collapsed = !compact;
        Save("collapsed", collapsed);
        Layout(Root.ActualWidth);
        FocusTerminal();
    }

    private void RefreshShells()
    {
        host.Send("shells", args: new() { ["refresh"] = true }, complete: result =>
        {
            if (!result.Ok())
            {
                string code = result.Str("code") is "" or "busy" or "closed" or "cancelled" ? "" : "read";
                Report("shells", code, attached: shellMenu.IsOpen, inPlace: message => FillMenu(message));
                return;
            }
            var data = result.Field("data");
            if (catalog.ValueKind != JsonValueKind.Undefined && JsonElement.DeepEquals(data, catalog)) return;
            catalog = data.Clone();
            shells.Clear();
            foreach (var item in catalog.Field("items").EnumerateArray())
                shells.Add((item.Str("id"), item.Str("name")));
            Describe(Add, Strings.New(shells.Find(s => s.Id == catalog.Str("default")).Name ?? ""));
            UpdateDefault();
            FillMenu();
            if (browsing) DrawCards();
        });
    }

    private void ShowShells()
    {
        shellMenu.ShowAt(Add);
        RefreshShells();
    }

    private void FillMenu(string issue = "")
    {
        choices.Children.Clear();
        foreach (var (id, name) in shells)
        {
            int n = choices.Children.Count + 1;
            var content = new Grid { Padding = new Thickness(11, 4, 11, 4), ColumnSpacing = 10 };
            var label = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 10 };
            label.Children.Add(new ContentControl { Style = StyleFor("ConsoleIcon"), Width = 16, Height = 16 });
            label.Children.Add(new TextBlock { Text = name, MaxWidth = 190, TextTrimming = TextTrimming.CharacterEllipsis });
            if (id == catalog.Str("default"))
                label.Children.Add(new Border
                {
                    Style = StyleFor("DefaultBadge"),
                    Child = new TextBlock { Text = Strings.Default, Style = StyleFor("Subtle") }
                });
            content.ColumnDefinitions.Add(new ColumnDefinition());
            content.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            content.Children.Add(label);
            string shortcut = n <= 9 ? $"Ctrl+Shift+{n}" : "";
            var hint = new TextBlock { Text = shortcut, Style = StyleFor("Subtle") };
            Grid.SetColumn(hint, 1);
            content.Children.Add(hint);
            var entry = new Button { Content = content, Style = StyleFor("Quiet"), MinHeight = 29 };
            AutomationProperties.SetName(entry, name + (id == catalog.Str("default") ? " " + Strings.Default : ""));
            AutomationProperties.SetAcceleratorKey(entry, shortcut);
            entry.Click += (_, _) => { launchChoice = id; shellMenu.Hide(); };
            var context = new MenuFlyout();
            var change = new MenuFlyoutItem { Text = Strings.SetDefault };
            change.Click += (_, _) => { SetDefault(id); shellMenu.Hide(); };
            context.Items.Add(change);
            entry.ContextFlyout = context;
            choices.Children.Add(entry);
        }
        // The last known list stays usable.
        if (issue.Length != 0) choices.Children.Add(Announced(new TextBlock
        {
            Text = issue, Style = StyleFor("Subtle"), TextWrapping = TextWrapping.Wrap, MaxWidth = 260, Margin = new Thickness(11, 4, 11, 4)
        }, AutomationLiveSetting.Polite));
    }

    private readonly WindowShortcuts shortcuts = new();

    private bool RouteKey(Native.Key key)
    {
        if (host.Closing) return false;
        bool down = key.Message is 256 or 260;
        if (down) CancelDrop();
        if (key.Vk is 17 or 162 or 163) LinkModifier(down);
        if (pasteKeys.Contains(key.Vk))
        {
            if (!down || (key.Flags & (1u << 30)) != 0)
            {
                if (!down) pasteKeys.Remove(key.Vk);
                return true;
            }
            pasteKeys.Remove(key.Vk);
        }
        bool repeat = (key.Flags & (1u << 30)) != 0;
        if (shortcuts.ConsumeRemainder(key.Vk, down, repeat)) return true;
        if (modal)
        {
            if (key.Vk != 27) return false;
            if (down && !repeat)
            {
                shortcuts.Claim(key.Vk);
                CancelClose();
            }
            return true;
        }
        if (RemoteMenuOpen) return false;
        if (!focus) RestoreFocus();
        uint mods = key.Modifiers & 28;
        if (down && !shellMenu.IsOpen && !menu.IsOpen && Shortcut(key.Vk, mods) is { } action)
        {
            if (settings && SettingsPopupOpen) return false;
            int allowed = Native.moke_shortcut(host.Handle, key);
            if (allowed == Native.Pass) return false;
            if (host.Check(allowed))
            {
                shortcuts.Claim(key.Vk);
                if (!repeat || WindowShortcuts.CanRepeat(key.Vk)) action();
            }
            return true;
        }
        if (expandOnce || !focus || !active || !CanType || offTerminal || shellMenu.IsOpen || menu.IsOpen) return false;
        if (pendingPaste is { } prompt && down && !(key.Vk == 115 && mods == 16))
        {
            int allowed = Native.moke_shortcut(host.Handle, key);
            if (allowed == Native.Pass) return false;
            if (!host.Check(allowed)) return true;
            pasteKeys.Add(key.Vk);
            if ((key.Flags & (1u << 30)) == 0)
            {
                if (key.Vk == 13 && mods == 0) FinishPaste(prompt, true);
                else if ((key.Vk == 27 && mods == 0) || (key.Vk == 67 && mods == 8)) FinishPaste(prompt, false);
            }
            return true;
        }
        if (current?.Remote != null)
        {
            // Don't send an orphaned release or auto-repeat after an input boundary.
            if (!down && !remoteKeys.Remove(key.Vk)) return true;
            if (down && (key.Flags & (1u << 30)) != 0 && !remoteKeys.Contains(key.Vk)) return true;
            if (down) remoteKeys.Add(key.Vk);
        }
        int status = Native.moke_key(host.Handle, bound, key);
        if (status == Native.Pass)
        {
            // XAML may deliver a character after its original question has gone away.
            if (down) awaitingTextKey = false;
            return false;
        }
        host.Check(status);
        return true;
    }

    private Action? Shortcut(uint vk, uint mods)
    {
        if (settings && (WindowShortcuts.SettingsBack(vk, mods) ||
            ((mods, vk) == (0, 13) && SettingsBack.FocusState != FocusState.Unfocused))) return BackFromSettings;
        int digit = (int)vk - '1';
        return WindowShortcuts.For(vk, mods, focus, Finding) switch
        {
            WindowKey.ChangeFocus => () =>
            {
                if (expandOnce) ToggleSidebar();
                else if (focus || (chooser != null && Toggle.FocusState == FocusState.Unfocused)) Toggle.Focus(FocusState.Keyboard);
                else if (offTerminal && current != null) Switch(current);
                else FocusTerminal();
            },
            WindowKey.TerminalMenu => () =>
            {
                long epoch = inputEpoch;
                DispatcherQueue.TryEnqueue(() => { if (focus && epoch == inputEpoch && !host.Closing) ShowMenu(new Point(16, 12)); });
            },
            WindowKey.NextSession => () => Cycle(1),
            WindowKey.PreviousSession => () => Cycle(-1),
            WindowKey.NextAttention => () => Cycle(1, true),
            WindowKey.Session => () =>
            {
                if (sessions.Where(s => !s.Hidden).ElementAtOrDefault(digit) is { } row) Switch(row);
            },
            WindowKey.NewSession => () => Open(),
            WindowKey.Shell when digit < shells.Count => () => Open(shells[digit].Id),
            WindowKey.CloseSession when !offTerminal => () => { if (current != null) RequestClose(current); },
            WindowKey.Hosts when remoteEnabled => ShowHosts,
            WindowKey.Sidebar => ToggleSidebar,
            WindowKey.Find when CanFind && !expandOnce && pendingPaste == null && (focus || Finding) => OpenFind,
            WindowKey.CloseFind when pendingPaste == null => () => CloseFind(true),
            WindowKey.Settings => () => Settings(appearance),
            WindowKey.LargerFont => () => ChangeFont(font + 1),
            WindowKey.SmallerFont => () => ChangeFont(font - 1),
            WindowKey.ResetFont => () => ChangeFont(21),
            _ => null
        };
    }

    private void Cycle(int step, bool attention = false)
    {
        int start = current == null ? -1 : sessions.IndexOf(current);
        for (int i = 1; i <= sessions.Count; i++)
        {
            var row = sessions[(start + step * i + sessions.Count) % sessions.Count];
            if (row.Hidden || (attention && !row.NeedsAttention)) continue;
            Switch(row);
            break;
        }
    }
}
