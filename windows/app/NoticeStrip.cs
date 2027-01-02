// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Windows.Foundation;
using static MokeTerminal.MainWindow;

namespace MokeTerminal;

internal sealed class NoticeStrip
{
    private readonly MainWindow window;
    internal Grid Element { get; } = new() { Style = StyleFor("NoticeStyle"), Visibility = Visibility.Collapsed };
    private readonly Action placeStrip;
    private readonly DispatcherTimer passing = new() { Interval = TimeSpan.FromSeconds(5) };
    private Notice? shown;
    private TextBlock? shownText;
    private bool pointerHeld;
    private readonly List<Button> buttons = [];
    private ScrollViewer? compactStrip;

    internal Notice? Shown => shown;

    internal NoticeStrip(MainWindow window, Action place)
    {
        this.window = window;
        placeStrip = place;
        Element.SizeChanged += (_, _) => placeStrip();
        passing.Tick += (_, _) => { if (shown is { Passing: true } done) window.Withdraw(done); };
        // Reading it takes as long as it takes.
        Element.PointerEntered += (_, _) => HoldPointer(true);
        Element.PointerExited += (_, _) => HoldPointer(false);
        Element.GotFocus += (_, _) => Expire();
        Element.LostFocus += (_, _) => Expire();
    }

    internal void Stop() => passing.Stop();

    // The overlay is outside the page's layout. Changing the strip size must
    // never resize the terminal or displace any of its controls.
    internal void PlaceOver(FrameworkElement page, double top, bool low = false)
    {
        if (Element.Parent is not FrameworkElement layer || layer.XamlRoot == null ||
            page.XamlRoot != layer.XamlRoot || page.ActualWidth <= 0) return;
        var origin = page.TransformToVisual(layer).TransformPoint(new Point(0, 0));
        if (MainWindow.Splits && page is PaneView)
            Fit(page.ActualWidth, Math.Max(34, page.ActualHeight - top - 12));
        double right = Math.Max(0, layer.ActualWidth - origin.X - page.ActualWidth);
        double below = Math.Max(0, layer.ActualHeight - origin.Y - page.ActualHeight);
        var margin = new Thickness(origin.X + 12, origin.Y + (low ? 0 : top), right + 12, below + (low ? 12 : 0));
        if (Element.Margin != margin) Element.Margin = margin;
        Element.VerticalAlignment = low ? VerticalAlignment.Bottom : VerticalAlignment.Top;
    }

    internal void Show(Notice? next)
    {
        if (next == shown) { placeStrip(); return; }
        if (shown is { } old && next != null && old.Row == next.Row && old.Key == next.Key && shownText != null &&
            (old.Close == null) == (next.Close == null) && old.Passing == next.Passing &&
            old.Actions.Select(a => a.Label).SequenceEqual(next.Actions.Select(a => a.Label)))
        {
            shown = next;
            shownText.Text = next.Text;
            if (next.Text != old.Text && next.Kind != NoticeKind.Status && next.Actions.Length == 0) Announce(shownText);
            Expire();
            return;
        }
        // Keep the keyboard on the action it was on, or on the first and
        // harmless one, never on another that took its place.
        var focused = StripFocus;
        string? pressed = next?.Key == shown?.Key ? focused?.Tag as string : null;
        var state = focused?.FocusState ?? FocusState.Programmatic;
        shown = next;
        passing.Stop();
        shownText = null;
        ClearLayout();
        buttons.Clear();
        Element.Visibility = next == null ? Visibility.Collapsed : Visibility.Visible;
        // It can go from under a resting pointer without any further event.
        pointerHeld = false;
        if (next != null)
        {
            FillStrip(next);
            Element.UpdateLayout();
            placeStrip();
            Expire();
        }
        if (focused == null) return;
        var button = buttons.FirstOrDefault(b => pressed != null && b.Tag as string == pressed) ?? FirstButton;
        if (button == null) window.RestorePageFocus();
        else button.Focus(state);
    }

    private Button? StripFocus => Element.XamlRoot != null && FocusManager.GetFocusedElement(Element.XamlRoot) is Button at &&
        buttons.Contains(at) ? at : null;

    internal Button? FirstButton => buttons.FirstOrDefault();

    private void ClearLayout()
    {
        if (compactStrip?.Content is StackPanel stack) stack.Children.Clear();
        compactStrip = null;
        Element.Children.Clear();
        Element.ColumnDefinitions.Clear();
    }

    // Keep long connection errors and both recovery actions reachable
    // even in a five-line terminal. Reuse the original buttons and focus.
    private void Fit(double width, double height)
    {
        if (shownText == null || shown == null) return;
        bool stack = width < (buttons.Count > 2 ? 480 : 340) || height < 120;
        if (stack != (compactStrip != null))
        {
            var focused = StripFocus;
            ClearLayout();
            if (stack)
            {
                var lines = new StackPanel { Spacing = 2, Padding = new Thickness(0, 0, 6, 4) };
                lines.Children.Add(shownText);
                foreach (var button in buttons) lines.Children.Add(button);
                compactStrip = new ScrollViewer
                {
                    Content = lines, IsTabStop = false, HorizontalScrollMode = ScrollMode.Disabled,
                    VerticalScrollBarVisibility = ScrollBarVisibility.Auto
                };
                Element.Children.Add(compactStrip);
            }
            else Horizontal();
            focused?.Focus(FocusState.Keyboard);
        }
        if (compactStrip != null) compactStrip.MaxHeight = height;
    }

    private void Horizontal()
    {
        Element.ColumnDefinitions.Add(new ColumnDefinition());
        Element.Children.Add(shownText!);
        foreach (var button in buttons)
        {
            Grid.SetColumn(button, Element.ColumnDefinitions.Count);
            Element.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            Element.Children.Add(button);
        }
    }

    internal void HoldPointer(bool on)
    {
        pointerHeld = on;
        Expire();
    }

    private void Expire()
    {
        passing.Stop();
        if (!pointerHeld && StripFocus == null && shown is { Passing: true }) passing.Start();
    }

    // Only a strip which can be read longer or pressed takes the pointer from
    // the terminal under it.
    private void FillStrip(Notice notice)
    {
        shownText = Announced(new TextBlock
        {
            Text = notice.Text, Style = StyleFor("StripText")
        }, notice.Kind == NoticeKind.Status ? AutomationLiveSetting.Polite : AutomationLiveSetting.Assertive);
        // A later state of the same thing can take over the buttons.
        for (int i = 0; i < notice.Actions.Length; ++i)
        {
            int at = i;
            string label = notice.Actions[i].Label;
            var action = new Button { Content = label, Tag = label, Style = StyleFor("StripButton"), AllowFocusOnInteraction = false };
            action.Click += (_, _) => shown?.Actions.ElementAtOrDefault(at).Run?.Invoke();
            buttons.Add(action);
        }
        if (notice.Close != null)
        {
            var dismiss = new Button
            {
                Content = new FontIcon { Glyph = "\uE711", FontSize = 11 }, Tag = Strings.Close,
                Style = StyleFor("StripButton"), AllowFocusOnInteraction = false
            };
            Describe(dismiss, Strings.Close);
            dismiss.Click += (_, _) => shown?.Close?.Invoke();
            buttons.Add(dismiss);
        }
        Horizontal();
        Element.Padding = new Thickness(14, 0, notice.Actions.Length > 0 || notice.Close != null ? 6 : 14, 0);
        Element.IsHitTestVisible = notice.Passing || notice.Actions.Length > 0 || notice.Close != null;
    }
}
