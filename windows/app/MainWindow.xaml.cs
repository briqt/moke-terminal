// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Windowing;
using Windows.Foundation;
using Windows.Graphics;
using Windows.System;
using WinRT;
using WinRT.Interop;

namespace MokeTerminal;

public sealed partial class MainWindow : Window
{
    private readonly Host host;
    private readonly nint hwnd;
    private TerminalKeys? keys;
    private bool active;
    private ulong next;
    private readonly List<PaneView> panes = [];
    private PaneView view;

    internal bool OwnsKeyboard(PaneView pane) => pane == view && pane.Bound != 0 && current?.Id == pane.Bound;
    private PaneView? Owner(ulong id) => id == 0 ? null : panes.Find(p => p.Bound == id);
    private readonly Dictionary<ulong, TerminalSurface> papers = [];
    internal void TrackPaper(ulong token, TerminalSurface surface) => papers.Add(token, surface);
    internal bool SettingsVisible => settings;
    internal uint TerminalFont => (uint)font;
    internal bool Active => active;
    internal bool Modal => modal;
    internal bool OffTerminal => offTerminal;
    internal bool Browsing => browsing;
    internal bool SidebarOpen => expandOnce;
    internal bool ShellMenuOpen => shellMenu.IsOpen;
    internal bool RowBusy => sessions.Any(s => s.Editing || s.MenuOpen);
    internal long NavigationEpoch => navigationEpoch;
    private readonly Windows.UI.ViewManagement.AccessibilitySettings accessibility = new();
    private readonly List<SessionRow> sessions = [];
    private SessionRow? current;
    private long navigationEpoch;
    private readonly DispatcherTimer elapsed = new() { Interval = TimeSpan.FromSeconds(1) };
    private bool settings => Preferences.Visibility == Visibility.Visible;
    private bool modal => host.Phase == ClosePhase.Confirming || discardHost != null || backupDialog != null || restartRequested;
    private bool offTerminal => settings || browsing;

    // Resource lookup may return an untyped WinRT wrapper in a native build.
    internal static Style StyleFor(string key) => Application.Current.Resources[key].As<Style>();

