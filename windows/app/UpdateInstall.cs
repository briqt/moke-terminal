// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Diagnostics;
using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private string packageState = "idle";
    private bool manualDownload, metered, restartRequested;
    private CancellationTokenSource? packageStop;
    private UpdateDownload? package;
    private Action? refreshInstall;
    private bool rejectedVersion;

    private JsonElement InstallPlan() => Native.Update(new JsonObject
    {
        ["ask"] = "install", ["language"] = Strings.Language, ["automatic"] = autoCheck.IsOn,
        ["allowed"] = UpdateDownload.Allowed, ["state"] = packageState,
        ["metered"] = metered, ["manual"] = manualDownload
    });

    private void PackageState(string state)
    {
        packageState = state;
        MarkUpdate();
        refreshInstall?.Invoke();
    }

    private void StopPackage()
    {
        packageStop?.Cancel();
        packageStop = null;
        manualDownload = false;
        rejectedVersion = false;
        package = null;
        PackageState("idle");
    }

    // One owner throughout the manifest and transfer. A closed panel does not interrupt an
    // explicitly requested download. A change of feed or release retires the previous owner.
    private async void FindPackage(bool manual = false)
    {
        if (host.Closing || updateState != UpdateState.Newer || !UpdateDownload.Allowed || restartRequested) return;
        var tag = updateTag;
        if (packageStop != null || packageState is "ready" or "installFailed") return;
        using var owner = new CancellationTokenSource();
        packageStop = owner;
        manualDownload = manual;
        bool Current() => packageStop == owner && tag == updateTag && !host.Closing;
        PackageState("checking");
        try
        {
            var stop = owner.Token;
            bool rejected = await Task.Run(() =>
            {
                var failed = Path.Combine(UpdateDownload.Root, "update.failed");
                return File.Exists(failed) && new FileInfo(failed).Length <= 128 &&
                    File.ReadAllText(failed) == VersionOf(tag);
            }, stop);
            if (!Current()) return;
            rejectedVersion = rejected;
            if (rejected)
            {
                PackageState("installFailed");
                return;
            }
            var candidate = package ?? await UpdateDownload.Locate(tag, AppVersion, stop);
            if (!Current()) return;
            if (candidate == null) { PackageState("failed"); return; }
            package = candidate;
            bool cached = await Task.Run(async () =>
            {
                candidate.SelectCache(manual);
                UpdateDownload.Clean(candidate.PathName);
                return await candidate.Cached(stop);
            }, stop);
            if (!Current()) return;
            if (!cached)
            {
                metered = UpdateDownload.Metered();
                if (!InstallPlan().Flag("fetch")) { PackageState("offered"); return; }
                PackageState("downloading");
                await Task.Run(() => candidate.Fetch(stop), stop);
                if (!Current()) return;
            }
            PackageState("ready");
        }
        catch (UpdateDownload.CacheConflict) { if (Current()) PackageState("cacheFailed"); }
        catch (Exception) { if (Current()) PackageState("failed"); }
        finally { if (packageStop == owner) packageStop = null; }
    }

    private Button AddInstallButton(StackPanel buttons, TextBlock issue, ContentDialog dialog, string tag)
    {
        var action = new Button { Style = StyleFor("AccentButtonStyle"), MinWidth = 96 };
        var page = (Button)buttons.Children[1];
        buttons.Children.Add(action);
        void Refresh()
        {
            var plan = InstallPlan();
            string label = plan.Str("action");
            bool same = updateTag == tag;
            bool visible = same && label.Length > 0;
            action.Visibility = visible ? Visibility.Visible : Visibility.Collapsed;
            action.Content = label;
            action.IsEnabled = same && plan.Flag("active");
            page.Style = StyleFor(visible ? "DefaultButtonStyle" : "AccentButtonStyle");
            issue.Text = same ? plan.Str("issue") : "";
            issue.Visibility = issue.Text.Length == 0 ? Visibility.Collapsed : Visibility.Visible;
        }
        action.Click += (_, _) =>
        {
            if (tag != updateTag || host.Phase != ClosePhase.Ready || !UpdateDownload.Allowed) return;
            if (packageState is "offered" or "failed" or "cacheFailed") { FindPackage(true); return; }
            if (packageState != "ready" || package == null || restartRequested) return;
            if (AnotherWindow())
            {
                issue.Text = Strings.CloseOtherWindows;
                issue.Visibility = Visibility.Visible;
                return;
            }
            restartRequested = true;
            dialog.Hide();
        };
        refreshInstall = Refresh;
        Refresh();
        return action;
    }

    private void SignalUpdateReady()
    {
        _ = Task.Run(() => UpdateDownload.Ready(AppVersion));
        const string prefix = "--update-failed=";
        string? arg = Environment.GetCommandLineArgs().FirstOrDefault(s => s.StartsWith(prefix, StringComparison.Ordinal));
        if (arg == null || arg.Length > prefix.Length + 64) return;
        string version = arg[prefix.Length..];
        var release = Native.Update(new JsonObject
        {
            ["ask"] = "remembered", ["tag"] = "v" + version, ["current"] = AppVersion,
            ["at"] = 0, ["now"] = 0, ["previews"] = true
        });
        if (release.Str("page") is not { Length: > 0 } page) return;
        if (release.Str("tag") == updateTag) PackageState("installFailed");
        void Dismiss() => Withdraw("updateFailed");
        Notify(NoticeKind.Offer, "updateFailed", Strings.UpdateFailed(version, AppVersion),
            close: Dismiss, actions: (Strings.DownloadPage, () => { Dismiss(); OpenReleasePage(page); }));
    }

    // An elevated instance has a different application key but shares this installation.
    // No session should be ended just to learn that setup cannot proceed.
    private static bool AnotherWindow()
    {
        try
        {
            using var current = Process.GetCurrentProcess();
            var copies = Process.GetProcessesByName(current.ProcessName);
            try { return copies.Any(p => p.Id != current.Id && p.SessionId == current.SessionId); }
            finally { foreach (var copy in copies) copy.Dispose(); }
        }
        catch (Exception) { return true; }
    }

    // The caller has completed the ordinary close inspection. Until setup has unpacked the
    // replacement, keep the old window and its sessions alive and block any further commands.
    private async void PrepareUpdate()
    {
        var candidate = package;
        string tag = updateTag;
        host.Phase = ClosePhase.Removing;
        SetFocus(false);
        Shield.Visibility = Visibility.Visible;
        Confirm.Visibility = Cancel.Visibility = Visibility.Collapsed;
        PackageState("preparing");
        Question.Text = InstallPlan().Str("action");
        Consequence.Text = "";
        try
        {
            if (AnotherWindow()) throw new InvalidOperationException();
            if (candidate == null || !UpdateDownload.Allowed) throw new InvalidOperationException();
            using var limit = new CancellationTokenSource(TimeSpan.FromMinutes(2));
            using var file = await Task.Run(() => candidate.Open(limit.Token), limit.Token);
            if (host.Closing || package != candidate || updateTag != tag || !restartRequested) throw new InvalidOperationException();
            string ticket = Guid.NewGuid().ToString("N");
            EventWaitHandle Signal(string suffix) => new(false, EventResetMode.ManualReset,
                $"com.mokelabs.terminal.update.{ticket}.{suffix}");
            using var prepared = Signal("prepared");
            using var consent = Signal("consent");
            using var ready = Signal("ready");
            using var process = Process.Start(new ProcessStartInfo
            {
                FileName = candidate.PathName, WorkingDirectory = UpdateDownload.Root,
                UseShellExecute = false, Arguments = $"/update /ticket={ticket} /DIR=\"{UpdateDownload.Root}\" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP-"
            }) ?? throw new IOException();
            while (!prepared.WaitOne(0))
            {
                if (process.HasExited || host.Closing) throw new IOException();
                await Task.Delay(100, limit.Token);
            }
            if (host.Closing || !restartRequested || candidate != package || tag != updateTag || process.HasExited ||
                AnotherWindow() || !consent.Set()) throw new IOException();
            host.Shutdown();
        }
        catch (Exception)
        {
            if (host.Closing) return;
            bool other = AnotherWindow();
            if (!other) candidate?.Remove();
            Confirm.Visibility = Cancel.Visibility = Visibility.Visible;
            CancelClose();
            PackageState(other ? "ready" : "installFailed");
            if (other) Notify(NoticeKind.Failure, "otherWindows", Strings.CloseOtherWindows, passes: true);
            if (ShowsAbout) ShowUpdate();
        }
    }
}
