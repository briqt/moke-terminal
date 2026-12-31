// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Windows.Foundation;

namespace MokeTerminal;

// All notices share one strip over the page. It never shares a row
// with the terminal: a change of its size makes full screen programs draw
// everything again.
public sealed partial class MainWindow
{
    // The first of these is shown. An offer waits a moment for a failure,
    // which would otherwise never be seen beside an offer nobody takes up.
    private enum NoticeKind { Undo, Session, Failure, Offer, Status }

    // A notice belongs to one session, or to the window when Row is null.
    private sealed class Notice(NoticeKind kind, string key, SessionRow? row)
    {
        internal readonly NoticeKind Kind = kind;
        internal readonly string Key = key;
        internal readonly SessionRow? Row = row;
        internal string Text = "";
        internal bool Passing;
        internal Action? Close;
        internal (string Label, Action Run)[] Actions = [];
    }

    private readonly List<Notice> notices = [];
    private readonly DispatcherTimer passing = new() { Interval = TimeSpan.FromSeconds(5) };
    private Notice? shown;
    private TextBlock? shownText;
    private bool? stripBelow;
    private (bool Settings, bool Browsing, SessionRow? Row, bool Form, bool Ended) stripPage;
    private bool pointerHeld;
    private (ulong View, string Phase, string? Fallback, string Reason, bool Clean, string Name, string Code) noticeKey;

    private void SetupNotices()
    {
        Strip.SizeChanged += (_, _) => PlaceStrip();
        Root.SizeChanged += (_, _) => PlaceStrip();
        PageContent.SizeChanged += (_, _) => PlaceStrip();
        host.Drained += () => { if (shown != null) PlaceStrip(); };
        passing.Tick += (_, _) => { if (shown is { Passing: true } done) Withdraw(done); };
        // Reading it takes as long as it takes.
        Strip.PointerEntered += (_, _) => HoldPointer(true);
        Strip.PointerExited += (_, _) => HoldPointer(false);
        Strip.GotFocus += (_, _) => Expire();
        Strip.LostFocus += (_, _) => Expire();
        Root.ActualThemeChanged += (_, _) => InvertStrip();
        InvertStrip();
    }

    // The opposite theme gives the strip and its buttons their colors.
    // High contrast has only one.
    private void InvertStrip() =>
        InterruptedUpload.RequestedTheme = Strip.RequestedTheme = Root.ActualTheme == ElementTheme.Light ? ElementTheme.Dark : ElementTheme.Light;

    private bool Alive(SessionRow row) => !row.Hidden && sessions.Contains(row);

    /// The shared layer decides whether a failure is worth telling and where.
    private void Report(string place, string code, SessionRow? row = null, string? message = null,
        Action<string>? inPlace = null, bool? attached = null)
    {
        if (host.Closing) return;
        var route = Native.Notice(place, code, attached ?? (row == null || Alive(row)));
        if (route == NoticeRoute.Silent) return;
        message ??= Strings.Notice(place, code);
        if (route == NoticeRoute.InPlace && inPlace != null) { inPlace(message); return; }
        // The terminal can report several things at a time. Otherwise the last
        // result of an operation replaces the one before.
        string key = place is "terminal" or "storage" or "trust" or "password" ? place + "." + code : place;
        // Whoever copied goes on elsewhere, and believes that it worked.
        bool here = place != "copy" && row != null && Alive(row);
        Notify(NoticeKind.Failure, key, message, here ? row : null, passes: true);
    }

    private void StorageNotice(string code)
    {
        if (code is not ("tooBroad" or "unverified")) { Report("storage", code); return; }
        // The native layer reports this once in a run. Leave it until it was read.
        string message = Strings.Notice("storage", code);
        void Close() => Withdraw("access");
        Notify(NoticeKind.Offer, "access", message, close: Close, actions: (Strings.Details, () =>
            Notify(NoticeKind.Offer, "access", message + "\n" + Strings.CheckAccess, close: Close)));
    }

    // Failures of the screen last until it works again.
    private void TerminalNotice(ulong view, string code)
    {
        var row = view == 0 ? null : sessions.Find(s => s.Id == view);
        if (view != 0 && row == null) return;
        int dot = code.IndexOf('.');
        string place = dot < 0 ? "terminal" : code[..dot];
        code = code[(dot + 1)..];
        if (place == "terminal" && code is ("render" or "surface"))
            Notify(NoticeKind.Failure, place + "." + code, Strings.Notice(place, code), row);
        // Nobody waits for a paste into a terminal they have left.
        else Report(place, code, row, attached: place == "paste" ? row == current && !offTerminal && focus && CanType : null);
    }

