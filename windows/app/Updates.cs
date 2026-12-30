// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Reflection;
using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Windows.System;

namespace MokeTerminal;

// Looks for a newer release now and then. What it finds is marked on the way to the About page and
// said there. Nothing opens by itself or takes the focus.
public sealed partial class MainWindow
{
    private enum UpdateState { Unknown, Checking, Current, Newer, Failed }

    private static readonly string AppVersion = typeof(App).Assembly.GetCustomAttribute<AssemblyInformationalVersionAttribute>()
        ?.InformationalVersion ?? CrashHandling.Version.ToString();

    private readonly Button updateButton = new();
    private readonly ToggleSwitch autoCheck = SwitchControl(), previewUpdates = SwitchControl();
    private readonly Border aboutMark = new() { Visibility = Visibility.Collapsed };
    private readonly DispatcherTimer updateTimer = new() { Interval = TimeSpan.FromSeconds(5) };
    private UpdateState updateState;
    // Null until somebody chose. What counts until then is up to the library.
    private bool? chosenPreviews;
    private string updateTag = "", updatePage = "", updateIssue = "";
    private long updateAt;
    private CancellationTokenSource? updateStop;
    private ContentDialog? updatePanel;
    private (string Tag, JsonElement Known) updateDetails;

    private void SetUpUpdates()
    {
        aboutMark.Style = StyleFor("AttentionMark");
        var entry = (Grid)aboutButton.Content;
        Grid.SetColumn(aboutMark, entry.ColumnDefinitions.Count);
        entry.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        entry.Children.Add(aboutMark);
        AutomationProperties.SetAutomationId(updateButton, "CheckUpdates");
        updateButton.AllowFocusWhenDisabled = true;
        updateButton.Click += (_, _) =>
        {
            // There can be a still newer one by now.
            bool view = updateState == UpdateState.Newer;
            if (view && !RememberedUpdate().Flag("due")) ShowUpdate();
            else CheckUpdate(false, view);
        };
        autoCheck.Toggled += (_, _) =>
        {
            if (loading) return;
            Save("checkUpdates", autoCheck.IsOn);
            // One that is on its way was not asked for by hand.
            if (!autoCheck.IsOn && updateState != UpdateState.Checking) StopCheck();
            if (!autoCheck.IsOn && !manualDownload && packageStop != null) StopPackage();
            MarkUpdate();
            CheckUpdateWhenDue();
        };
        previewUpdates.Toggled += (_, _) =>
        {
            if (loading) return;
            chosenPreviews = previewUpdates.IsOn;
            // What was found among the others says nothing any more.
            StopCheck();
            StopPackage();
            (updateTag, updatePage, updateAt) = ("", "", 0);
            Save(new JsonObject { ["previewUpdates"] = previewUpdates.IsOn, ["updateCheck"] = UpdateRecord() });
            ShowUpdateState(UpdateState.Unknown);
            if (autoCheck.IsOn) CheckUpdate(false);
        };
        updateTimer.Tick += (_, _) =>
        {
            // Setup or a scanner can still have a file open on the first attempt.
            if (packageStop == null && !restartRequested && UpdateDownload.Allowed &&
                (package != null || updatePage.Length == 0))
            {
                string? keep = package?.PathName;
                _ = Task.Run(() => UpdateDownload.Clean(keep));
            }
            // The window can stay open for weeks.
            updateTimer.Interval = TimeSpan.FromHours(1);
            CheckUpdateWhenDue();
        };
    }

    private void AddUpdateRows(StackPanel group)
    {
        // The note comes with the state.
        Setting(group, updateButton, Strings.Version($"{AppVersion} · {CrashHandling.Architecture}"), "\uE895", " ");
        AutomationProperties.SetLiveSetting(notes[updateButton], AutomationLiveSetting.Polite);
        Setting(group, autoCheck, Strings.AutoCheck, "\uE916");
        Setting(group, previewUpdates, Strings.PreviewUpdates, "\uE8FF");
        ShowUpdateState(updateState);
    }

    private void RestoreUpdates(JsonElement data)
    {
        autoCheck.IsOn = data.Field("checkUpdates").ValueKind != JsonValueKind.False;
        chosenPreviews = data.Field("previewUpdates").ValueKind switch
        {
            JsonValueKind.True => true,
            JsonValueKind.False => false,
            _ => null
        };
        // Only what makes a date, whatever the time zone.
        long at = (long)data.Field("updateCheck").Number("at");
        updateAt = at is > 0 and < 253_402_214_400 ? at : 0;
        updateTag = data.Field("updateCheck").Str("tag");
        var found = RememberedUpdate();
        previewUpdates.IsOn = found.Flag("previews");
        updatePage = found.Str("page");
        ShowUpdateState(updatePage.Length > 0 ? UpdateState.Newer : updateAt > 0 ? UpdateState.Current : UpdateState.Unknown);
    }

