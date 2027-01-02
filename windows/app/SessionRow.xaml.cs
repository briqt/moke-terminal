// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Globalization;
using System.Text.Json;
using Microsoft.UI.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Windows.System;

namespace MokeTerminal;

public sealed partial class SessionRow : UserControl
{
    internal ulong Id { get; }
    internal JsonElement State { get; private set; }
    internal Connection? Remote { get; }
    internal string GroupId => Remote?.Target.Id ?? "";
    internal string Caption => Remote is { Pending: true, Attempt: > 0 } ? Strings.ChooseRemote :
        State.Str("title") is { Length: > 0 } title ? title : Remote?.Target.Label ?? "";
    internal string? Fallback;
    internal bool HasSelection, CloseAfterLogin;
    internal bool NeedsAttention => State.Str("mark") == "attention";
    internal bool Ticking => (Remote == null || Remote.Stage == "ready") && State.Str("detail") is "running" or "done";
    internal bool Hidden { get; set; }
    internal bool Editing => Editor.Visibility == Visibility.Visible;
    internal bool MenuOpen => actions.IsOpen;
    internal event Action? Selected, Duplicate, CloseRequested, EditCancelled, EditRequested;
    internal event Action<MenuFlyout>? FillActions;
    internal event Action? BrowseRemote;
    internal event Action<RemoteItem>? RenameRemote;
    private MenuFlyoutItem? renameRemote;
    private RemoteItem? own;
    internal void SetManagedSession(RemoteItem? item)
    {
        own = item;
        if (renameRemote != null) renameRemote.Visibility = item == null ? Visibility.Collapsed : Visibility.Visible;
    }
    private MenuFlyoutItem? remoteItem;
    internal void EnableRemoteList(bool enabled)
    {
        if (remoteItem != null) remoteItem.IsEnabled = enabled;
    }
    internal event Action<string>? Renamed;

    private bool hovering;
    private long updated;
    private string fullDetail = "";
    private TitleEdit edit;
    private readonly MenuFlyout actions = new();
    internal void AddTerminalActions(MenuFlyout menu, Action<Action> choose)
    {
        ulong attempt = Remote?.Attempt ?? 0;
        var original = own;
        void Add(string text, Action run, bool enabled = true)
        {
            var item = new MenuFlyoutItem { Text = text, IsEnabled = enabled };
            item.Click += (_, _) => choose(() =>
            {
                if (!Hidden && (Remote?.Attempt ?? 0) == attempt) run();
            });
            menu.Items.Add(item);
        }
        menu.Items.Add(new MenuFlyoutSeparator());
        Add(Strings.Rename, () => EditRequested?.Invoke());
        if (Remote == null) Add(Strings.Duplicate, () => Duplicate?.Invoke());
        if (Remote?.Target.Tmux == true)
        {
            menu.Items.Add(new MenuFlyoutSeparator());
            Add(Strings.HostSessions, () => BrowseRemote?.Invoke(), remoteItem?.IsEnabled == true);
            if (original != null) Add(Strings.RenameRemote, () =>
            {
                if (own?.Token == original.Token && own.Name == original.Name) RenameRemote?.Invoke(original);
            });
        }
        menu.Items.Add(new MenuFlyoutSeparator());
        Add(Strings.CloseSession, () => CloseRequested?.Invoke());
    }