    // One notice for one thing: a new text replaces the old one in place.
    private void Notify(NoticeKind kind, string key, string text, SessionRow? row = null,
        bool passes = false, Action? close = null, params (string Label, Action Run)[] actions)
    {
        if (host.Closing) return;
        int at = notices.FindIndex(n => n.Key == key && n.Row == row);
        // The same sentence for another reason is no second notice either.
        if (at < 0) at = notices.FindIndex(n => n.Kind == kind && n.Row == row && n.Text == text);
        var notice = new Notice(kind, key, row) { Text = text, Passing = passes, Close = close, Actions = actions };
        if (at < 0) notices.Add(notice);
        else
        {
            var old = notices[at];
            notices[at] = notice;
            if (shown == old && shownText != null && old.Close == null == (close == null) && passes == old.Passing &&
                old.Actions.Select(a => a.Label).SequenceEqual(actions.Select(a => a.Label)))
            {
                shown = notice;
                shownText.Text = text;
                // What counts is read once, another failure is not the same.
                if (text != old.Text && kind != NoticeKind.Status && actions.Length == 0) Announce(shownText);
                Expire();
                return;
            }
        }
        UpdateStrip();
    }

    private void Withdraw(Notice notice)
    {
        notices.Remove(notice);
        UpdateStrip();
    }

    private void Withdraw(string key, SessionRow? row = null)
    {
        if (notices.RemoveAll(n => n.Key == key && (row == null || n.Row == row)) > 0) UpdateStrip();
    }

    // A session shows its notices only while it is the one in front, and the
    // open sidebar of a narrow window covers all of them. One that nobody has
    // seen yet does not run out.
    private void UpdateStrip()
    {
        notices.RemoveAll(n => n.Row is { } row && !Alive(row));
        UpdateInterruptedUpload();
        var next = notices.Where(n => !expandOnce && (n.Row == null || (n.Row == current && !offTerminal)))
            .Where(n => n.Key != "upload.failed" || n.Row?.Remote?.Stage == "ready")
            .Where(n => n.Kind != NoticeKind.Undo || !settings)
            // The newest of a kind, and the kinds in their order.
            .Reverse().MinBy(n => n.Kind);
        if (next == shown) { PlaceStrip(); return; }
        // Keep the keyboard on the action it was on, or on the first and
        // harmless one, never on another that took its place.
        var focused = StripFocus;
        string? pressed = next?.Key == shown?.Key ? focused?.Tag as string : null;
        var state = focused?.FocusState ?? FocusState.Programmatic;
        shown = next;
        passing.Stop();
        shownText = null;
        stripBelow = null;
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
        if (focused == null || host.Closing) return;
        var button = Strip.Children.OfType<Button>().FirstOrDefault(b => pressed != null && b.Tag as string == pressed) ?? StripButton;
        if (button == null) RestorePageFocus();
        else button.Focus(state);
    }

    private Button? StripFocus => Root.XamlRoot != null && FocusManager.GetFocusedElement(Root.XamlRoot) is Button at &&
        Strip.Children.Contains(at) ? at : null;

    private Button? StripButton => Strip.Children.OfType<Button>().FirstOrDefault();

    private void HoldPointer(bool on)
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

    // Centered over the page, out of the way of the line somebody follows.
    // A form in the pane starts at the top, so the strip goes below it.
    private void PlaceStrip()
    {
        if (shown == null || host.Closing || Root.XamlRoot == null) return;
        FrameworkElement page = settings ? OptionsLayer : PageContent;
        if (page.ActualWidth <= 0) return;
        double left = page.TransformToVisual(Root).TransformPoint(new Point(0, 0)).X;
        double top = Finding && !settings ? 18 + FindBar.ActualHeight : 10;
        bool form = LoginPane.Visibility == Visibility.Visible || ChoosePane.Visibility == Visibility.Visible;
        // Where it was says nothing about another page or session.
        bool ended = shown is { Kind: NoticeKind.Session, Row: { } row } &&
            (row.Remote is { } login ? login.Stage == "disconnected" && login.Command == 0 :
                row.State.Str("phase") is "ended" or "failed");
        var at = (settings, browsing, offTerminal ? null : current, form, ended);
        if (at != stripPage) stripBelow = null;
        stripPage = at;
        bool? below = !offTerminal && form;
        if (!offTerminal && !form && attached)
        {
            double inset = ended ? 12 : Math.Max(top, 12);
            int side = Native.moke_strip(host.Handle, bound,
                (uint)Math.Ceiling((inset + Strip.ActualHeight) * Root.XamlRoot.RasterizationScale),
                stripBelow is { } was ? was ? 1 : 0 : -1, ended ? 1 : 0);
            // Undecided before the terminal has shown a picture.
            below = side < 0 ? stripBelow : side == 1;
        }
        bool low = below == true;
        bool moved = low != (stripBelow == true);
        stripBelow = below;
        var margin = new Thickness(left + 12, low ? 0 : top, Math.Max(0, Root.ActualWidth - left - page.ActualWidth) + 12, low ? 12 : 0);
        if (Strip.Margin != margin) Strip.Margin = margin;
        Strip.VerticalAlignment = low ? VerticalAlignment.Bottom : VerticalAlignment.Top;
        if (moved) HoldPointer(false);
    }

