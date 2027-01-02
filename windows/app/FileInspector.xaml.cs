// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Windows.ApplicationModel.DataTransfer;
using Windows.System;
using static MokeTerminal.MainWindow;

namespace MokeTerminal;

public sealed partial class FileInspector : UserControl
{
    private readonly MainWindow window;
    private readonly Host host;
    private SessionRow? session;
    private ulong view, sent;
    private long visibility, submission;
    private bool accepted, syncing, composing;
    private string? filterRequest;
    private ulong? destination;
    private FileListing listing = new();
    private MenuFlyout? menu;
    private static readonly Dictionary<string, string> labels = [];
    internal static string Word(string name)
    {
        if (!labels.TryGetValue(name, out string? label))
            labels[name] = label = Native.Message("files.ui." + name, Strings.Language == "zh") ?? "";
        return label;
    }

    internal bool HasFocus { get; private set; }
    internal bool Busy => menu != null || composing;
    internal bool Overlay
    {
        get => Cover.Visibility == Visibility.Visible;
        set => Cover.Visibility = value ? Visibility.Visible : Visibility.Collapsed;
    }

    internal FileInspector(MainWindow owner, Host process)
    {
        window = owner;
        host = process;
        InitializeComponent();
        GotFocus += (_, _) => HasFocus = true;
        LostFocus += (_, _) => HasFocus = ContainsFocus(this);
        Describe(FilterButton, Word("filter") + " (Ctrl+F)");
        Describe(Refresh, Word("refresh") + " (F5)");
        Describe(More, Word("more"));
        Describe(Follow, Word("follow"));
        Describe(Up, Word("parent"));
        AutomationProperties.SetName(Files, Word("title"));
        AutomationProperties.SetName(PathBox, Word("location"));
        AutomationProperties.SetName(Filter, Word("filter"));
        Filter.PlaceholderText = Word("filterHere");
        Follow.Click += (_, _) => Navigate("follow");
        Refresh.Click += (_, _) => Navigate("refresh");
        More.Click += (_, _) => ShowActions(More, false);
        Up.Click += (_, _) => Navigate("parent");
        Retry.Click += (_, _) => Recover();
        Trail.Tapped += (_, e) =>
        {
            if (!e.Handled && !listing.Disconnected) EditPath();
        };
        Trail.SizeChanged += (_, _) => DrawPath();
        FilterButton.Click += (_, _) => ShowFilter(Filter.Visibility != Visibility.Visible);
        foreach (var text in new[] { PathBox, Filter })
        {
            text.TextCompositionStarted += (_, _) => composing = true;
            text.TextCompositionEnded += (_, _) => composing = false;
            text.KeyDown += EditKey;
        }
        Filter.TextChanging += (_, _) =>
        {
            if (!syncing && Filter.Visibility == Visibility.Visible)
            {
                filterRequest = Filter.Text;
                Configure();
            }
        };
        PathBox.TextChanging += (_, _) =>
        {
            if (syncing) return;
            CancelSubmission();
            listing.Error = default;
            Status();
        };
        SetupTable();
    }

    private bool ContainsFocus(DependencyObject element)
    {
        if (XamlRoot == null) return false;
        for (var node = FocusManager.GetFocusedElement(XamlRoot) as DependencyObject;
            node != null; node = VisualTreeHelper.GetParent(node))
            if (node == element) return true;
        return false;
    }

    internal void FocusList()
    {
        if (view == 0) return;
        int index = Files.SelectedIndex;
        if (index < 0 || Files.ContainerFromIndex(index) == null)
            index = Math.Max(0, (Files.ItemsPanelRoot as ItemsStackPanel)?.FirstVisibleIndex ?? 0);
        if (index < keys.Length && Files.ContainerFromIndex(index) is ListViewItem item &&
            item.Focus(FocusState.Keyboard)) return;
        if (!Files.Focus(FocusState.Programmatic)) FilterButton.Focus(FocusState.Programmatic);
        focusAfterReset = true;
    }

    internal void Bind(SessionRow? row, bool retry)
    {
        if (row != session)
        {
            Leave();
            session = row;
            view = row?.Id ?? 0;
            DrawPath();
        }
        if (sent == view) return;
        ulong previous = sent;
        ulong target = view;
        long ticket = ++visibility;
        void Failed(string code)
        {
            if (ticket != visibility) return;
            sent = previous;
            if (retry && code is ("files.stale" or "busy")) window.RetryFileBinding();
            else if (code is not ("busy" or "files.stale")) Issue(code);
        }
        if (Send(target == 0 ? previous : target, "visible", new() { ["visible"] = target != 0 }, reply =>
        {
            if (!reply.Ok()) Failed(reply.Str("code"));
        })) sent = target;
        else Failed("busy");
    }