    internal SessionRow(ulong id, RemoteHost? target)
    {
        InitializeComponent();
        Id = id;
        if (target != null) Remote = new(target);
        AutomationProperties.SetName(Editor, Strings.Rename);
        AutomationProperties.SetName(Dismiss, Strings.CloseSession);
        ToolTipService.SetToolTip(Dismiss, Strings.CloseSession);
        ActivateRow.Click += (_, _) =>
        {
            // WinUI raises the second Click after DoubleTapped opened the editor.
            if (Editor.Visibility != Visibility.Visible) Selected?.Invoke();
        };
        ActivateRow.AddHandler(DoubleTappedEvent, new DoubleTappedEventHandler((_, e) =>
        {
            e.Handled = true;
            Edit();
        }), true);
        void Item(string label, Action run)
        {
            var item = new MenuFlyoutItem { Text = label };
            item.Click += (_, _) => DispatcherQueue.TryEnqueue(() => { if (IsLoaded && !Hidden) run(); });
            actions.Items.Add(item);
        }
        Item(Strings.Rename, Edit);
        if (Remote == null) Item(Strings.Duplicate, () => Duplicate?.Invoke());
        if (target?.Tmux == true || target?.Lookup != null)
        {
            remoteItem = new MenuFlyoutItem { Text = Strings.HostSessions, IsEnabled = false };
            remoteItem.Click += (_, _) => DispatcherQueue.TryEnqueue(() =>
            {
                if (IsLoaded && !Hidden) BrowseRemote?.Invoke();
            });
            actions.Items.Add(remoteItem);
            renameRemote = new MenuFlyoutItem { Text = Strings.RenameRemote, Visibility = Visibility.Collapsed };
            RemoteItem? shown = null;
            ulong attempt = 0;
            actions.Opening += (_, _) => { shown = own; attempt = Remote!.Attempt; };
            renameRemote.Click += (_, _) =>
            {
                var original = shown;
                var owner = attempt;
                DispatcherQueue.TryEnqueue(() =>
                {
                    if (original != null && IsLoaded && !Hidden && Remote!.Attempt == owner &&
                        own?.Token == original.Token && own.Name == original.Name)
                        RenameRemote?.Invoke(original);
                });
            };
            actions.Items.Add(renameRemote);
        }
        Item(Strings.CloseSession, () => CloseRequested?.Invoke());
        int fixedItems = actions.Items.Count;
        actions.Opening += (_, _) =>
        {
            while (actions.Items.Count > fixedItems) actions.Items.RemoveAt(actions.Items.Count - 1);
            FillActions?.Invoke(actions);
        };
        ActivateRow.ContextFlyout = actions;
        Dismiss.Click += (_, _) => CloseRequested?.Invoke();
        Row.PointerEntered += (_, _) => { hovering = true; ShowClose(); };
        Row.PointerExited += (_, _) => { hovering = false; ShowClose(); };
        Row.GotFocus += (_, _) => ShowClose();
        Row.LostFocus += (_, _) => ShowClose();
        Editor.LostFocus += (_, _) => FinishEdit(true);
        bool composing = false;
        Editor.TextCompositionStarted += (_, _) => composing = true;
        Editor.TextCompositionEnded += (_, _) => composing = false;
        Editor.KeyDown += (_, e) =>
        {
            if (composing || e.Key is not (VirtualKey.Enter or VirtualKey.Escape)) return;
            e.Handled = true;
            FinishEdit(e.Key == VirtualKey.Enter);
            if (e.Key == VirtualKey.Escape) EditCancelled?.Invoke();
            else Selected?.Invoke();
        };
        FoldButton.Click += (_, _) => FoldRequested?.Invoke();
        DetailArea.SizeChanged += (_, _) => FitPath();
        Update(default);
    }

    private void ShowClose()
    {
        bool show = hovering || ActivateRow.FocusState == FocusState.Keyboard || Dismiss.FocusState != FocusState.Unfocused;
        Dismiss.Visibility = show ? Visibility.Visible : Visibility.Collapsed;
        Marks.Visibility = show ? Visibility.Collapsed : Visibility.Visible;
    }

    internal void Edit()
    {
        DetailArea.Opacity = Label.Opacity = 0;
        edit = TitleEdit.Of(State);
        Editor.Text = edit.Text;
        // What the row shows when this is left blank.
        Editor.PlaceholderText = edit.Automatic is { Length: > 0 } automatic ? automatic : State.Str("remoteName");
        Editor.Visibility = Visibility.Visible;
        Editor.Focus(FocusState.Programmatic);
        Editor.SelectAll();
    }

    private void FinishEdit(bool save)
    {
        if (Editor.Visibility != Visibility.Visible) return;
        Editor.Visibility = Visibility.Collapsed;
        DetailArea.Opacity = Label.Opacity = 1;
        if (save && edit.Save(Editor.Text) is { } title) Renamed?.Invoke(title);
    }

    internal void HighlightRow(bool current)
    {
        Highlight.Visibility = current ? Visibility.Visible : Visibility.Collapsed;
    }

    internal void Update(JsonElement value)
    {
        State = value.ValueKind == JsonValueKind.Undefined ? default : value.Clone();
        if (remoteItem != null) remoteItem.Visibility = Remote?.Target.Tmux == true ? Visibility.Visible : Visibility.Collapsed;
        updated = Environment.TickCount64;
        RefreshState();
    }

    internal event Action? FoldRequested;
    private string? tabCaption, tabMark;
    internal string Mark => Remote?.Deferred == true ? "none" : Remote?.Stage switch
    {
        "disconnected" => "disconnected",
        "connecting" => "none",
        _ => State.Str("mark")
    };