    // What a session needs to go on, at most two buttons.
    private void NotifySession(SessionRow row, string text, params (string Label, Action Run)[] actions) =>
        Notify(NoticeKind.Session, "session", text, row, actions: actions);

    // The original error or a hint comes on request, in the same place.
    private void NotifyDetails(SessionRow row, string text, string details, (string Label, Action Run) next, bool full = false) =>
        NotifySession(row, full ? text + "\n" + details : text, next,
            (full ? Strings.HideDetails : Strings.Details, () => NotifyDetails(row, text, details, next, !full)));

    private static TextBlock Announced(TextBlock text, AutomationLiveSetting live)
    {
        AutomationProperties.SetLiveSetting(text, live);
        text.Loaded += (_, _) => Announce(text);
        return text;
    }

    private static void Announce(TextBlock text)
    {
        var peer = FrameworkElementAutomationPeer.FromElement(text) ?? FrameworkElementAutomationPeer.CreatePeerForElement(text);
        peer?.RaiseAutomationEvent(AutomationEvents.LiveRegionChanged);
    }

    // Launch failures have an actionable, persistent notice on the affected view.
    private void UpdateNotice()
    {
        var row = current;
        string phase = row?.State.Str("phase") ?? "";
        var key = browsing || row == null || row.Remote != null ? default :
            (row.Id, phase, row.Fallback, row.State.Str("reason"), row.State.Flag("clean"),
                row.State.Str("name"), row.State.Field("detailCode").ToString());
        if (key == noticeKey) return;
        noticeKey = key;
        notices.RemoveAll(n => n.Key is "session" or "fallback" && n.Row?.Remote == null);
        if (!browsing && row is { Remote: null }) Explain();
        UpdateStrip();

        void Explain()
        {
            string name = row.State.Str("name");
            void Restart(bool clean)
            {
                if (current != row || host.Closing) return;
                FocusTerminal();
                host.Send("restart", row.Id, new() { ["clean"] = clean }, result => LaunchResult(row, result));
            }
            if (phase == "failed")
            {
                var reason = row.State.Str("reason");
                if (reason == "manual")
                {
                    NotifySession(row, Strings.ManualShell, (Strings.Restart, () => Restart(false)));
                    return;
                }
                string code = row.State.Field("detailCode").ToString();
                NotifyDetails(row, Strings.Failed(name, reason), code.Length > 0 ? Strings.ErrorNumber(code) : Strings.Help(reason),
                    (Strings.Retry, () => Restart(false)));
            }
            else if (phase == "ended" && row.State.Flag("clean"))
                NotifySession(row, Strings.Ended(name), (Strings.Restart, () => Restart(false)), (Strings.Clean, () => Restart(true)));
            else if (phase == "ended")
                NotifySession(row, Strings.Ended(name), (Strings.Restart, () => Restart(false)));
            else if (row.Fallback is { } text)
                Notify(NoticeKind.Offer, "fallback", text, row,
                    close: () => { row.Fallback = null; UpdateNotice(); }, actions: (Strings.ChangeDefault, () => Settings(input)));
        }
    }

    private static Grid Bar(string message, bool small, params (string Label, Action Run)[] actions)
    {
        var grid = new Grid
        {
            Style = StyleFor(small ? "UndoStyle" : "BarStyle"),
            ColumnSpacing = 6
        };
        grid.ColumnDefinitions.Add(new ColumnDefinition());
        var text = Announced(new TextBlock
        {
            Text = message, FontSize = small ? 12 : 14, VerticalAlignment = VerticalAlignment.Center,
            TextWrapping = small ? TextWrapping.NoWrap : TextWrapping.Wrap, TextTrimming = TextTrimming.CharacterEllipsis
        }, AutomationLiveSetting.Assertive);
        ToolTipService.SetToolTip(text, message);
        grid.Children.Add(text);
        foreach (var (label, run) in actions)
        {
            bool close = label == Strings.Close;
            var action = new Button { Content = label, MinWidth = 0, MinHeight = 26, Padding = new Thickness(8, 3, 8, 3) };
            if (small || close) action.Style = StyleFor("Quiet");
            if (close)
            {
                action.Content = new FontIcon { Glyph = "\uE711", FontSize = 11 };
                Describe(action, label);
            }
            action.Click += (_, _) => run();
            Grid.SetColumn(action, grid.ColumnDefinitions.Count);
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            grid.Children.Add(action);
        }
        return grid;
    }
}
