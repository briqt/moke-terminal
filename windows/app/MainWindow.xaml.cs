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
    private bool active, focus;
    private ulong bound, next;
    private bool attached => bound != 0 && bound != Native.Preview;
    private nint lastInput;
    private readonly Windows.UI.ViewManagement.AccessibilitySettings accessibility = new();
    private uint button;
    private char high;
    private Native.Size last;
    private readonly MenuFlyout menu = new();
    private readonly MenuFlyoutItem copy = new() { Text = Strings.Copy };
    private readonly MenuFlyoutItem select = new() { Text = Strings.SelectAll };
    private readonly MenuFlyoutItem paste = new() { Text = Strings.Paste };
    private readonly DispatcherTimer edge = new() { Interval = TimeSpan.FromMilliseconds(45) };
    private Native.Pointer drag;
    private readonly List<SessionRow> sessions = [];
    private SessionRow? current;
    private long navigationEpoch;
    private readonly DispatcherTimer elapsed = new() { Interval = TimeSpan.FromSeconds(1) };
    private bool settings => Preferences.Visibility == Visibility.Visible;
    private bool modal => host.Phase == ClosePhase.Confirming || discardHost != null || restartRequested;
    private ulong menuView;
    private string menuAction = "";
    private Action? sessionAction;
    private int baseMenuItems;
    private long menuEpoch;
    private JsonObject? pasteTarget;
    private bool offTerminal => settings || browsing;

    // Resource lookup may return an untyped WinRT wrapper in a native build.
    private static Style StyleFor(string key) => Application.Current.Resources[key].As<Style>();

    internal MainWindow(Host processHost)
    {
        InitializeComponent();
        Frame.Language = Strings.Language == "zh" ? "zh-Hans-CN" : "en-US";
        hwnd = WindowNative.GetWindowHandle(this);
        host = processHost;
        SessionsLabel.Text = Strings.Sessions;
        SettingsLabel.Text = Strings.Settings;
        ExtendsContentIntoTitleBar = true;
        SetTitleBar(TitleRow);
        AppWindow.TitleBar.PreferredHeightOption = TitleBarHeightOption.Standard;
        // An unpackaged window does not inherit the executable's icon.
        try { AppWindow.SetIcon(Path.Combine(AppContext.BaseDirectory, "Moke.ico")); }
        catch (Exception e) { Native.OutputDebugString($"Window icon {e.HResult}"); }
        AutomationProperties.SetName(Terminal, Strings.Terminal);
        AutomationProperties.SetName(Panel, Strings.Output);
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
                DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.High, RestoreAfterActivation);
                if (browsing) ConfigurationChanged();
            }
            else SetFocus(false);
            if (paperSurface != null || (active && materialAvailable && terminalTransparent.IsOn &&
                transparent.IsOn && !accessibility.HighContrast))
            {
                if (active) materialFailed = false;
                Resize(true);
            }
        };
        Terminal.PointerEntered += (_, e) => TrackLink(Pointer(e, 5));
        Terminal.PointerExited += (_, _) => TrackLink(null);
        Terminal.LosingFocus += (_, _) => SetFocus(false);
        Panel.SizeChanged += (_, _) => { Resize(); PositionPaste(); };
        Root.ActualThemeChanged += (_, _) => ShowAppearance();
        Root.SizeChanged += (_, e) => Layout(e.NewSize.Width);
        Root.Loaded += Start;
        AppWindow.Changed += (_, e) =>
        {
            if (e.DidPresenterChange) Layout(Root.ActualWidth);
            Resize(e.DidPositionChange);
            if (e.DidSizeChange || e.DidPositionChange || e.DidPresenterChange) RememberBounds();
        };
        select.Click += (_, _) => menuAction = "selectAll";
        copy.Click += (_, _) => menuAction = "copy";
        paste.Click += (_, _) => menuAction = "paste";
        SetupLinkMenu();
        menu.Items.Add(copy);
        menu.Items.Add(paste);
        menu.Items.Add(select);
        SetupFind();
        baseMenuItems = menu.Items.Count;
        menu.Closed += (_, _) =>
        {
            var action = menuAction;
            var session = sessionAction;
            sessionAction = null;
            menuAction = "";
            if (host.Closing || expandOnce || RemoteMenuOpen || modal || offTerminal || menuEpoch != inputEpoch || !CanType) return;
            FocusTerminal();
            if (bound != menuView || current?.Id != menuView) return;
            if (session != null) { session(); return; }
            if (action.Length == 0) return;
            if (action == "find") OpenFind();
            else if (action == "openLink") OpenLink(menuView, menuLink);
            else if (action != "paste")
            {
                var row = current;
                host.Send(action, menuView, action == "copyLink" ? new() { ["url"] = menuLink } : null, result =>
                    Report(action is "copy" or "copyLink" ? "copy" : "terminal", result.Str("code"), row));
            }
            else
            {
                // The flyout can close before the terminal regains keyboard focus.
                long epoch = menuEpoch;
                ulong view = menuView;
                var target = pasteTarget;
                void Submit()
                {
                    if (epoch != inputEpoch || view != bound || !active || !focus || !CanType ||
                        expandOnce || RemoteMenuOpen || modal || offTerminal || menu.IsOpen || host.Closing) return;
                    var source = current;
                    host.Send(action, view, target, result => Report("paste", result.Str("code"), source,
                        attached: epoch == inputEpoch && view == bound && focus && CanType && !offTerminal));
                }
                if (focus) Submit();
                else DispatcherQueue.TryEnqueue(Submit);
            }
        };
        edge.Tick += (_, _) => { if (attached && !host.Closing) Native.moke_pointer(host.Handle, bound, drag); };
        elapsed.Tick += (_, _) =>
        {
            foreach (var row in sessions)
                if (!row.Hidden && row.Ticking) row.Tick();
        };
        LoginPane.KeyDown += (_, e) =>
        {
            if (!e.Handled && e.Key == VirtualKey.Escape && closeComparison != null)
            {
                e.Handled = true;
                closeComparison();
            }
            else if (!e.Handled && e.Key == VirtualKey.Escape && current?.Remote?.ActiveQuestion is { } question)
            {
                e.Handled = true;
                Answer(current, question, false);
            }
        };
        ChoosePane.SizeChanged += (_, e) =>
        {
            bool narrowPane = e.NewSize.Width < 520 || e.NewSize.Height < 340;
            ChoosePane.Padding = narrowPane ? new Thickness(12) : new Thickness(28, 32, 28, 16);
            ChooseBody.Width = Math.Min(480, Math.Max(1, e.NewSize.Width - (narrowPane ? 26 : 58)));
        };
        SetupHostPage();
        SetupControls();
        SetupPreferences();
        SetupClosing();
        SetupNotices();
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
            if (restoredSelection is { } selected)
            {
                restoredSelection = null;
                Switch(selected);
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

    private void Receive(JsonElement msg)
    {
        var kind = msg.Str("event");
        if (kind.Length == 0)
        {
            if (msg.Str("status") == "error") Report("window", msg.Str("code"));
            return;
        }
        var value = msg.Field("value");
        if (kind == "configChanged") { ConfigurationChanged(); return; }
        if (kind is "surfaceReady" or "surfaceReleased" or "surfaceFallback")
        {
            if (value.ValueKind == JsonValueKind.Number && value.TryGetUInt64(out ulong token)) PaperEvent(kind, token);
            return;
        }
        if (kind == "sections") { Sections(value); return; }
        if (kind == "storage") { StorageNotice(value.GetString() ?? "read"); return; }
        if (kind == "error") { TerminalNotice(msg.Number("view"), msg.Str("code")); return; }
        if (kind == "recovered")
        {
            Withdraw("terminal.render");
            Withdraw("terminal.surface");
            return;
        }
        if (msg.Field("view") is not { ValueKind: JsonValueKind.Number } view || !view.TryGetUInt64(out ulong id)) return;
        var row = sessions.Find(r => r.Id == id);
        if (row == null) return;
        if (kind == "find") { FindEvent(id, value); return; }
        if (kind == "openLink") { OpenLink(id, value.GetString()); return; }
        if (kind == "pasteConfirm") { PasteEvent(id, value); return; }
        if (kind == "upload") { UploadEvent(row, value); return; }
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
                    if (row == current && sample != remote.PaneSample) ResetTerminalInput();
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
            case "exit": Remove(row, false); break;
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
                pendingPaste != null || RemoteMenuOpen || VisualTreeHelper.GetOpenPopupsForXamlRoot(Root.XamlRoot).Count != 0)
            {
                directoryDelay.Start();
                return;
            }
            Open(directory: pendingDirectories.Dequeue());
        }
        directoryDelay.Stop();
    }

    // defaultGone opens the automatic shell in place of a default host that no longer exists.
    private void Open(string? shell = null, SessionRow? duplicate = null, RemoteHost? target = null, bool defaultGone = false, string? directory = null)
    {
        if (host.Phase != ClosePhase.Ready || keys == null || target?.CanConnect == false) return;
        if (DeferHostLeave(() => Open(shell, duplicate, target, defaultGone, directory))) return;
        if (directory == null && shell == null && duplicate == null && target == null && !(defaultGone |= DefaultGone)) target = DefaultHost();
        if (duplicate != null && (duplicate.Remote != null || duplicate.Hidden || !sessions.Contains(duplicate) ||
            duplicate.State.Str("shell").Length == 0)) return;
        if (target != null && target.RouteNetwork != "" && !networkReady)
        {
            var origin = navigationEpoch;
            EnsureNetwork(ok =>
            {
                if (ok && navigationEpoch == origin && !host.Closing) Open(target: target);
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
        var row = InsertRow(target);
        if (!Switch(row, true) || !(target == null
            ? host.Send("open", row.Id, args, result => LaunchResult(row, result, duplicate != null, () => Open(shell, directory: directory)))
            : StartConnection(row, args)))
        {
            Remove(row, false);
            return;
        }
        FocusTerminal();
    }

    private SessionRow InsertRow(RemoteHost? target, ulong restoredId = 0)
    {
        next = restoredId == 0 ? next + 1 : restoredId;
        var row = new SessionRow(next, target);
        int index = restoredId != 0 ? sessions.Count : current == null ? 0 : sessions.IndexOf(current) + 1;
        sessions.Insert(index, row);

        row.Selected += () => Switch(row);
        row.EditCancelled += RestorePageFocus;
        row.Duplicate += () => Open(duplicate: row);
        row.CloseRequested += () => RequestClose(row);
        row.Renamed += title => host.Send("rename", row.Id, new() { ["title"] = title });
        FrameworkElement Anchor() => compact || folded.Contains(row.GroupId) || !row.IsLoaded ? Toggle : row;
        row.BrowseRemote += () => BrowseRemotes(row.GroupId, Anchor());
        row.RenameRemote += item => BrowseRemotes(row.GroupId, Anchor(), row, item);
        row.EditRequested += () => EditSessionTitle(row);
        return row;
    }

    private async void EditSessionTitle(SessionRow row)
    {
        if (row != current || !Alive(row) || modal || host.Phase != ClosePhase.Ready) return;
        if (!compact && !folded.Contains(row.GroupId) && row.IsLoaded)
        {
            RevealCurrent();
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
            if (await dialog.ShowAsync() == ContentDialogResult.Primary && row == current && Alive(row) &&
                host.Phase == ClosePhase.Ready && row.State.Number("attempt") == attempt &&
                edit.Save(field.Text) is { } title)
                host.Send("rename", row.Id, new() { ["title"] = title });
        }
        catch (Exception e) { Native.OutputDebugString($"Edit title {e.HResult}\\n"); }
    }

    private bool Switch(SessionRow row, bool opening = false)
    {
        if (row.Hidden || host.Closing || modal || !sessions.Contains(row)) return false;
        if (DeferHostLeave(() => Switch(row, opening))) return false;
        DismissSidebar();
        if (offTerminal)
        {
            HostPage.Visibility = Visibility.Collapsed;
            WatchNetworks();
            Terminal.Visibility = Visibility.Visible;
            if (settings) SetSettingsVisible(false);
            Root.UpdateLayout();
        }
        if (bound != row.Id && !Bind(row.Id, Panel)) return false;
        current = row;
        if (!opening && row.Remote is { Deferred: true }) StartConnection(row);
        folded.Remove(row.GroupId);
        UpdateHeader();
        RevealCurrent();
        if (!opening) FocusTerminal();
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

    private void UpdateHeader()
    {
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
        UpdateNotice();
        UpdateConnection();
        UpdateFind();
        UpdateStrip();
    }

    private void FocusTerminal()
    {
        if (!attached || offTerminal || modal || host.Closing || expandOnce) return;
        if (!CanType)
        {
            if (chooser != null) { chooser.FocusList(); return; }
            (paneFocus ?? StripButton)?.Focus(FocusState.Programmatic);
            return;
        }
        Terminal.Focus(FocusState.Programmatic);
        RestoreFocus();
    }

    private bool Bind(ulong id, SwapChainPanel? target)
    {
        if (host.Closing) return false;
        if (button != 0)
        {
            CancelDrag();
            Terminal.ReleasePointerCaptures();
        }
        SetFocus(false);
        ClearPaste();
        CloseFind(false);
        if (bound == 0 && id == 0) return true;
        // Reassign a live panel in one call. Only removing the panel
        // from the window releases its display resources.
        var previous = bound == Native.Preview ? preview : Panel;
        if (bound != 0 && !ReferenceEquals(previous, target))
        {
            if (!host.Check(Native.moke_surface(host.Handle, bound, 0, 0))) return false;
            RetirePaper();
        }
        if (target != null)
        {
            int status = Native.moke_surface(host.Handle, id, hwnd, ((IWinRTObject)target).NativeObject.ThisPtr);
            GC.KeepAlive(target);
            if (!host.Check(status)) { bound = 0; return false; }
        }
        if (id != bound) ++navigationEpoch;
        bound = id;
        ++inputEpoch;
        focus = false;
        high = default;
        last = default;
        clicks = 0;
        Resize();
        // The row can be current while a prompt or sidebar holds the keyboard.
        return !attached || host.Check(Native.moke_focus(host.Handle, bound, 0));
    }

    private void ShowMenu(Point point, string link = "", bool opens = false)
    {
        if (!CanType) return;
        bool question = current?.Remote?.ServerQuestion is > 0;
        ShowLink(question ? "" : link, !question && opens);
        select.IsEnabled = !question;
        findItem.IsEnabled = !question;
        menuView = bound;
        menuEpoch = inputEpoch;
        pasteTarget = current?.Remote?.PasteTarget();
        menuAction = "";
        copy.IsEnabled = !question && current?.HasSelection == true;
        sessionAction = null;
        while (menu.Items.Count > baseMenuItems) menu.Items.RemoveAt(menu.Items.Count - 1);
        if (!question)
        {
            TelnetMenu();
            current?.AddTerminalActions(menu, action => sessionAction = action);
        }
        menu.ShowAt(Panel, point);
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
        if (bound == 0 || host.Closing || Root.XamlRoot == null || settings != (bound == Native.Preview)) return;
        var panel = bound == Native.Preview ? preview : Panel;
        double scale = Root.XamlRoot.RasterizationScale;
        var org = panel.TransformToVisual(null).TransformPoint(new Point(0, 0));
        bool show = Native.IsIconic(hwnd) == 0;
        var size = new Native.Size
        {
            X = (int)Math.Round(org.X * scale),
            Y = (int)Math.Round(org.Y * scale),
            Width = show ? (uint)Math.Round(panel.ActualWidth * scale) : 0,
            Height = show ? (uint)Math.Round(panel.ActualHeight * scale) : 0,
            Dpi = (uint)Math.Round(scale * 96),
            Font = (uint)font
        };
        if (!moved && size.Equals(last)) return;
        if (bound == Native.Preview && size.Width > 0)
        {
            MeasurePreview(scale);
            // SizeChanged will submit the frame after the sample reflows.
            if (size.Height != Math.Round(preview.Height * scale)) return;
        }
        int status = DrawSurface(size);
        if (status == Native.Busy) DispatcherQueue.TryEnqueue(() => Resize(moved));
        else if (host.Check(status)) last = size;
    }
    private ulong PrepareShutdown(bool flush)
    {
        var view = bound;
        bound = 0;
        focus = false;
        edge.Stop();
        passing.Stop();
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
        CancelDrop();
        ResetNetworkPage();
        ClearHostPassword();
        ClearLogin();
        ClearPaste();
        StopMaterial(flush);
        keys?.Dispose();
        if (flush)
        {
            SaveFont();
            SaveBounds();
        }
        else fontDelay.Stop();
        return view;
    }

    private void Finish()
    {
        try
        {
            if (host.Destroyed) FinishMaterial();
            mica?.Dispose();
        }
        finally { Close(); }
    }

    private void RestoreFocus()
    {
        if (active && CanType && !modal && !offTerminal && Terminal.FocusState != FocusState.Unfocused) SetFocus(true);
    }

    private void SetFocus(bool on)
    {
        if (!on) CancelDrop();
        if (!attached || host.Closing || (on && (expandOnce || offTerminal || modal || !CanType))) return;
        var input = Native.GetFocus();
        if (on && input == 0 && Native.IsChild(hwnd, lastInput) != 0) input = lastInput;
        if (on && (input == 0 || (input != hwnd && Native.IsChild(hwnd, input) == 0))) return;
        if (on == focus && (!on || input == lastInput)) return;
        int status = Native.moke_focus(host.Handle, bound, on ? input : 0);
        if (status == Native.Busy)
        {
            DispatcherQueue.TryEnqueue(() => SetFocus(active && Terminal.FocusState != FocusState.Unfocused));
            return;
        }
        if (!host.Check(status)) return;
        if (on) lastInput = input;
        else
        {
            remoteKeys.Clear();
            if (current?.Remote != null) awaitingTextKey = true;
        }
        focus = on;
        if (on && active) dropFocus?.TrySetResult(true);
        high = default;
    }
    private void GotTerminal(object sender, RoutedEventArgs args)
    {
        if (active) SetFocus(true);
    }
    private void LostTerminal(object sender, RoutedEventArgs args) => SetFocus(false);

    private void Character(UIElement sender, CharacterReceivedRoutedEventArgs e)
    {
        if (!focus || host.Closing || !CanType || !active || modal || offTerminal) return;
        if (pendingPaste != null || awaitingTextKey) { e.Handled = true; return; }
        CancelDrop();
        char c = e.Character;
        if (char.IsControl(c)) return;
        if (char.IsHighSurrogate(c)) { high = c; return; }
        var value = char.IsLowSurrogate(c) ? high == 0 ? "" : new string([high, c]) : c.ToString();
        high = default;
        if (value.Length != 0) host.Text(bound, value);
        e.Handled = true;
    }
    private Native.Pointer Pointer(PointerRoutedEventArgs e, uint action)
    {
        var p = e.GetCurrentPoint(Panel);
        var m = e.KeyModifiers;
        var scale = Root.XamlRoot.RasterizationScale;
        return new Native.Pointer
        {
            X = (int)Math.Floor(p.Position.X * scale),
            Y = (int)Math.Floor(p.Position.Y * scale),
            Delta = p.Properties.MouseWheelDelta,
            Action = action,
            Button = button,
            Modifiers = ((m & VirtualKeyModifiers.Shift) != 0 ? 4u : 0u) |
                ((m & VirtualKeyModifiers.Control) != 0 ? 8u : 0u) | ((m & VirtualKeyModifiers.Menu) != 0 ? 16u : 0u)
        };
    }
    private uint clicks;
    private long lastDown;
    private int downX, downY;

    private void Pressed(object sender, PointerRoutedEventArgs e)
    {
        if (!attached || host.Closing || button != 0) return;
        var p = e.GetCurrentPoint(Panel);
        button = p.Properties.IsLeftButtonPressed ? 1u : p.Properties.IsMiddleButtonPressed ? 2u :
            p.Properties.IsRightButtonPressed ? 3u : 0u;
        if (button == 0) return;
        e.Handled = true;
        Terminal.Focus(FocusState.Pointer);
        RestoreFocus();
        var packet = Pointer(e, 1);
        if (button == 1)
        {
            var now = Environment.TickCount64;
            if (clicks >= 3 || now - lastDown > Native.GetDoubleClickTime() ||
                Math.Abs(packet.X - downX) * 2 > Native.GetSystemMetricsForDpi(36, last.Dpi) ||
                Math.Abs(packet.Y - downY) * 2 > Native.GetSystemMetricsForDpi(37, last.Dpi)) clicks = 0;
            lastDown = now;
            downX = packet.X;
            downY = packet.Y;
            packet.Clicks = ++clicks;
        }
        else clicks = 0;
        int status = Native.moke_pointer(host.Handle, bound, packet);
        if (status != 0)
        {
            if (status == Native.Pass && button == 3)
            {
                ShowLinkMenu(p.Position, packet);
            }
            clicks = 0;
            button = 0;
        }
        else Terminal.CapturePointer(e.Pointer);
    }
    private void Moved(object sender, PointerRoutedEventArgs e)
    {
        if (!attached || host.Closing) return;
        // The pointer stack can deliver a move after button-up but before capture loss.
        if (button == 1 && !e.GetCurrentPoint(Panel).Properties.IsLeftButtonPressed)
        {
            edge.Stop();
            return;
        }
        drag = Pointer(e, 0);
        if (button == 0) TrackLink(drag);
        e.Handled = Native.moke_pointer(host.Handle, bound, drag) == 0;
        if (button == 1 && (drag.Y < 0 || drag.Y >= last.Height)) edge.Start(); else edge.Stop();
    }
    private void Wheel(object sender, PointerRoutedEventArgs e)
    {
        if (attached && !host.Closing && !e.GetCurrentPoint(Panel).Properties.IsHorizontalMouseWheel)
            e.Handled = Native.moke_pointer(host.Handle, bound, Pointer(e, 3)) == 0;
    }
    private void Released(object sender, PointerRoutedEventArgs e)
    {
        if (button == 0 || host.Closing) return;
        Native.moke_pointer(host.Handle, bound, Pointer(e, 2));
        button = 0;
        TrackLink(Pointer(e, 5));
        edge.Stop();
        Terminal.ReleasePointerCapture(e.Pointer);
        e.Handled = true;
    }
    private void LostPointer(object sender, PointerRoutedEventArgs e) => CancelDrag();
    private void CancelDrag()
    {
        if (button != 0 && attached && !host.Closing)
            Native.moke_pointer(host.Handle, bound, new Native.Pointer { Action = 4, Button = button });
        button = 0;
        edge.Stop();
    }
}
