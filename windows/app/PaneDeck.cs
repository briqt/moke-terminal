// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Windows.Foundation;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    internal static readonly bool Splits = Environment.GetEnvironmentVariable("MOKE_SPLITS") == "1";
    private PaneLayout? layout;
    private (SessionRow Row, long Epoch)? waitingForPane;
    private (SessionRow Row, long Epoch)? revealing;
    private bool arrangingPanes, resizeQueued;
    internal bool BindingBusy;

    // A nested callback can find the native UI host borrowed by COM.
    // Retry the whole selection after the callback returns, never a single
    // stale surface operation against a panel that might have been reused.
    private bool RetryBinding(Action retry)
    {
        if (!BindingBusy) return false;
        BindingBusy = false;
        long epoch = navigationEpoch;
        return DispatcherQueue.TryEnqueue(() =>
        {
            if (epoch == navigationEpoch && !host.Closing) retry();
        });
    }

    private bool CanArrange => Splits && !offTerminal && !modal && host.Phase == ClosePhase.Ready;

    private PaneLayout? MeasurePanes(TabList.Tab tab, bool covered = false)
    {
        if (PageContent.XamlRoot == null) return null;
        double scale = PageContent.XamlRoot.RasterizationScale;
        int width = (int)Math.Round(PageContent.ActualWidth * scale);
        int height = (int)Math.Round(PageContent.ActualHeight * scale);
        if (width < 1 || height < 1) return null;
        var result = new PaneLayout(tab, width, height, scale, TerminalFont, covered);
        if (result.Busy) BindingBusy = true;
        return result.Slots.Count == 0 ? null : result;
    }

    private void ReceiveTabs(JsonElement data)
    {
        bool changed = tabs.Receive(data);
        if (!changed || !Splits) return;
        CancelSeparator();
        if (initialPanes != null) { StartRestoredPanes(); return; }
        if (waitingForPane is { } pending && pending.Epoch != navigationEpoch && tabs.Get(pending.Row.Id) != null)
            waitingForPane = null;
        ReconcilePanes();
    }

    private void ReconcilePanes()
    {
        if (!CanArrange || arrangingPanes) return;
        if (waitingForPane is { } opening && tabs.Get(opening.Row.Id) != null)
        {
            waitingForPane = null;
            if (opening.Epoch == navigationEpoch && Alive(opening.Row))
            {
                Switch(opening.Row);
                return;
            }
        }
        if (revealing != null || current is not { } row || !Alive(row) || tabs.Get(row.Id) == null) return;
        if (tabs.Visible(row.Id) != row.Id && FindSession(tabs.Visible(row.Id)) is { Hidden: false } front)
        {
            Switch(front);
            return;
        }
        bool rebind = view.Session != row || view.Bound != row.Id;
        if (!ShowPanes(row)) { RetryBinding(ReconcilePanes); return; }
        UpdateHeader();
        if (rebind) FocusTerminal();
    }

    private PaneView AddPane()
    {
        var pane = new PaneView(this, host, hwnd);
        panes.Add(pane);
        PageContent.Children.Add(pane);
        NoticeLayer.Children.Add(pane.Strip);
        return pane;
    }

    private bool DropPane(PaneView pane)
    {
        if (!pane.Detach()) return false;
        pane.Stop();
        NoticeLayer.Children.Remove(pane.Strip);
        PageContent.Children.Remove(pane);
        panes.Remove(pane);
        return true;
    }

    private void ResizePanes()
    {
        if (!CanArrange || arrangingPanes || resizeQueued) return;
        resizeQueued = true;
        DispatcherQueue.TryEnqueue(() =>
        {
            resizeQueued = false;
            if (!CanArrange || current == null || revealing != null) return;
            ArrangePanes(current);
            foreach (var pane in panes) pane.Resize();
        });
    }

    private void ArrangePanes(SessionRow row)
    {
        var tab = tabs.Get(row.Id);
        var nextLayout = tab is { Views.Length: > 1 } ? MeasurePanes(tab) : null;
        if (tab is { Views.Length: > 1 } && nextLayout == null)
        {
            RetryBinding(ResizePanes);
            return;
        }
        if (separatorDrag != null && (nextLayout == null || nextLayout.Scale != layout?.Scale ||
            nextLayout.CellWidth != layout.CellWidth || nextLayout.CellHeight != layout.CellHeight ||
            !layout.Slots.SequenceEqual(nextLayout.Slots))) CancelSeparator();
        layout = nextLayout;
        foreach (var pane in panes) PlacePane(pane, pane.Session?.Id ?? 0);
        ShowDividers();
        if (!holdingPointer) pointerPane = PointerOwner();
        UpdatePaneTitles();
    }

    private void PlacePane(PaneView pane, ulong id)
    {
        if (layout != null && layout.Slots.TryGetValue(id, out var rect))
        {
            double scale = layout.Scale;
            pane.HorizontalAlignment = HorizontalAlignment.Left;
            pane.VerticalAlignment = VerticalAlignment.Top;
            pane.Margin = new Thickness(rect.Left / scale, (rect.Top + layout.Strip) / scale, 0, 0);
            pane.Width = rect.Width / scale;
            pane.Height = Math.Max(0, rect.Height - layout.Strip) / scale;
            pane.Clip = new RectangleGeometry { Rect = new Rect(0, 0, pane.Width, pane.Height) };
            pane.SetSplitEdge();
        }
        else
        {
            pane.Clip = null;
            pane.Margin = default;
            pane.Width = pane.Height = double.NaN;
            pane.HorizontalAlignment = HorizontalAlignment.Stretch;
            pane.VerticalAlignment = VerticalAlignment.Stretch;
            pane.SetEdge(!narrow && !compact);
        }
    }

    // Keep the panel for every surviving view. The current pane is a
    // keyboard choice, independent of its order in the visual tree.
    private bool ShowPanes(SessionRow row)
    {
        if (arrangingPanes || !Alive(row)) return false;
        var tab = tabs.Get(row.Id);
        var nextLayout = tab is { Views.Length: > 1 } ? MeasurePanes(tab) : null;
        if (tab is { Views.Length: > 1 } && nextLayout == null) return false;
        List<SessionRow> visible = nextLayout == null ? [row] :
            [.. tab!.Views.Where(nextLayout.Slots.ContainsKey).Select(FindSession).OfType<SessionRow>().Where(Alive)];
        if (!visible.Contains(row)) return false;
        arrangingPanes = true;
        try
        {
            CancelSeparator();
            layout = nextLayout;
            if (view.Session != row) view.YieldInput();
            var free = new Queue<PaneView>(panes.Where(p => p.Session == null || !visible.Contains(p.Session)));
            var targets = new List<(SessionRow Row, PaneView Pane)>();
            foreach (var item in visible)
            {
                var pane = panes.Find(p => p.Session == item) ??
                    (free.TryDequeue(out var unused) ? unused : AddPane());
                targets.Add((item, pane));
                pane.Visibility = Visibility.Visible;
                PlacePane(pane, item.Id);
            }
            while (free.TryDequeue(out var unusedPane))
                if (!DropPane(unusedPane)) return false;
            PageContent.UpdateLayout();
            foreach (var (item, pane) in targets)
            {
                if (!pane.Bind(item)) return false;
                if (row == item) view = pane;
                pane.Resize();
                pane.PlaceStrip();
            }
            if (!view.SelectInput()) return false;
            current = row;
            ShowDividers();
            if (!holdingPointer) pointerPane = PointerOwner();
            ShowPaper();
            foreach (var item in visible)
                if (initialPanes == null && item != row && item.Remote is { Deferred: true }) StartConnection(item);
            return true;
        }
        finally { arrangingPanes = false; }
    }

    private JsonObject? SplitPlacement(SessionRow row, string side)
    {
        if (!CanArrange || !Alive(row) || waitingForPane != null || tabs.Revision is not { } revision ||
            tabs.Get(row.Id) is not { } tab || MeasurePanes(tab) is not { } frame) return null;
        var args = frame.Place(new()
        {
            ["ask"] = "place", ["view"] = next + 1, ["drag"] = "tab",
            ["source"] = new JsonObject { ["root"] = new JsonObject { ["pane"] = next + 1 } },
            ["target"] = row.Id, ["zone"] = side
        });
        if (args == null) return null;
        args["target"] = row.Id;
        args["side"] = side;
        args["revision"] = revision;
        return args;
    }

    private void SplitPane(SessionRow row, string side)
    {
        if (!Alive(row)) return;
        if (row.Remote is { } login) Open(target: login.Target, splitAt: row, side: side);
        else Open(duplicate: row, splitAt: row, side: side);
    }

    internal void ActivatePane(PaneView pane, SessionRow row, bool focus = true)
    {
        if (!CanArrange || arrangingPanes || pane == view || pane.Bound != row.Id || !Alive(row)) return;
        Switch(row, focus: focus);
    }

    private bool Reveal(SessionRow row, ulong? retry = null)
    {
        if (tabs.Revision is not { } revision) return false;
        var request = (row, navigationEpoch);
        revealing = request;
        if (retry == null)
        {
            CancelSeparator();
            foreach (var pane in panes)
                if (!pane.Pause())
                {
                    revealing = null;
                    return RetryBinding(() => Switch(row));
                }
        }
        if (host.Send("layout", row.Id, new()
        {
            ["kind"] = "zoom", ["enabled"] = true, ["revision"] = Math.Max(revision, retry ?? 0)
        }, reply =>
        {
            if (reply.Ok()) tabs.Receive(reply.Field("data"));
            if (revealing != request) { ReconcilePanes(); return; }
            revealing = null;
            if (!CanArrange || !Alive(row)) return;
            if (tabs.Visible(row.Id) == row.Id) Switch(row);
            else if (retry == null && reply.Str("code") == "stale") Reveal(row, reply.Number("revision"));
            else ReconcilePanes();
        })) return true;
        revealing = null;
        ReconcilePanes();
        return false;
    }
}
