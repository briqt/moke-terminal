// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;

namespace MokeTerminal;

// Keep pending messages for background sessions. Each visible page owns
// the controls, placement and timer for the message it displays.
public sealed partial class MainWindow
{
    // The first of these is shown. An offer waits a moment for a failure,
    // which would otherwise never be seen beside an offer nobody takes up.
    internal enum NoticeKind { Undo, Session, Failure, Offer, Status }

    // A notice belongs to one session, or to the window when Row is null.
    internal sealed class Notice(NoticeKind kind, string key, SessionRow? row)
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
    private readonly NoticeStrip pageStrip;

    private void PlacePageStrip()
    {
        if (pageStrip.Shown == null || host.Closing || Root.XamlRoot == null) return;
        pageStrip.PlaceOver(settings ? OptionsLayer : PageContent, 10);
    }

    internal bool Alive(SessionRow row) => !row.Hidden && sessions.Contains(row);

    /// The shared layer decides whether a failure is worth telling and where.
    internal void Report(string place, string code, SessionRow? row = null, string? message = null,
        Action<string>? inPlace = null, bool? attached = null)
    {
        if (host.Closing) return;
        // Part of this paste is in the terminal, whichever window has the keyboard by now.
        if (place == "paste" && code == "interrupted") attached = null;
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
        else Report(place, code, row, attached: place == "paste" ? row == current && !offTerminal && this.view.HasFocus && this.view.CanType : null);
    }

    // One notice for one thing: a new text replaces the old one in place.
    internal void Notify(NoticeKind kind, string key, string text, SessionRow? row = null,
        bool passes = false, Action? close = null, params (string Label, Action Run)[] actions)
    {
        if (host.Closing) return;
        int at = notices.FindIndex(n => n.Key == key && n.Row == row);
        // The same sentence for another reason is no second notice either.
        if (at < 0) at = notices.FindIndex(n => n.Kind == kind && n.Row == row && n.Text == text);
        var notice = new Notice(kind, key, row) { Text = text, Passing = passes, Close = close, Actions = actions };
        if (at < 0) notices.Add(notice);
        else notices[at] = notice;
        UpdateStrip();
    }

    internal void Withdraw(Notice notice)
    {
        notices.Remove(notice);
        UpdateStrip();
    }

    internal void Withdraw(string key, SessionRow? row = null)
    {
        if (notices.RemoveAll(n => n.Key == key && (row == null || n.Row == row)) > 0) UpdateStrip();
    }

    internal void UpdateStrip()
    {
        notices.RemoveAll(n => n.Row is { } row && !Alive(row));
        Notice? Next(SessionRow? row, bool includeWindow) => notices
            .Where(n => !expandOnce && (n.Row == null ? includeWindow : n.Row == row))
            .Where(n => n.Key != "upload.failed" || n.Row?.Remote?.Stage == "ready")
            .Where(n => n.Kind != NoticeKind.Undo || !settings)
            .Reverse().MinBy(n => n.Kind);
        bool separate = offTerminal || current == null || panes.Count != 1 || panes[0].Session == null;
        pageStrip.Show(separate ? Next(null, true) : null);
        foreach (var pane in panes)
        {
            var row = pane.Session;
            pane.ShowNotice(offTerminal || row == null ? null : Next(row, !separate),
                row == null ? null : notices.Find(n => n.Row == row && n.Key == "upload.failed"));
        }
    }

    internal void ClearSessionNotices(SessionRow? row)
    {
        if (row != null) notices.RemoveAll(n => n.Row == row && n.Key is "session" or "fallback" or "control");
    }

    internal void ShowInputSettings() => Settings(input);

    internal static TextBlock Announced(TextBlock text, AutomationLiveSetting live)
    {
        AutomationProperties.SetLiveSetting(text, live);
        text.Loaded += (_, _) => Announce(text);
        return text;
    }

    internal static void Announce(TextBlock text)
    {
        var peer = FrameworkElementAutomationPeer.FromElement(text) ?? FrameworkElementAutomationPeer.CreatePeerForElement(text);
        peer?.RaiseAutomationEvent(AutomationEvents.LiveRegionChanged);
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
