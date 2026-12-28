// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private sealed record RemoteGroup(ulong View, ulong Attempt, ulong Generation, string State, int Count);
    private sealed record Footer(Button Button, TextBlock Status, ProgressRing Checking, FontIcon Arrow);
    private readonly Dictionary<string, RemoteGroup> remoteGroups = [];
    private readonly Dictionary<string, Footer> remoteFooters = [];
    private readonly Dictionary<string, string> openingRemote = [];
    private RemoteChoices? chooser, browser;
    private Flyout? remoteMenu;
    private bool RemoteMenuOpen => remoteMenu?.IsOpen == true;

    // The session event can arrive just before its group count. Keep the same
    // live source enabled. Actions use the exact generation of the displayed list.
    private SessionRow? GroupSource(string id)
    {
        if (!remoteGroups.TryGetValue(id, out var group) || group.State != "known" || group.Count < 0)
            return null;
        var row = sessions.Find(s => s.Id == group.View && s.GroupId == id && !s.Hidden);
        return row?.Remote is { } login && login.HasList(group.Attempt) &&
            login.Catalog.Generation >= group.Generation ? row : null;
    }

    private Button? RemoteFooter(string id, IEnumerable<SessionRow> group)
    {
        if (!tmuxEnabled || id.Length == 0) return null;
        remoteGroups.TryGetValue(id, out var data);
        if (data == null && !group.Any(s => s.Remote?.Target.Tmux == true)) return null;
        if (!remoteFooters.TryGetValue(id, out var footer))
        {
            var line = Columns(3);
            line.Margin = new Thickness(40, 0, 10, 0);
            line.ColumnDefinitions[1].Width = line.ColumnDefinitions[2].Width = GridLength.Auto;
            var button = new Button { Content = line, Style = StyleFor("Quiet"), MinHeight = 28, Margin = new Thickness(4, 0, 4, 0) };
            footer = new(button, new TextBlock { Style = StyleFor("Subtle") },
                new ProgressRing { Width = 14, Height = 14, MinWidth = 0, MinHeight = 0 },
                new FontIcon { Glyph = "\uE76C", FontSize = 10 });
            Cell(line, new TextBlock
            {
                Text = Strings.OtherSessions, Style = StyleFor("Subtle"), TextTrimming = TextTrimming.CharacterEllipsis
            }, 0);
            Cell(line, footer.Status, 1);
            Cell(line, footer.Checking, 1);
            Cell(line, footer.Arrow, 2);
            button.Click += (_, _) => BrowseRemotes(id, button);
            remoteFooters.Add(id, footer);
        }
        bool available = GroupSource(id) != null;
        string state = data?.State ?? "connecting";
        bool checking = !available && state is ("known" or "connecting" or "checking");
        string label = available ? data!.Count.ToString() : checking ? "" : Strings.RemoteStatus(state, true);
        if (footer.Status.Text == label && footer.Button.IsEnabled == available &&
            footer.Checking.IsActive == checking) return footer.Button;
        footer.Status.Text = label;
        footer.Checking.IsActive = checking;
        footer.Checking.Visibility = checking ? Visibility.Visible : Visibility.Collapsed;
        footer.Button.IsEnabled = available;
        footer.Arrow.Visibility = available ? Visibility.Visible : Visibility.Collapsed;
        AutomationProperties.SetName(footer.Button, Strings.OtherSessions + " " + (checking ? Strings.RemoteStatus("checking") : label));
        return footer.Button;
    }

    private void BrowseRemotes(string id, FrameworkElement anchor)
    {
        if (host.Phase != ClosePhase.Ready || RemoteMenuOpen || GroupSource(id) is not { } source) return;
        var choices = new RemoteChoices(this, source, false);
        var flyout = new Flyout
        {
            Placement = FlyoutPlacementMode.Right, FlyoutPresenterStyle = StyleFor("PickerStyle"),
            Content = choices.Body
        };
        browser = choices;
        remoteMenu = flyout;
        SetFocus(false);
        UpdateChoices(choices);
        void Fit()
        {
            choices.Body.Width = Math.Min(332, Math.Max(1, Root.ActualWidth - 44));
            choices.Body.MaxHeight = Math.Min(684, Math.Max(1, Root.ActualHeight - 48));
        }
        void ResizeList(object sender, SizeChangedEventArgs e) => Fit();
        Fit();
        Root.SizeChanged += ResizeList;
        long origin = navigationEpoch;
        flyout.Opened += (_, _) =>
        {
            if (browser != choices) return;
            choices.FocusList();
            RefreshRemotes(choices);
        };
        flyout.Closed += (_, _) =>
        {
            Root.SizeChanged -= ResizeList;
            if (browser != choices) return;
            browser = null;
            remoteMenu = null;
            if (navigationEpoch == origin && !modal && !offTerminal) FocusTerminal();
        };
        flyout.ShowAt(anchor);
    }

    private void SyncRemoteFlyout()
    {
        if (browser is not { } choices) return;
        var row = choices.Source;
        if (row.Hidden || !sessions.Contains(row) || choices.Attempt != row.Remote?.Attempt ||
            !remoteGroups.ContainsKey(row.GroupId) || row.Remote.Stage == "disconnected" ||
            row.Remote.Catalog.State is "offline" or "notInstalled" or "unreadable")
        {
            remoteMenu?.Hide();
            return;
        }
        UpdateChoices(choices);
    }

    private void UpdateChoices(RemoteChoices choices)
    {
        var row = choices.Source;
        choices.Update(row.Remote!.Catalog, openingRemote.GetValueOrDefault(row.GroupId));
    }

    private bool StillShowing(RemoteChoices choices)
    {
        var row = choices.Source;
        if (host.Phase != ClosePhase.Ready || !sessions.Contains(row) || row.Hidden ||
            row.Remote?.Attempt != choices.Attempt) return false;
        return choices.InPane ? chooser == choices && !offTerminal && current == row && row.Remote.Choosing :
            RemoteMenuOpen && browser == choices && remoteGroups.ContainsKey(row.GroupId) &&
            row.Remote.HasList(choices.Attempt);
    }

    private void RefreshRemotes(RemoteChoices choices)
    {
        if (!StillShowing(choices) || choices.Source.Remote!.Catalog.Busy) return;
        choices.Error("");
        host.Send("remoteRefresh", choices.Source.Id, new() { ["attempt"] = choices.Attempt }, result =>
        {
            if (!result.Ok() && StillShowing(choices)) choices.Error(Strings.HostError(result.Str("code")));
        });
    }

    private void ChooseRemote(RemoteChoices choices, RemoteCatalog catalog, RemoteItem? item)
    {
        var source = choices.Source;
        if (!StillShowing(choices) || !ReferenceEquals(source.Remote!.Catalog, catalog) ||
            catalog.Busy || source.Remote.Command != 0 || openingRemote.ContainsKey(source.GroupId)) return;
        if (item == null ? !choices.InPane || !catalog.Shell :
            catalog.State != "known" || !catalog.Items.Contains(item)) return;

        ulong landing = item?.Landing ?? source.Id;
        bool fresh = landing == 0;
        var target = fresh ? InsertRow(source.Remote.Target) : sessions.Find(s => s.Id == landing && !s.Hidden);
        if (target?.Remote is not { Command: 0 } login || target.GroupId != source.GroupId)
        {
            choices.Error(Strings.StaleSessions);
            return;
        }
        var args = new JsonObject { ["attempt"] = choices.Attempt, ["generation"] = catalog.Generation };
        if (item != null)
        {
            args["sourceView"] = source.Id;
            args["token"] = item.Token;
            args["targetAttempt"] = login.Attempt;
            args["reuseOnly"] = login.ReuseOnly;
        }
        bool mayLogin = !login.ReuseOnly;
        // Bind before submitting, as for a regular open. A rejection can then
        // retire this provisional view without a later surface recreating it.
        if (fresh && !Switch(target, true))
        {
            Remove(target, false);
            return;
        }
        long origin = navigationEpoch;
        ulong before = login.Attempt;
        void Complete(System.Text.Json.JsonElement result)
        {
            openingRemote.Remove(source.GroupId);
            login.FinishSelection(result);
            bool follow = navigationEpoch == origin && !offTerminal && host.Phase == ClosePhase.Ready;
            if (result.Ok())
            {
                ulong view = result.Field("data").Number("view");
                if (follow && !target.CloseAfterLogin &&
                    sessions.Find(s => s.Id == view && s.GroupId == source.GroupId && !s.Hidden) is { } actual)
                    Switch(actual);
            }
            else if (before == login.Attempt && result.Str("status") != "cancelled")
            {
                string code = result.Str("code");
                string message = code == "stale" ? Strings.StaleSessions : Strings.HostError(code);
                if (StillShowing(choices)) choices.Error(message);
                else if (follow) ShowError("ssh", message);
            }
            if (fresh && login.Attempt == 0 && (!result.Ok() || result.Field("data").Number("view") != target.Id))
                Remove(target, false);
            if (sessions.Contains(target))
            {
                target.RefreshState();
                if (target.CloseAfterLogin)
                {
                    target.CloseAfterLogin = false;
                    RequestClose(target);
                }
            }
            UpdateHeader();
        }
        if (!host.SendTracked(item == null ? "remoteShell" : "remoteSelect", target.Id, args, Complete, out ulong id))
        {
            if (fresh) Remove(target, false);
            return;
        }
        openingRemote[source.GroupId] = item?.Token ?? "";
        choices.Error("");
        login.BeginSelection(id);
        if (!choices.InPane) remoteMenu?.Hide();
        if (!fresh && mayLogin && (current != target || offTerminal))
        {
            Switch(target);
            origin = navigationEpoch;
        }
        UpdateHeader();
    }
}