    private static string VersionOf(string tag) => tag.TrimStart('v');

    private JsonElement RememberedUpdate() => Native.Update(new JsonObject
    {
        ["ask"] = "remembered", ["current"] = AppVersion, ["previews"] = chosenPreviews, ["tag"] = updateTag, ["at"] = updateAt,
        ["now"] = DateTimeOffset.UtcNow.ToUnixTimeSeconds()
    });

    private JsonObject UpdateRecord() => new() { ["at"] = updateAt, ["tag"] = updateTag };

    private void CheckUpdateWhenDue()
    {
        if (!autoCheck.IsOn || updateStop != null || host.Closing || restartRequested || updatePanel != null) return;
        if (RememberedUpdate().Flag("due")) CheckUpdate(true);
        else if (updateState == UpdateState.Newer && packageState == "idle") FindPackage();
    }

    private void StopCheck()
    {
        updateStop?.Cancel();
        updateStop = null;
    }

    // An automatic check that fails says nothing. The next one comes soon enough.
    private async void CheckUpdate(bool automatic, bool view = false)
    {
        if (host.Closing) return;
        updateStop?.Cancel();
        var stop = updateStop = new CancellationTokenSource();
        if (!automatic) ShowUpdateState(UpdateState.Checking);
        JsonElement result;
        try
        {
            result = await UpdateClient.Ask(new JsonObject
            {
                ["ask"] = "check", ["current"] = AppVersion, ["previews"] = chosenPreviews
            }, true, stop.Token);
        }
        catch (OperationCanceledException) { return; }
        if (updateStop != stop || host.Closing) return;
        updateStop = null;
        if (result.Str("state") is not ("current" or "newer"))
        {
            if (automatic) return;
            if (view)
            {
                // The one that is known can still be shown.
                ShowUpdateState(UpdateState.Newer);
                if (ShowsAbout) ShowUpdate();
                return;
            }
            updateIssue = Strings.Notice("update", result.Str("reason") is { Length: > 0 } reason ? reason : "unreadable");
            ShowUpdateState(UpdateState.Failed);
            return;
        }
        if (updateTag != result.Str("tag") || (packageState is "failed" or "cacheFailed") ||
            (packageState == "installFailed" && !rejectedVersion)) StopPackage();
        (updateTag, updatePage) = (result.Str("tag"), result.Str("page"));
        updateAt = DateTimeOffset.UtcNow.ToUnixTimeSeconds();
        // Nobody waits for this to be saved. Without it, the next run only looks again.
        host.Send("set", args: new() { ["patch"] = new JsonObject { ["updateCheck"] = UpdateRecord() } });
        ShowUpdateState(updatePage.Length > 0 ? UpdateState.Newer : UpdateState.Current);
        if (updateState == UpdateState.Newer) FindPackage();
        else _ = Task.Run(() => UpdateDownload.Clean());
        if (view && updateState == UpdateState.Newer && ShowsAbout) ShowUpdate();
    }

    private void ShowUpdateState(UpdateState state)
    {
        bool answered = updateState == UpdateState.Checking && state != UpdateState.Checking;
        updateState = state;
        string label = state switch
        {
            UpdateState.Newer => Strings.ViewUpdate,
            UpdateState.Failed => Strings.Retry,
            _ => Strings.CheckUpdates
        };
        updateButton.Content = label;
        updateButton.IsEnabled = state != UpdateState.Checking;
        updateButton.Style = StyleFor(state == UpdateState.Newer ? "AccentButtonStyle" : "DefaultButtonStyle");
        AutomationProperties.SetName(updateButton, label);
        Note(updateButton, state switch
        {
            UpdateState.Checking => Strings.CheckingUpdates,
            UpdateState.Current => Strings.UpToDate(DateTimeOffset.FromUnixTimeSeconds(updateAt).LocalDateTime.ToString("g")),
            UpdateState.Newer => Strings.NewVersion(VersionOf(updateTag)),
            UpdateState.Failed => updateIssue,
            _ => ""
        });
        if (answered && notes.TryGetValue(updateButton, out var note)) Announce(note);
        MarkUpdate();
    }

    private void MarkUpdate()
    {
        // Without automatic checks there is nothing to be told of either.
        bool news = updateState == UpdateState.Newer && autoCheck.IsOn && InstallPlan().Flag("mark");
        SettingsMark.Visibility = aboutMark.Visibility = news ? Visibility.Visible : Visibility.Collapsed;
        string found = news ? ", " + Strings.NewVersion(VersionOf(updateTag)) : "";
        AutomationProperties.SetName(SettingsButton, Strings.Settings + found);
        AutomationProperties.SetName(aboutButton, Strings.About + found);
    }

