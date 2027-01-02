// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using static MokeTerminal.MainWindow;

namespace MokeTerminal;

public sealed partial class PaneView
{
    private readonly NoticeStrip strip;
    internal Grid Strip => strip.Element;
    private SessionRow? noticeSource;
    private bool? stripBelow;
    private (SessionRow? Row, bool Form, bool Ended) stripPage;
    private (ulong View, string Phase, string? Fallback, string Reason, bool Clean, string Name, string Code) noticeKey;

    private void InvertStrip() =>
        InterruptedUpload.RequestedTheme = Strip.RequestedTheme = ActualTheme == ElementTheme.Light ? ElementTheme.Dark : ElementTheme.Light;

    internal void ShowNotice(Notice? next, Notice? failedUpload)
    {
        UpdateInterruptedUpload(failedUpload);
        if (strip.Shown?.Key != next?.Key || strip.Shown?.Row != next?.Row) stripBelow = null;
        strip.Show(next);
    }

    internal void PlaceStrip()
    {
        if (strip.Shown is not { } shown || host.Closing || XamlRoot == null || ActualWidth <= 0) return;
        double top = Finding ? 18 + FindBar.ActualHeight : 10;
        bool form = LoginPane.Visibility == Visibility.Visible || ChoosePane.Visibility == Visibility.Visible;
        // Where it was says nothing about another page or session.
        bool ended = shown is { Kind: NoticeKind.Session, Row: { } row } &&
            (row.Remote is { } login ? login.Stage == "disconnected" && login.Command == 0 :
                row.State.Str("phase") is "ended" or "failed");
        var at = (current, form, ended);
        if (at != stripPage) stripBelow = null;
        stripPage = at;
        bool? below = form;
        if (!form && attached)
        {
            double inset = ended ? 12 : Math.Max(top, 12);
            int side = Native.moke_strip(host.Handle, bound,
                (uint)Math.Ceiling((inset + Strip.ActualHeight) * XamlRoot.RasterizationScale),
                stripBelow is { } was ? was ? 1 : 0 : -1, ended ? 1 : 0);
            // Undecided before the terminal has shown a picture.
            below = side < 0 ? stripBelow : side == 1;
        }
        bool low = below == true;
        bool moved = low != (stripBelow == true);
        stripBelow = below;
        strip.PlaceOver(this, top, low);
        if (moved) strip.HoldPointer(false);
    }

    // Keep actions attached to the session that raised the notice.
    private void NotifySession(SessionRow row, string text, params (string Label, Action Run)[] actions) =>
        window.Notify(NoticeKind.Session, "session", text, row, actions: actions);

    // The original error or a hint comes on request, in the same place.
    private void NotifyDetails(SessionRow row, string text, string details, (string Label, Action Run) next,
        bool full = false, Action? edit = null)
    {
        var message = full ? text + "\n" + details : text;
        (string, Action) toggle = (full ? Strings.HideDetails : Strings.Details,
            () => NotifyDetails(row, text, details, next, !full, edit));
        if (edit != null) NotifySession(row, message, toggle, (Strings.EditHost, edit), next);
        else NotifySession(row, message, next, toggle);
    }

    // Launch failures have an actionable, persistent notice on the affected view.
    private void UpdateNotice()
    {
        var row = current;
        string phase = row?.State.Str("phase") ?? "";
        var key = window.Browsing || row == null || row.Remote != null ? default :
            (row.Id, phase, row.Fallback, row.State.Str("reason"), row.State.Flag("clean"),
                row.State.Str("name"), row.State.Field("detailCode").ToString());
        if (key == noticeKey) return;
        window.ClearSessionNotices(noticeSource);
        noticeKey = key;
        noticeSource = key == default ? null : row;
        if (!window.Browsing && row is { Remote: null }) Explain();
        window.UpdateStrip();

        void Explain()
        {
            string name = row.State.Str("name");
            void Restart(bool clean)
            {
                if (current != row || host.Closing) return;
                FocusTerminal();
                host.Send("restart", row.Id, new() { ["clean"] = clean }, result => window.LaunchResult(row, result));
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
                window.Notify(NoticeKind.Offer, "fallback", text, row,
                    close: () => { row.Fallback = null; UpdateNotice(); }, actions: (Strings.ChangeDefault, () => window.ShowInputSettings()));
        }
    }
}
