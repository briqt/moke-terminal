// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Windows.Foundation;

namespace MokeTerminal;

// All notices share one strip over the top of the page. It never shares a row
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
    private bool held;
    private (ulong View, string Phase, string? Fallback, string Reason, bool Clean, string Name, string Code) noticeKey;

    private void SetupNotices()
    {
        Strip.SizeChanged += (_, _) => PlaceStrip();
        Root.SizeChanged += (_, _) => PlaceStrip();
        PageContent.SizeChanged += (_, _) => PlaceStrip();
        host.Drained += () => { if (shown != null) PlaceStrip(); };
        passing.Tick += (_, _) => { if (shown is { Passing: true } done) Withdraw(done); };
        // Reading it takes as long as it takes.
        void Hold(bool on) { held = on; Expire(); }
        Strip.PointerEntered += (_, _) => Hold(true);
        Strip.PointerExited += (_, _) => Hold(false);
        Strip.GotFocus += (_, _) => Hold(true);
        Strip.LostFocus += (_, _) => Hold(false);
        Root.ActualThemeChanged += (_, _) => InvertStrip();
        InvertStrip();
    }

    // The opposite theme gives the strip and its buttons their colors.
    // High contrast has only one.
    private void InvertStrip() =>
        Strip.RequestedTheme = Root.ActualTheme == ElementTheme.Light ? ElementTheme.Dark : ElementTheme.Light;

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
        string key = place is "terminal" or "storage" or "trust" ? place + "." + code : place;
        Notify(NoticeKind.Failure, key, message, row != null && Alive(row) ? row : null, passes: true);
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
        else Report(place, code, row);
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
                old.Actions.Length == 0 && actions.Length == 0)
            {
                shown = notice;
                shownText.Text = text;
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

    private void Withdraw(string key)
    {
        if (notices.RemoveAll(n => n.Key == key) > 0) UpdateStrip();
    }

    // A session shows its notices only while it is the one in front.
    // One that nobody has seen yet does not run out.
    private void UpdateStrip()
    {
        notices.RemoveAll(n => n.Row is { } row && !Alive(row));
        var next = notices.Where(n => n.Row == null || (n.Row == current && !offTerminal))
            .Where(n => n.Kind != NoticeKind.Undo || !settings)
            // The newest of a kind, and the kinds in their order.
            .Reverse().MinBy(n => n.Kind);
        if (next == shown) return;
        // Keep the keyboard on the action it was on, or on the first and
        // harmless one, never on another that took its place.
        var focused = StripFocus;
        string? pressed = next?.Key == shown?.Key ? focused?.Content as string : null;
        var state = focused?.FocusState ?? FocusState.Programmatic;
        shown = next;
        passing.Stop();
        shownText = null;
        stripBelow = null;
        Strip.Children.Clear();
        Strip.ColumnDefinitions.Clear();
        Strip.Visibility = next == null ? Visibility.Collapsed : Visibility.Visible;
        // It can go from under a resting pointer without any further event.
        if (next == null) held = false;
        else
        {
            FillStrip(next);
            Strip.UpdateLayout();
            PlaceStrip();
            Expire();
        }
        if (focused == null || host.Closing) return;
        if (next?.Actions.Length > 0)
            (Strip.Children.OfType<Button>().FirstOrDefault(b => pressed != null && b.Content as string == pressed) ?? StripButton)!.Focus(state);
        else RestorePageFocus();
    }

    private Button? StripFocus => Root.XamlRoot != null && FocusManager.GetFocusedElement(Root.XamlRoot) is Button at &&
        Strip.Children.Contains(at) ? at : null;

    private Button? StripButton => Strip.Children.OfType<Button>().FirstOrDefault();

    private void Expire()
    {
        passing.Stop();
        if (!held && shown is { Passing: true }) passing.Start();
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
        foreach (var (label, run) in notice.Actions)
        {
            var action = new Button { Content = label, Style = StyleFor("StripButton"), AllowFocusOnInteraction = false };
            action.Click += (_, _) => run();
            Cell(action, GridLength.Auto);
        }
        if (notice.Close is { } close)
        {
            var dismiss = new Button
            {
                Content = new FontIcon { Glyph = "\uE711", FontSize = 11 }, Style = StyleFor("StripButton"), AllowFocusOnInteraction = false
            };
            Describe(dismiss, Strings.Close);
            dismiss.Click += (_, _) => close();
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
        bool below = !offTerminal && form;
        if (!offTerminal && !form && attached)
        {
            int side = Native.moke_strip(host.Handle, bound,
                (uint)Math.Ceiling((Math.Max(top, 12) + Strip.ActualHeight) * Root.XamlRoot.RasterizationScale),
                stripBelow is { } was ? was ? 1 : 0 : -1);
            below = side < 0 ? stripBelow == true : side == 1;
        }
        stripBelow = below;
        var margin = new Thickness(left + 12, below ? 0 : top, Math.Max(0, Root.ActualWidth - left - page.ActualWidth) + 12, below ? 12 : 0);
        if (Strip.Margin != margin) Strip.Margin = margin;
        Strip.VerticalAlignment = below ? VerticalAlignment.Bottom : VerticalAlignment.Top;
    }

    // What a session needs to go on, at most two buttons.
    private void NotifySession(SessionRow row, string text, params (string Label, Action Run)[] actions) =>
        Notify(NoticeKind.Session, "session", text, row, actions: actions);

    private static TextBlock Announced(TextBlock text, AutomationLiveSetting live)
    {
        AutomationProperties.SetLiveSetting(text, live);
        text.Loaded += (_, _) =>
        {
            var peer = FrameworkElementAutomationPeer.FromElement(text) ?? FrameworkElementAutomationPeer.CreatePeerForElement(text);
            peer?.RaiseAutomationEvent(AutomationEvents.LiveRegionChanged);
        };
        return text;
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
                string brief = Strings.Failed(name, reason), details = code.Length > 0 ? Strings.ErrorNumber(code) : Strings.Help(reason);
                void Tell(bool full) => NotifySession(row, full ? brief + "\n" + details : brief,
                    (Strings.Retry, () => Restart(false)), (full ? Strings.HideDetails : Strings.Details, () => Tell(!full)));
                Tell(false);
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