    internal MainWindow(Host processHost)
    {
        InitializeComponent();
        Frame.Language = Strings.Language == "zh" ? "zh-Hans-CN" : "en-US";
        hwnd = WindowNative.GetWindowHandle(this);
        host = processHost;
        view = new(this, host, hwnd);
        panes.Add(view);
        PageContent.Children.Add(view);
        if (Splits) SetupPaneTitles();
        previewSurface = new(this, host, hwnd, preview, previewPlane);
        SessionsLabel.Text = Strings.Sessions;
        SettingsLabel.Text = Strings.Settings;
        ExtendsContentIntoTitleBar = true;
        SetTitleBar(TitleRow);
        AppWindow.TitleBar.PreferredHeightOption = TitleBarHeightOption.Standard;
        // An unpackaged window does not inherit the executable's icon.
        try { AppWindow.SetIcon(Path.Combine(AppContext.BaseDirectory, "Moke.ico")); }
        catch (Exception e) { Native.OutputDebugString($"Window icon {e.HResult}"); }
        WatchTransport();
        WindowBounds.Attach(hwnd, resume => DispatcherQueue.TryEnqueue(() =>
        {
            if (host.Closing) return;
            if (resume) { TransportEvent("resume"); return; }
            ShowAppearance();
            Layout(Root.ActualWidth);
            Resize(true);
        }), EndingSession, ReceiveActivation);
        if (Program.DirectoryToOpen is { } folder) pendingDirectories.Enqueue(folder);
        directoryDelay.Tick += (_, _) => OpenPendingDirectories();
        host.Failed += code => Report("window", code);
        host.Received += Receive;
        host.PrepareShutdown = PrepareShutdown;
        host.Stopped += Finish;
        AppWindow.Closing += (_, e) =>
        {
            if (host.Phase == ClosePhase.Finished || endingSession) return;
            e.Cancel = true;
            RequestClose(null);
        };
        Activated += (_, e) =>
        {
            active = e.WindowActivationState != WindowActivationState.Deactivated;
            if (host.Closing) return;
            host.Check(Native.moke_window_active(host.Handle, active ? 1u : 0u));
            if (backdropConfig != null) backdropConfig.IsInputActive = active;
            if (active)
            {
                DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.High, view.RestoreAfterActivation);
                if (browsing) ConfigurationChanged();
            }
            else view.SetFocus(false);
            if (Splits)
            {
                if (!active) CancelSeparator();
                holdingPointer = false;
                pointerPane = PointerOwner();
                UpdatePaneTitles();
            }
            foreach (var pane in panes) pane.ActivationChanged(active);
            previewSurface.ActivationChanged(active);
        };
        Root.ActualThemeChanged += (_, _) => ShowAppearance();
        Root.SizeChanged += (_, e) => Layout(e.NewSize.Width);
        Root.Loaded += Start;
        AppWindow.Changed += (_, e) =>
        {
            if (e.DidPresenterChange) Layout(Root.ActualWidth);
            SyncFiles();
            Resize(e.DidPositionChange);
            if (e.DidSizeChange || e.DidPositionChange || e.DidPresenterChange) RememberBounds();
        };
        elapsed.Tick += (_, _) =>
        {
            foreach (var row in sessions)
                if (!row.Hidden && row.Ticking) row.Tick();
        };
        pageStrip = new(this, PlacePageStrip);
        NoticeLayer.Children.Add(pageStrip.Element);
        NoticeLayer.Children.Add(view.Strip);
        SetupHostPage();
        Describe(FindButton, $"{Strings.Find} (Ctrl+Shift+F)");
        FindButton.Click += (_, _) => view.OpenFind();
        SetupControls();
        SetupPreferences();
        SetupClosing();
        void InvertPageStrip() => pageStrip.Element.RequestedTheme =
            Root.ActualTheme == ElementTheme.Light ? ElementTheme.Dark : ElementTheme.Light;
        Root.ActualThemeChanged += (_, _) => InvertPageStrip();
        Root.SizeChanged += (_, _) => PlacePageStrip();
        PageContent.SizeChanged += (_, _) => PlacePageStrip();
        InvertPageStrip();
    }

    internal void Launch()
    {
        void Begin(JsonElement result)
        {
            if (host.Closing) return;
            Report("settings", result.Str("code") is "" or "busy" or "closed" ? "" : "read");
            Restore(result.Field("data"));
            CheckRemoteSupport();
            LoadWindow();
        }
        if (!host.Send("settings", args: new() { ["language"] = Strings.Language }, complete: Begin))
            Begin(default);
    }

    private async void Start(object sender, RoutedEventArgs args)
    {
        await System.Threading.Tasks.Task.Yield();
        if (themed || host.Closing) return;
        themed = true;
        try
        {
            // Sessions wait for this, whatever becomes of the rest.
            ShowAppearance();
            keys = new TerminalKeys(Root, RouteKey);
            Root.XamlRoot.Changed += (_, _) => Layout(Root.ActualWidth);
            Layout(Root.ActualWidth);
            if (initialPanes != null && restoredSelection != null) StartRestoredPanes();
            else if (restoredSelection is { } selected)
            {
                restoredSelection = null;
                Switch(selected);
                foreach (var sibling in restoredSiblings)
                    if (Alive(sibling) && sibling.Remote is { Deferred: true }) StartConnection(sibling);
                restoredSiblings.Clear();
            }
            else if (pendingDirectories.Count == 0) Open();
            OpenPendingDirectories();
            RememberBounds();
            CheckCrashNotice();
            SignalUpdateReady();
            updateTimer.Start();
        }
        catch (Exception e) { Native.OutputDebugString($"Terminal setup {e.HResult}\n"); Notify(NoticeKind.Session, "start", Strings.Notice("start", "terminal")); }
    }

    internal SessionRow? FindSession(ulong id) => sessions.Find(r => r.Id == id);

    private void Receive(JsonElement msg)
    {
        var kind = msg.Str("event");
        if (kind.Length == 0)
        {
            if (msg.Str("status") == "error") Report("window", msg.Str("code"));
            return;
        }
        var value = msg.Field("value");
        if (kind == "files") { inspector?.Receive(msg.Number("view"), value); return; }
        if (kind == "backupRefresh") { RefreshBackupData(value); return; }
        if (kind == "configChanged") { ConfigurationChanged(); return; }
        if (kind is "surfaceReady" or "surfaceReleased" or "surfaceFallback")
        {
            if (value.ValueKind == JsonValueKind.Number && value.TryGetUInt64(out ulong token))
            {
                if (papers.TryGetValue(token, out var surface))
                {
                    surface.PaperEvent(kind, token);
                    if (kind == "surfaceReleased") papers.Remove(token);
                }
            }
            return;
        }
        if (kind == "tabs") { ReceiveTabs(value); return; }
        if (kind == "sections") { Sections(value); return; }
        if (kind == "storage") { StorageNotice(value.GetString() ?? "read"); return; }
        if (kind == "error") { TerminalNotice(msg.Number("view"), msg.Str("code")); return; }
        if (kind == "recovered")
        {
            Withdraw("terminal.render");
            Withdraw("terminal.surface");
            return;
        }
        if (msg.Field("view") is not { ValueKind: JsonValueKind.Number } number || !number.TryGetUInt64(out ulong id)) return;
        var row = FindSession(id);
        if (row == null) return;
        var owner = Owner(id);
        if (kind == "upload") { UploadEvent(row, owner, value); return; }
        if (kind == "pasteConfirm" && (owner == null || !OwnsKeyboard(owner)))
        {
            var token = value.Number("token");
            if (!value.Flag("closed") && token != 0)
                host.Send("pasteDecision", id, new() { ["token"] = token, ["accept"] = false });
            return;
        }
        if (owner?.Receive(row, kind, value) == true) return;
        switch (kind)
        {
            case "controlRequired":
                if (row.Remote?.RequireControl(value.Number("attempt"), value.Flag("challenge")) == true) UpdateHeader();
                break;
            case "trustNotSaved":
                if (row.Remote is { } login && login.TrustNotice(value))
                {
                    bool jump = value.Flag("jump");
                    Report("trust", jump ? "jumpNotSaved" : "notSaved", row, Strings.TrustNotSaved(KeyOwner(login.Target, jump)));
                }
                break;
            case "passwordNotSaved":
                if (row.Remote is { } saving && saving.SaveNotice(value))
                {
                    bool jump = value.Flag("jump");
                    string text = Strings.HostError(kind);
                    // The title names the host itself.
                    Report("password", jump ? "jumpNotSaved" : "notSaved", row,
                        jump ? Strings.Concerning(HopName(saving.Target, true), text) : text);
                }
                break;
            case "manageAsk":
            case "manageDismiss":
                if (row.Remote?.ManageEvent(value, kind == "manageDismiss") == true)
                {
                    row.RefreshState();
                    UpdateHeader();
                }
                break;
            case "ask":
                if (row.Remote?.Prompt(value) == true) UpdateHeader();
                break;
            case "dismiss":
                if (row.Remote?.Dismiss(value.Number("attempt"), value.Number("ask")) == true) UpdateHeader();
                break;
            case "session":
                if (row.Remote is { } remote)
                {
                    ulong sample = remote.PaneSample;
                    if (!remote.Snapshot(value)) return;
                    if (sample != remote.PaneSample) owner?.ResetTerminalInput();
                }
                row.Update(value);
                UpdateHeader();
                break;
            case "selection": row.HasSelection = value.GetBoolean(); break;
            case "fallback":
                row.Fallback = value.Flag("host") ? Strings.DefaultGone(defaultId, defaultHostName, value.Str("opened"))
                    : Strings.Missing(value.Str("missing"), value.Str("opened"));
                UpdateHeader();
                break;
            case "reopened": Reopened(row); break;
            case "exit": Remove(row, false, value); break;
        }
    }

    private readonly Queue<string> pendingDirectories = new();
    private readonly DispatcherTimer directoryDelay = new() { Interval = TimeSpan.FromMilliseconds(150) };

    // Native file pickers are separate windows, outside the XAML popup tree.
    private int filePickers;

    private async Task<T> AwaitFilePicker<T>(Task<T> picker)
    {
        filePickers++;
        try { return await picker; }
        finally { filePickers--; }
    }

    // Both the window lookup and the handoff use this admission check.
    // Only the updater takes over a restart. For an ordinary window close,
    // the sender waits until this window can accept it or the process exits.
    private nint ReceiveActivation(string? path)
    {
        // Show the update confirmation, but never queue a folder for the updater.
        if (restartRequested) return path == null && host.Phase == ClosePhase.Confirming && !endingSession ? 1 : -1;
        if (host.Closing || endingSession) return 0;
        if (host.Phase is ClosePhase.Checking or ClosePhase.Removing &&
            (closeTarget == null || WindowLayout.CloseOnExit(
                sessions.All(row => row.Hidden || row == closeTarget), settings, browsing, editingHost))) return 0;
        if (path != null)
        {
            pendingDirectories.Enqueue(path);
            if (themed && !directoryDelay.IsEnabled) directoryDelay.Start();
        }
        return 1;
    }

    private void OpenPendingDirectories()
    {
        while (pendingDirectories.Count > 0)
        {
            if (host.Closing) break;
            if (host.Phase != ClosePhase.Ready || modal || hostWrite || filePickers != 0 || updatePanel != null ||
                view.ConfirmingPaste || RemoteMenuOpen || VisualTreeHelper.GetOpenPopupsForXamlRoot(Root.XamlRoot).Count != 0)
            {
                directoryDelay.Start();
                return;
            }
            Open(directory: pendingDirectories.Dequeue());
        }
        directoryDelay.Stop();
    }

    // defaultGone opens the automatic shell in place of a default host that no longer exists.
    private void Open(string? shell = null, SessionRow? duplicate = null, RemoteHost? target = null, bool defaultGone = false,
        string? directory = null, SessionRow? splitAt = null, string side = "right")
    {
        if (host.Phase != ClosePhase.Ready || keys == null || target?.CanConnect == false) return;
        if (DeferHostLeave(() => Open(shell, duplicate, target, defaultGone, directory, splitAt, side))) return;
        if (directory == null && shell == null && duplicate == null && target == null && !(defaultGone |= DefaultGone)) target = DefaultHost();
        if (duplicate != null && (duplicate.Remote != null || duplicate.Hidden || !sessions.Contains(duplicate) ||
            duplicate.State.Str("shell").Length == 0)) return;
        if (target != null && target.RouteNetwork != "" && !networkReady)
        {
            var origin = navigationEpoch;
            EnsureNetwork(ok =>
            {
                if (ok && navigationEpoch == origin && !host.Closing) Open(target: target, splitAt: splitAt, side: side);
            });
            return;
        }
        if (target is { Tmux: true } && sessions.Find(r => !r.Hidden && r.Remote?.Reopens(target) == true) is { } pending)
        {
            if (Switch(pending) && pending.Remote is { Stage: "disconnected", Command: 0 })
                StartConnection(pending);
            return;
        }
        var args = new JsonObject();
        if (current != null) args["after"] = current.Id;
        if (shell != null) args["shell"] = shell;
        if (directory != null) args["directory"] = directory;
        if (defaultGone) args["defaultGone"] = true;
        if (duplicate != null) args["duplicate"] = duplicate.Id;
        if (target != null) args["host"] = target.Reference();
        if (splitAt != null)
        {
            var placement = SplitPlacement(splitAt, side);
            if (placement == null) { LayoutIssue("noSpace"); return; }
            args["split"] = placement;
        }
        var row = InsertRow(target);
        if (splitAt != null) waitingForPane = (row, navigationEpoch);
        if ((splitAt == null && !Switch(row, true)) || !(target == null
            ? host.Send("open", row.Id, args, result =>
            {
                if (splitAt != null && RejectedSplit(row, result)) return;
                LaunchResult(row, result, duplicate != null, () => Open(shell, directory: directory));
            })
            : StartConnection(row, args)))
        {
            Remove(row, false);
            return;
        }
        if (splitAt == null) FocusTerminal();
    }

    private SessionRow InsertRow(RemoteHost? target, ulong restoredId = 0)
    {
        next = restoredId == 0 ? next + 1 : restoredId;
        var row = new SessionRow(next, target);
        int index = restoredId != 0 ? sessions.Count : current == null ? 0 : sessions.IndexOf(current) + 1;
        sessions.Insert(index, row);

        row.Selected += () => Switch(row);
        if (Splits)
        {
            row.FillActions += menu => PaneActions(menu, row, run => DispatcherQueue.TryEnqueue(() =>
            {
                if (!Alive(row)) return;
                FocusTerminal();
                run();
            }));
            row.FoldRequested += () => ToggleTab(tabs.First(row.Id));
        }
        row.EditCancelled += RestorePageFocus;
        row.Duplicate += () => Open(duplicate: row);
        row.CloseRequested += () => RequestClose(row);
        row.Renamed += title => host.Send("rename", row.Id, new() { ["title"] = title });
        FrameworkElement Anchor() => compact || folded.Contains(SectionOf(row)) || row.Visibility != Visibility.Visible || !row.IsLoaded ? Toggle : row;
        row.BrowseRemote += () => BrowseRemotes(row.GroupId, Anchor());
        row.RenameRemote += item => BrowseRemotes(row.GroupId, Anchor(), row, item);
        row.EditRequested += () => EditSessionTitle(row);
        return row;
    }

    private async void EditSessionTitle(SessionRow row)
    {
        if ((!Splits && row != current) || !Alive(row) || modal || host.Phase != ClosePhase.Ready) return;
        if (!compact && !folded.Contains(SectionOf(row)) && row.IsLoaded && row.Visibility == Visibility.Visible)
        {
            row.StartBringIntoView();
            row.Edit();
            return;
        }
        var attempt = row.State.Number("attempt");
        var edit = TitleEdit.Of(row.State);
        var field = new TextBox { Text = edit.Text, PlaceholderText = edit.Automatic };
        var dialog = new ContentDialog
        {
            XamlRoot = Root.XamlRoot, RequestedTheme = Root.ActualTheme, Title = Strings.Rename,
            Content = field, PrimaryButtonText = Strings.Save, CloseButtonText = Strings.Cancel,
            DefaultButton = ContentDialogButton.Primary
        };
        dialog.Opened += (_, _) => { field.Focus(FocusState.Programmatic); field.SelectAll(); };
        try
        {
            if (await dialog.ShowAsync() == ContentDialogResult.Primary && (Splits || row == current) && Alive(row) &&
                host.Phase == ClosePhase.Ready && row.State.Number("attempt") == attempt &&
                edit.Save(field.Text) is { } title)
                host.Send("rename", row.Id, new() { ["title"] = title });
        }
        catch (Exception e) { Native.OutputDebugString($"Edit title {e.HResult}\\n"); }
    }

    private bool Switch(SessionRow row, bool opening = false, bool focus = true)
    {
        if (row.Hidden || host.Closing || modal || !sessions.Contains(row)) return false;
        if (Splits && host.Phase != ClosePhase.Ready) return false;
        if (!Splits && FindSession(tabs.Visible(row.Id)) is { Hidden: false } visible) row = visible;
        if (DeferHostLeave(() => Switch(row, opening, focus))) return false;
        DismissSidebar();
        if (offTerminal)
        {
            HostPage.Visibility = Visibility.Collapsed;
            WatchNetworks();
            view.Visibility = Visibility.Visible;
            if (settings) SetSettingsVisible(false);
            Root.UpdateLayout();
        }
        if (Splits)
        {
            ++navigationEpoch;
            revealing = null;
            if (waitingForPane is { } waiting && tabs.Get(waiting.Row.Id) != null) waitingForPane = null;
            if (tabs.Visible(row.Id) != row.Id && FindSession(tabs.Visible(row.Id)) is { Hidden: false })
                return Reveal(row);
            if (!previewSurface.Detach() || !ShowPanes(row))
            {
                bool queued = RetryBinding(() => Switch(row));
                return queued && opening;
            }
        }
        else
        {
            if (!Bind(row)) return false;
            current = row;
        }
        if (!opening && initialPanes == null && row.Remote is { Deferred: true }) StartConnection(row);
        if (initialPanes != null && !opening) StartRestoredPanes();
        folded.Remove(SectionOf(row));
        UpdateHeader();
        RevealCurrent();
        if (!opening && focus) FocusTerminal();
        return true;
    }

    // The list goes to the session on show, and then stays where the user scrolls it.
    private void RevealCurrent()
    {
        // A row that was just added has no place before that.
        Rows.UpdateLayout();
        current?.StartBringIntoView();
    }

    private void UpdateHeading()
    {
        // The login pane already shows the full endpoint and the selection step.
        if (narrow && current?.Remote is { Pending: true } pending)
        {
            SessionTitle.Text = pending.Target.Label;
            Location.Text = "";
            return;
        }
        SessionTitle.Text = Title;
        Location.Text = current?.Remote?.Target.Target ?? current?.State.Str("directory") ?? "";
    }

    private bool Bind(SessionRow? row, bool sample = false, bool pause = false)
    {
        ulong previous = view.Bound != 0 ? view.Bound : previewSurface.Bound;
        if (Splits)
        {
            if (row != null) return previewSurface.Detach() && ShowPanes(row);
            ++navigationEpoch;
            revealing = null;
            if (waitingForPane is { } waiting && tabs.Get(waiting.Row.Id) != null) waitingForPane = null;
            CancelSeparator();
            layout = null;
            ShowDividers();
            foreach (var pane in panes)
            {
                if (!(pause ? pane.Pause() : pane.Detach())) return false;
                pane.Visibility = Visibility.Collapsed;
            }
            return sample ? previewSurface.Bind(Native.Preview) : previewSurface.Detach();
        }
        if (sample)
        {
            if (!view.Pause() || !previewSurface.Bind(Native.Preview)) return false;
        }
        else
        {
            if (!previewSurface.Detach()) return false;
            if (row == null)
            {
                if (!(pause ? view.Pause() : view.Detach())) return false;
            }
            else if (!view.Bind(row) || !view.SelectInput()) return false;
        }
        if (previous != (sample ? Native.Preview : row?.Id ?? 0)) ++navigationEpoch;
        return true;
    }

    private void FocusTerminal() => view.FocusTerminal();

    internal void UpdateHeader()
    {
        SyncFiles();
        ArrangeRows();
        foreach (var row in sessions) row.HighlightRow(!offTerminal && current == row);
        HostsSelected.Visibility = browsing ? Visibility.Visible : Visibility.Collapsed;
        if (browsing) UpdateCardStatus();
        Heading.Visibility = offTerminal ? Visibility.Collapsed : Visibility.Visible;
        Title = settings ? Strings.Settings : browsing ? Strings.Hosts : current?.Caption ?? "";
        UpdateHeading();
        if (sessions.Any(s => !s.Hidden && s.Ticking)) elapsed.Start();
        else elapsed.Stop();
        UpdateBadge();
        foreach (var pane in panes.ToArray()) pane.Refresh();
        UpdateFind();
        UpdatePaneTitles();
        UpdateStrip();
    }

    private void UpdateFind()
    {
        foreach (var pane in panes) pane.UpdateFind();
        var visible = view.CanFind ? Visibility.Visible : Visibility.Collapsed;
        if (FindButton.Visibility != visible)
        {
            FindButton.Visibility = visible;
            ScheduleCaptionHits();
        }
    }

    private void CaptionColors()
    {
        var caption = AppWindow.TitleBar;
        if (accessibility.HighContrast)
        {
            caption.ButtonForegroundColor = caption.ButtonInactiveForegroundColor = null;
            caption.ButtonHoverForegroundColor = caption.ButtonHoverBackgroundColor = null;
            return;
        }
        bool light = Root.ActualTheme == ElementTheme.Light;
        caption.ButtonForegroundColor = light ? Colors.Black : Colors.White;
        caption.ButtonInactiveForegroundColor = light ? Colors.DimGray : Colors.LightGray;
        caption.ButtonHoverForegroundColor = caption.ButtonForegroundColor;
        caption.ButtonHoverBackgroundColor = light ? Colors.Gainsboro : Windows.UI.Color.FromArgb(255, 48, 48, 48);
    }

    private void Resize(bool moved = false)
    {
        if (Splits) ResizePanes();
        else view.Resize(moved);
        previewSurface.Resize(moved);
    }

    private void PrepareShutdown(bool flush, Queue<ulong> detach)
    {
        CancelSeparator();
        foreach (var pane in panes)
        {
            ulong terminal = pane.Stop();
            if (terminal != 0) detach.Enqueue(terminal);
        }
        ulong sample = previewSurface.Stop();
        if (sample != 0) detach.Enqueue(sample);
        inspector?.Leave();
        pageStrip.Stop();
        elapsed.Stop();
        placement.Stop();
        directoryDelay.Stop();
        pendingDirectories.Clear();
        undoDeadline.Stop();
        updateTimer.Stop();
        networkTimer?.Stop();
        packageStop?.Cancel();
        updateStop?.Cancel();
        updatePanel?.Hide();
        ResetNetworkPage();
        ClearBackupPage();
        ClearHostPassword();
        StopMaterial(flush);
        keys?.Dispose();
        if (flush)
        {
            SaveFont();
            SaveBounds();
        }
        else fontDelay.Stop();
    }

    private void Finish()
    {
        try
        {
            if (host.Destroyed)
            {
                // A removed pane can still be waiting for the last native
                // reference to its material. Destruction ends every lease.
                foreach (var surface in papers.Values.Distinct()) surface.Finish();
                papers.Clear();
            }
            mica?.Dispose();
        }
        finally { Close(); }
    }
}