    internal void TabPosition(bool first, bool last, bool folded, JsonElement display)
    {
        bool grouped = display.ValueKind == JsonValueKind.Object;
        TabEdge.BorderThickness = grouped ? new Thickness(1, first ? 1 : 0, 1, last ? 1 : 0) : default;
        Row.CornerRadius = TabEdge.CornerRadius = grouped
            ? new CornerRadius(first ? 4 : 0, first ? 4 : 0, last ? 4 : 0, last ? 4 : 0)
            : new CornerRadius(4);
        Margin = new Thickness(4, 0, 4, grouped && !last ? 0 : 2);
        FoldButton.Visibility = first ? Visibility.Visible : Visibility.Collapsed;
        if (first)
        {
            FoldGlyph.Glyph = folded ? "\uE76C" : "\uE70D";
            MainWindow.Describe(FoldButton, Strings.FoldTab(folded));
        }
        string? caption = grouped && (folded || display.Flag("crossHost")) ? display.Field("captions")[0].GetString() : null;
        string? mark = folded ? display.Str("mark") : null;
        if (tabCaption == caption && tabMark == mark) return;
        tabCaption = caption;
        tabMark = mark;
        RefreshState();
    }

    internal void RefreshState()
    {
        var endpoint = Remote?.EditedHost == null ? State.Str("endpoint") : "";
        Label.Text = tabCaption ?? (endpoint.Length == 0 ? Caption : $"{endpoint} · {Caption}");
        ToolTipService.SetToolTip(ActivateRow, endpoint.Length == 0 && tabCaption == null ? null : Label.Text);
        Label.TextWrapping = Remote?.Pending == true && endpoint.Length == 0 ? TextWrapping.Wrap : TextWrapping.NoWrap;
        Label.FontWeight = State.Flag("bold") ? FontWeights.SemiBold : FontWeights.Normal;
        var mark = tabMark ?? Mark;
        Attention.Visibility = mark == "attention" ? Visibility.Visible : Visibility.Collapsed;
        Failed.Visibility = mark == "failed" ? Visibility.Visible : Visibility.Collapsed;
        Unread.Visibility = mark == "unread" ? Visibility.Visible : Visibility.Collapsed;
        Disconnected.Visibility = mark == "disconnected" ? Visibility.Visible : Visibility.Collapsed;
        Ended.Visibility = mark == "ended" ? Visibility.Visible : Visibility.Collapsed;
        Progress.IsActive = mark == "progress";
        bool ended = Remote == null ? State.Str("phase") is "ended" or "failed" : Remote.Stage == "disconnected";
        VisualStateManager.GoToState(this, ended ? "Inactive" : "Active", false);
        VisualStateManager.GoToState(this, State.Str("mark") == "failed" ? "FailedDetail" : "NormalDetail", false);
        Tick();
        AutomationProperties.SetName(ActivateRow, $"{Label.Text} {fullDetail}");
    }

    private bool pathDetail;
    internal void Tick()
    {
        string next = Remote?.Deferred == true ? Strings.NotConnected :
            Remote?.Cancelling == true ? Strings.Cancelling :
            Remote?.Management is { } operation
            ? operation.Question != null ? Strings.LoginStage("login") : Strings.RemoteChange(operation.Create, operation.Name)
            : Remote?.Stage switch
        {
            // Which host it is matters most while the remote session is still to be chosen.
            null or "ready" or "selecting" => Strings.Detail(State, (Environment.TickCount64 - updated) / 1000),
            "disconnected" => Strings.Disconnected,
            var stage => Strings.LoginStage(stage)
        };
        next = State.Str("detailBefore") + next + State.Str("detailAfter");
        bool path = State.Flag("detailPath") && (Remote == null ||
            !Remote.Deferred && !Remote.Cancelling && Remote.Management == null && Remote.Stage is "ready" or "selecting");
        if (next == fullDetail && path == pathDetail) return;
        pathDetail = path;
        fullDetail = next;
        DetailArea.Visibility = next.Length == 0 ? Visibility.Collapsed : Visibility.Visible;
        FitPath();
    }

    // Trim at grapheme boundaries and keep the leaf of a long path visible.
    private void FitPath()
    {
        Detail.TextWrapping = Remote?.Stage == "trust" ? TextWrapping.Wrap : TextWrapping.NoWrap;
        Detail.Text = fullDetail;
        double width = DetailArea.ActualWidth;
        if (width < 1 || fullDetail.Length == 0 || !pathDetail) return;
        bool Fits()
        {
            Detail.Measure(new Windows.Foundation.Size(double.PositiveInfinity, double.PositiveInfinity));
            return Detail.DesiredSize.Width <= width;
        }
        if (Fits()) return;
        var starts = StringInfo.ParseCombiningCharacters(fullDetail);
        int lo = 0, hi = starts.Length - 1;
        while (lo < hi)
        {
            int mid = (lo + hi) / 2;
            Detail.Text = "…" + fullDetail[starts[mid]..];
            if (Fits()) hi = mid;
            else lo = mid + 1;
        }
        Detail.Text = "…" + fullDetail[starts[lo]..];
    }
}