    internal void Leave()
    {
        menu?.Hide();
        EndPointerSelection();
        SaveAnchor();
        CancelSubmission();
        ++visibility;
        composing = false;
        session = null;
        oldTrail = default;
        view = 0;
        listing = new();
        syncing = true;
        filterRequest = null;
        Filter.Text = "";
        PathBox.Text = "";
        Filter.Visibility = PathBox.Visibility = Visibility.Collapsed;
        Trail.Visibility = Tools.Visibility = Visibility.Visible;
        ResetTable();
        syncing = false;
        Status();
    }

    private bool Send(ulong id, string action, JsonObject args, Action<JsonElement>? complete = null)
    {
        if (id == 0 || host.Closing) return false;
        args["action"] = action;
        return host.Send("files", id, args, complete ?? (reply =>
        {
            if (id != view || reply.Ok() || action is "anchor" or "interaction" or "nativeReply") return;
            if (reply.Str("code") is not ("files.itemChanged" or "files.stale")) Issue(reply.Str("code"));
        }));
    }

    private void Issue(string code)
    {
        if (Native.Message(code, Strings.Language == "zh") is { Length: > 0 } message)
            ShowIssue(message);
    }

    private void ShowIssue(string text)
    {
        if (text.Length > 0) window.Notify(NoticeKind.Failure, "files", text, session, passes: true);
    }

    private bool Command(string action, JsonObject? args = null, Action<JsonElement>? complete = null)
    {
        args ??= new();
        args["revision"] = listing.Revision;
        return Send(view, action, args, complete);
    }

    internal void Receive(ulong id, JsonElement data)
    {
        var kind = data.Str("kind");
        if (kind == "native") { NativeRequest(id, data); return; }
        if (kind == "notice")
        {
            if (id == 0 || id == view) ShowIssue(data.Field("reason").Str("text"));
            return;
        }
        if (id == 0 || id != view || id != sent) return;
        var before = listing.Location;
        var change = listing.Apply(data);
        if (change == FileListing.Change.None) return;
        if (kind == "location")
        {
            bool moved = before.ValueKind != JsonValueKind.Object ||
                !JsonElement.DeepEquals(before.Field("location"), data.Field("location"));
            if (moved || data.Str("filter") == filterRequest) filterRequest = null;
            if (moved || filterRequest == null && !ContainsFocus(Filter))
            {
                syncing = true;
                Filter.Text = data.Str("filter");
                if (Filter.Text.Length > 0) Filter.Visibility = Visibility.Visible;
                else if (moved) ShowFilter(false);
                syncing = false;
            }
            if (accepted) destination = data.Number("revision");
            DrawPath();
        }
        if (kind == "navigationError") CancelSubmission();
        if (kind == "reset") ResetTable();
        else UpdateTable(change, data);
        if (kind == "end" && accepted && destination == listing.Revision) EndPath();
        if (change.HasFlag(FileListing.Change.Status)) Status();
    }

    private void NativeRequest(ulong id, JsonElement request)
    {
        string status = "cancelled";
        if (id == sent && view == id && request.Str("operation") == "copy")
        {
            try
            {
                var content = new DataPackage();
                content.SetText(request.Str("text"));
                Clipboard.SetContent(content);
                status = "ok";
            }
            catch (Exception) { window.Report("copy", "clipboard"); }
        }
        Send(id, "nativeReply", new()
        {
            ["request"] = request.Number("request"), ["result"] = new JsonObject { ["status"] = status }
        });
    }

    private void Status()
    {
        bool error = listing.Error.ValueKind == JsonValueKind.Object;
        var reason = error ? listing.Error : listing.Status;
        string note = reason.Str("text");
        bool center = !error && note.Length > 0 && listing.Rows.Count == 0;
        Grid.SetRow(MessageArea, center ? 3 : 2);
        MessageArea.VerticalAlignment = center ? VerticalAlignment.Center : VerticalAlignment.Top;
        MessageArea.Visibility = note.Length == 0 ? Visibility.Collapsed : Visibility.Visible;
        if (MessageText.Text != note)
        {
            MessageText.Text = note;
            if (note.Length > 0) Announce(MessageText);
        }
        var label = reason.Field("button").Str("label");
        Retry.Content = label;
        Retry.Visibility = !error && label.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
        bool live = !listing.Disconnected;
        Up.Visibility = live && listing.Location.Flag("parent") ? Visibility.Visible : Visibility.Collapsed;
        Follow.Visibility = live && listing.Location.Flag("showFollow") ? Visibility.Visible : Visibility.Collapsed;
        Refresh.IsEnabled = FilterButton.IsEnabled = Filter.IsEnabled = live;
    }

    private void Recover()
    {
        switch (listing.Status.Field("button").Str("action"))
        {
            case "showHidden": Configure(hidden: true); break;
            case "clearFilter": ShowFilter(false); break;
            case "parent": Navigate("parent"); break;
            case "home": Navigate("home"); break;
            case "reconnect": window.ReconnectFiles(view); break;
            case "retryStorage": Command("retryStorage"); break;
            default: Navigate("refresh"); break;
        }
    }
}
