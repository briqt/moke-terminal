// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using static MokeTerminal.MainWindow;

namespace MokeTerminal;

internal sealed class NoticeStrip
{
    private readonly MainWindow window;
    private readonly Grid Strip;
    private readonly Action PlaceStrip;
    private readonly DispatcherTimer passing = new() { Interval = TimeSpan.FromSeconds(5) };
    private Notice? shown;
    private TextBlock? shownText;
    private bool pointerHeld;

    internal Notice? Shown => shown;

    internal NoticeStrip(Grid strip, MainWindow window, Action place)
    {
        Strip = strip;
        this.window = window;
        PlaceStrip = place;
        Strip.SizeChanged += (_, _) => PlaceStrip();
        passing.Tick += (_, _) => { if (shown is { Passing: true } done) window.Withdraw(done); };
        // Reading it takes as long as it takes.
        Strip.PointerEntered += (_, _) => HoldPointer(true);
        Strip.PointerExited += (_, _) => HoldPointer(false);
        Strip.GotFocus += (_, _) => Expire();
        Strip.LostFocus += (_, _) => Expire();
    }

    internal void Stop() => passing.Stop();

    internal void Show(Notice? next)
    {
        if (next == shown) { PlaceStrip(); return; }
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
        Strip.Children.Clear();
        Strip.ColumnDefinitions.Clear();
        Strip.Visibility = next == null ? Visibility.Collapsed : Visibility.Visible;
        // It can go from under a resting pointer without any further event.
        pointerHeld = false;
        if (next != null)
        {
            FillStrip(next);
            Strip.UpdateLayout();
            PlaceStrip();
            Expire();
        }
        if (focused == null) return;
        var button = Strip.Children.OfType<Button>().FirstOrDefault(b => pressed != null && b.Tag as string == pressed) ?? FirstButton;
        if (button == null) window.RestorePageFocus();
        else button.Focus(state);
    }

    private Button? StripFocus => Strip.XamlRoot != null && FocusManager.GetFocusedElement(Strip.XamlRoot) is Button at &&
        Strip.Children.Contains(at) ? at : null;

    internal Button? FirstButton => Strip.Children.OfType<Button>().FirstOrDefault();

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
        void Cell(FrameworkElement element, GridLength width)
        {
            Grid.SetColumn(element, Strip.ColumnDefinitions.Count);
            Strip.ColumnDefinitions.Add(new ColumnDefinition { Width = width });
            Strip.Children.Add(element);
        }
        shownText = Announced(new TextBlock
        {
            Text = notice.Text, Style = StyleFor("StripText")
        }, notice.Kind == NoticeKind.Status ? AutomationLiveSetting.Polite : AutomationLiveSetting.Assertive);
        Cell(shownText, new GridLength(1, GridUnitType.Star));
        // A later state of the same thing can take over the buttons.
        for (int i = 0; i < notice.Actions.Length; ++i)
        {
            int at = i;
            string label = notice.Actions[i].Label;
            var action = new Button { Content = label, Tag = label, Style = StyleFor("StripButton"), AllowFocusOnInteraction = false };
            action.Click += (_, _) => shown?.Actions.ElementAtOrDefault(at).Run?.Invoke();
            Cell(action, GridLength.Auto);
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
            Cell(dismiss, GridLength.Auto);
        }
        Strip.Padding = new Thickness(14, 0, notice.Actions.Length > 0 || notice.Close != null ? 6 : 14, 0);
        Strip.IsHitTestVisible = notice.Passing || notice.Actions.Length > 0 || notice.Close != null;
    }
}