    private async void ShowUpdate()
    {
        if (updatePanel != null || host.Closing || modal) return;
        if (packageState == "idle") FindPackage();
        string tag = updateTag, page = updatePage;
        var line = new TextBlock { Style = StyleFor("PreferenceNote"), TextWrapping = TextWrapping.Wrap };
        var text = new StackPanel { Spacing = 8 };
        // Its bar lies in the margin of the dialog.
        var body = new ScrollViewer
        {
            Content = text, HorizontalScrollMode = ScrollMode.Disabled, HorizontalContentAlignment = HorizontalAlignment.Stretch,
            Padding = new Thickness(0, 0, 16, 0), Margin = new Thickness(0, 0, -16, 0), IsTabStop = false
        };
        var close = new Button { Content = Strings.Close, MinWidth = 96 };
        var download = new Button { Content = Strings.DownloadPage, MinWidth = 96, Style = StyleFor("AccentButtonStyle") };
        AutomationProperties.SetAutomationId(download, "DownloadUpdate");
        var buttons = new StackPanel
        {
            Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, Spacing = 8,
            Children = { close, download }
        };
        var issue = new TextBlock { TextWrapping = TextWrapping.Wrap, Style = StyleFor("PreferenceNote") };
        var controls = new StackPanel { Spacing = 8, Children = { issue, buttons } };
        var content = new Grid { RowSpacing = 16 };
        foreach (var height in new[] { GridLength.Auto, new GridLength(1, GridUnitType.Star), GridLength.Auto })
            content.RowDefinitions.Add(new RowDefinition { Height = height });
        foreach (var part in new FrameworkElement[] { line, body, controls })
        {
            Grid.SetRow(part, content.Children.Count);
            content.Children.Add(part);
        }
        var dialog = updatePanel = new ContentDialog
        {
            XamlRoot = Root.XamlRoot, RequestedTheme = Root.ActualTheme, Title = Strings.UpdateTitle(VersionOf(tag)), Content = content
        };
        var primary = AddInstallButton(buttons, issue, dialog, tag);
        AutomationProperties.SetAutomationId(dialog, "UpdatePanel");
        // The buttons stay in sight. Only what is between them and the title scrolls. The width does
        // not depend on what there is to read.
        void Fit()
        {
            content.Width = Math.Clamp(Root.ActualWidth - 96, 240, 432);
            content.MaxHeight = Math.Clamp(Root.ActualHeight - 176, 120, 480);
            bool compact = content.Width < 420 && primary.Visibility == Visibility.Visible;
            buttons.Spacing = compact ? 5 : 8;
            buttons.Orientation = compact && content.Width < 340 ? Orientation.Vertical : Orientation.Horizontal;
            foreach (var button in new[] { close, download, primary })
            {
                button.MinWidth = compact ? 0 : 96;
                button.Padding = new Thickness(compact ? 3 : 12, 5, compact ? 3 : 12, 5);
                button.HorizontalAlignment = HorizontalAlignment.Stretch;
            }
        }
        void Resized(object sender, SizeChangedEventArgs e) => Fit();
        long visibility = primary.RegisterPropertyChangedCallback(UIElement.VisibilityProperty, (_, _) => Fit());
        Fit();
        Root.SizeChanged += Resized;
        var stop = new CancellationTokenSource();
        close.Click += (_, _) => dialog.Hide();
        download.Click += (_, _) => { dialog.Hide(); OpenReleasePage(page); };
        // The dialog starts at its first control, whatever has the focus until then.
        void Started(object sender, RoutedEventArgs e)
        {
            dialog.GotFocus -= Started;
            DispatcherQueue.TryEnqueue(() =>
            {
                if (updatePanel != dialog || host.Closing) return;
                var target = primary.Visibility == Visibility.Visible && primary.IsEnabled ? primary : download;
                target.Focus(FocusState.Programmatic);
            });
        }
        dialog.GotFocus += Started;
        void Show(JsonElement known, bool done) => FillUpdate(line, text, body, tag, page, known, done);
        Show(updateDetails.Tag == tag ? updateDetails.Known : default, updateDetails.Tag == tag);
        if (updateDetails.Tag != tag) Load();
        try { await dialog.ShowAsync(); }
        // Another dialog of the system can be open already.
        catch (Exception e) { Native.OutputDebugString($"Update panel {e.HResult}\n"); }
        finally
        {
            stop.Cancel();
            Root.SizeChanged -= Resized;
            primary.UnregisterPropertyChangedCallback(UIElement.VisibilityProperty, visibility);
            refreshInstall = null;
            updatePanel = null;
            // A failed preparation can now present its own dialog, even if it fails synchronously.
            if (restartRequested)
            {
                if (!host.Closing && host.Phase == ClosePhase.Ready && updateTag == tag && packageState == "ready")
                    RequestClose(null, true);
                else restartRequested = false;
            }
            // It can go because the window asks something else, which has the focus by now.
            if (!host.Closing && !modal && ShowsAbout) updateButton.Focus(FocusState.Programmatic);
        }

        async void Load()
        {
            try
            {
                var known = await UpdateClient.Ask(new JsonObject
                {
                    ["ask"] = "details", ["tag"] = tag, ["language"] = Strings.Language
                }, false, stop.Token, progress: soFar => Show(soFar, false));
                // Whatever could not be read is tried again the next time.
                if (known.Field("notes").ValueKind == JsonValueKind.Object) updateDetails = (tag, known);
                if (updatePanel == dialog) Show(known, true);
            }
            catch (OperationCanceledException) { }
        }
    }

