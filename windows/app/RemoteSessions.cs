// Copyright (C) 2026 郑州墨客智能科技有限公司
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
    private readonly HashSet<(ulong View, ulong Attempt)> readingRemote = [];
    private RemoteChoices? browser;
    private Flyout? remoteMenu;
    private bool allowCreate, allowRename, checkDisconnect;
    internal bool RemoteMenuOpen => remoteMenu?.IsOpen == true;

    // The session event can arrive just before its group count. Keep the same
    // live source enabled. Actions use the exact generation of the displayed list.
    private SessionRow? GroupSource(string id)
    {
        if (!remoteGroups.TryGetValue(id, out var group)) return null;
        var row = sessions.Find(s => s.Id == group.View && s.GroupId == id && !s.Hidden);
        if (row?.Remote is not { } login || !login.CanRefresh(group.Attempt)) return null;
        if (group.State is ("unreadable" or "idle") && login.Catalog.State == group.State) return row;
        return group.State == "known" && group.Count >= 0 && login.HasList(group.Attempt) &&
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
                Text = Strings.OtherSessions, Style = StyleFor("Subtle"), TextWrapping = TextWrapping.Wrap
            }, 0);
            Cell(line, footer.Status, 1);
            Cell(line, footer.Checking, 1);
            Cell(line, footer.Arrow, 2);
            button.Click += (_, _) => BrowseRemotes(id, button);
            remoteFooters.Add(id, footer);
        }
        bool available = GroupSource(id) != null;
        string state = data?.State ?? (group.All(s => s.Remote?.Stage == "disconnected") ? "offline" : "connecting");
        bool checking = !available && state is ("known" or "connecting" or "checking");
        string label = available && state == "known" ? data!.Count.ToString() : checking ? "" : Strings.RemoteStatus(state, true);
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

    private void BrowseRemotes(string id, FrameworkElement anchor, SessionRow? owner = null, RemoteItem? rename = null,
        RejectedName? draft = null)
    {
        var source = owner ?? GroupSource(id);
        if (host.Phase != ClosePhase.Ready || RemoteMenuOpen || settings || source?.Remote is not { } login ||
            source.Hidden || !sessions.Contains(source) || !login.CanRefresh(login.Attempt)) return;
        if (draft != null && !draft.Matches(login)) return;
        if (owner != null && draft == null && (rename == null || !allowRename || login.Catalog.OwnToken != rename.Token ||
            login.Catalog.Managed(rename.Token)?.Name != rename.Name)) return;
        // Validate again after the dialog. No provisional tab, refresh or
        // remote action belongs to a navigation the user hasn't accepted.
        if (DeferHostLeave(() => BrowseRemotes(id, anchor, owner, rename, draft))) return;
        if (browsing && !Switch(source)) return;
        var choices = new RemoteChoices(this, source, false);
        var flyout = new Flyout
        {
            Placement = FlyoutPlacementMode.Right, FlyoutPresenterStyle = StyleFor("PickerStyle"),
            ShouldConstrainToRootBounds = true,
            Content = choices.Body
        };
        browser = choices;
        remoteMenu = flyout;
        view.SetFocus(false);
        UpdateChoices(choices);
        if (draft != null) choices.EditName(draft.Item, draft.Text);
        else if (rename != null) choices.EditName(rename);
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
            if (rename == null && draft == null) RefreshRemotes(choices);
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
            row.Remote.Catalog.State is "offline" or "notInstalled")
        {
            remoteMenu?.Hide();
            return;
        }
        UpdateChoices(choices);
    }

    internal void UpdateChoices(RemoteChoices choices)
    {
        var row = choices.Source;
        choices.Update(row.Remote!.Catalog, openingRemote.GetValueOrDefault(row.GroupId));
    }

    private bool StillShowing(RemoteChoices choices)
    {
        var row = choices.Source;
        if (host.Phase != ClosePhase.Ready || !sessions.Contains(row) || row.Hidden ||
            row.Remote?.Attempt != choices.Attempt) return false;
        return choices.InPane ? view.Chooser == choices && !offTerminal && current == row && row.Remote.Choosing :
            RemoteMenuOpen && browser == choices && remoteGroups.ContainsKey(row.GroupId) &&
            row.Remote.CanRefresh(choices.Attempt);
    }

    private void RefreshRemotes(RemoteChoices choices)
    {
        if (!StillShowing(choices) || choices.Source.Remote!.Command != 0 ||
            choices.Source.Remote.Catalog.Busy || openingRemote.ContainsKey(choices.Source.GroupId)) return;
        // Wait for the latest list before enabling a name submission.
        // Neither finishing the read nor restoring a name sends a command.
        var key = (choices.Source.Id, choices.Attempt);
        if (!readingRemote.Add(key)) return;
        void UpdateEditors()
        {
            if (view.Chooser?.Source == choices.Source) view.Chooser.UpdateEditor();
            if (browser?.Source == choices.Source) browser.UpdateEditor();
        }
        choices.Error("");
        UpdateEditors();
        if (!host.Send("remoteRefresh", choices.Source.Id, new() { ["attempt"] = choices.Attempt }, result =>
        {
            readingRemote.Remove(key);
            UpdateEditors();
            if (!result.Ok() && StillShowing(choices) && !choices.Editing)
                choices.Error(Strings.ManageError(result.Str("code")));
        }))
        {
            readingRemote.Remove(key);
            UpdateEditors();
        }
    }

    // A name that was not sent goes on where it was entered, with the reason beside it.
    private void ReviseName(RemoteChoices entered, RejectedName draft, string message)
    {
        var source = entered.Source;
        if (browser == entered && remoteMenu is { } leaving)
        {
            leaving.Closed += (_, _) => Root.DispatcherQueue.TryEnqueue(() => ReviseName(entered, draft, message));
            return;
        }
        if (host.Closing) return;
        if (!modal && !offTerminal && !source.Hidden && sessions.Contains(source) && draft.Matches(source.Remote!))
        {
            RemoteChoices? Shown() => view.Chooser?.Source == source ? view.Chooser : browser?.Source == source ? browser : null;
            if (Shown() is { } open) open.EditName(draft.Item, draft.Text);
            else
            {
                FrameworkElement anchor = !compact && !folded.Contains(source.GroupId) &&
                    remoteFooters.TryGetValue(source.GroupId, out var footer) && footer.Button.IsLoaded ? footer.Button : Toggle;
                BrowseRemotes(source.GroupId, anchor, source, draft: draft);
            }
            if (Shown() is { Editing: true } editor)
            {
                editor.Error(message);
                return;
            }
        }
        Report("manage", "review", attached: false, message: Strings.RemoteChange(draft.Item == null, draft.Text) + "\n" + message);
    }

    private void ChooseRemote(RemoteChoices choices, RemoteCatalog catalog, RemoteItem? item, string? entered = null)
    {
        var source = choices.Source;
        if (!StillShowing(choices) || !ReferenceEquals(source.Remote!.Catalog, catalog) ||
            catalog.Busy || source.Remote.Command != 0 || openingRemote.ContainsKey(source.GroupId)) return;
        string? name = entered?.Trim();
        bool create = name != null && item == null;
        bool rename = name != null && item != null;
        if (name == null)
        {
            if (item == null ? !choices.InPane || !catalog.Shell :
                catalog.State != "known" || !catalog.Items.Contains(item)) return;
        }
        else if (!source.Remote.Target.Tmux || source.Remote.Target.Config || catalog.State != "known" ||
            (create ? !allowCreate || !catalog.CanCreate :
                !allowRename || catalog.Managed(item!.Token)?.Name != item.Name))
        {
            choices.Error(Strings.StaleSessions);
            return;
        }

        var original = current;
        ulong landing = create ? catalog.Landing : rename ? source.Id : item?.Landing ?? source.Id;
        bool fresh = landing == 0;
        var target = fresh ? InsertRow(source.Remote.Target) : sessions.Find(s => s.Id == landing && !s.Hidden);
        if (target?.Remote is not { Command: 0 } login || target.GroupId != source.GroupId ||
            (create && (!login.Pending || !login.Target.SameEndpoint(source.Remote.Target))))
        {
            if (fresh && target != null) Remove(target, false);
            choices.Error(Strings.StaleSessions);
            return;
        }
        var args = new JsonObject { ["attempt"] = choices.Attempt, ["generation"] = catalog.Generation };
        if (name != null) args["name"] = name;
        if (item != null) args["token"] = item.Token;
        if (!rename && (item != null || create))
        {
            args["sourceView"] = source.Id;
            args["targetAttempt"] = login.Attempt;
            if (!create) args["reuseOnly"] = login.ReuseOnly;
        }
        bool mayLogin = rename || !login.ReuseOnly;
        // Bind before submitting, as for a regular open. A rejection can then
        // retire this provisional view without a later surface recreating it.
        if (fresh && !Switch(target, true))
        {
            Remove(target, false);
            return;
        }
        long origin = navigationEpoch;
        ulong before = login.Attempt;
        string op = create ? "remoteCreate" : rename ? "remoteRename" : item == null ? "remoteShell" : "remoteSelect";
        void Complete(System.Text.Json.JsonElement result)
        {
            openingRemote.Remove(source.GroupId);
            bool abandoning = login.Cancelling || target.CloseAfterLogin;
            login.FinishSelection(result);
            bool follow = navigationEpoch == origin && !offTerminal && host.Phase == ClosePhase.Ready;
            bool cancelled = result.Str("status") == "cancelled" || result.Str("code") == "cancelled";
            RejectedName? draft = null;
            if (result.Ok())
            {
                ulong view = result.Field("data").Number("view");
                // The native session refreshes its own list after a write.
                if (!rename && follow && !target.CloseAfterLogin &&
                    sessions.Find(s => s.Id == view && s.GroupId == source.GroupId && !s.Hidden) is { } actual)
                    Switch(actual);
            }
            else if (before == login.Attempt && !cancelled)
            {
                string code = result.Str("code");
                string message = name != null ? Strings.ManageError(code) :
                    code == "stale" ? Strings.StaleSessions : Strings.HostError(code);
                if (follow && !abandoning && entered != null &&
                    RejectedName.Read(result, choices.Attempt, item, entered) is { } rejected &&
                    !source.Hidden && sessions.Contains(source) && rejected.Matches(source.Remote)) draft = rejected;
                else if (StillShowing(choices)) choices.Error(message);
                else if (follow || name != null)
                    // The list it was entered in has gone. Say what this is about.
                    Report("manage", code, attached: false,
                        message: name == null ? message : Strings.RemoteChange(create, name) + "\n" + message);
            }
            if (fresh && login.Attempt == 0 && (!result.Ok() || result.Field("data").Number("view") != target.Id))
            {
                if (follow && current == target && original is { Hidden: false } && sessions.Contains(original)) Switch(original);
                Remove(target, false);
            }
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
            if (draft != null)
                ReviseName(choices, draft, result.Str("code") == "stale" ? Strings.ReviewName : Strings.ManageError(result.Str("code")));
        }
        if (!host.SendTracked(op, target.Id, args, Complete, out ulong id))
        {
            if (fresh) Remove(target, false);
            return;
        }
        openingRemote[source.GroupId] = item?.Token ?? "";
        choices.Error("");
        login.BeginSelection(id, name == null ? null : new ManagementLogin(id, before, create, name));
        target.RefreshState();
        if (!choices.InPane) remoteMenu?.Hide();
        if (!fresh && mayLogin && (current != target || offTerminal))
        {
            Switch(target);
            origin = navigationEpoch;
        }
        UpdateHeader();
    }
}