    private void FillUpdate(TextBlock line, StackPanel text, ScrollViewer body, string tag, string page, JsonElement known, bool done)
    {
        long bytes = (long)known.Number("bytes");
        line.Text = $"{AppVersion} → {VersionOf(tag)}" + (bytes > 0 ? " · " + Strings.FileSize(bytes) : "");
        text.Children.Clear();
        if (known.Field("package").ValueKind == JsonValueKind.False)
            text.Children.Add(new TextBlock
            {
                Text = Strings.NoInstaller(CrashHandling.Architecture), Style = StyleFor("BodyTextBlockStyle"), TextWrapping = TextWrapping.Wrap
            });
        if (!done)
        {
            text.Children.Add(new TextBlock { Text = Strings.LoadingNotes, Style = StyleFor("PreferenceNote") });
            return;
        }
        if (known.Field("notes") is not { ValueKind: JsonValueKind.Object } notes)
        {
            var link = new HyperlinkButton { Content = Strings.UpdateNotes, Padding = new Thickness(0, 4, 0, 4) };
            link.Click += (_, _) => OpenReleasePage(page);
            text.Children.Add(link);
            return;
        }
        foreach (var item in notes.Field("summary").EnumerateArray()) text.Children.Add(Bullet(item.GetString()!, false));
        if (notes.Field("changes").GetArrayLength() == 0) return;
        var changes = new StackPanel { Spacing = 6 };
        var log = new Expander
        {
            Header = Strings.Releases, Content = changes, Margin = new Thickness(0, 4, 0, 0),
            HorizontalAlignment = HorizontalAlignment.Stretch, HorizontalContentAlignment = HorizontalAlignment.Stretch
        };
        AutomationProperties.SetAutomationId(log, "UpdateChanges");
        log.Expanding += (_, _) =>
        {
            // Most people never look, so it is made when somebody does.
            if (changes.Children.Count == 0) FillChanges(changes, notes.Field("changes"));
            // Opened at the lower edge, all that is new would be below it.
            DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, () =>
            {
                if (log.IsLoaded) body.ChangeView(null, log.TransformToVisual(text).TransformPoint(default).Y, null);
            });
        };
        text.Children.Add(log);
    }

    private static void FillChanges(StackPanel changes, JsonElement groups)
    {
        foreach (var group in groups.EnumerateArray())
        {
            var heading = new TextBlock
            {
                Text = group.Str("title"), Style = StyleFor("BodyStrongTextBlockStyle"),
                Margin = new Thickness(0, changes.Children.Count == 0 ? 0 : 8, 0, 0)
            };
            AutomationProperties.SetHeadingLevel(heading, AutomationHeadingLevel.Level2);
            changes.Children.Add(heading);
            foreach (var item in group.Field("items").EnumerateArray()) changes.Children.Add(Bullet(item.GetString()!, true));
        }
    }

    private static Grid Bullet(string text, bool minor)
    {
        var row = new Grid { ColumnSpacing = 8 };
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        row.ColumnDefinitions.Add(new ColumnDefinition());
        foreach (string part in new[] { "•", text })
        {
            var block = new TextBlock { Text = part, Style = StyleFor(minor ? "MinorText" : "BodyTextBlockStyle"), TextWrapping = TextWrapping.Wrap };
            Grid.SetColumn(block, row.Children.Count);
            row.Children.Add(block);
        }
        AutomationProperties.SetAccessibilityView((UIElement)row.Children[0], AccessibilityView.Raw);
        return row;
    }

    private static async void OpenReleasePage(string page)
    {
        // The library only gives out pages of the project.
        try { await Launcher.LaunchUriAsync(new Uri(page)); }
        catch (Exception) { } // The system may have no registered handler.
    }
}
