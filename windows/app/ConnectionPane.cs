// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Windows.System;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private bool CanType => attached && current?.Id == bound && current.Remote?.AcceptsInput != false;
    private long inputEpoch;
    private bool awaitingTextKey;
    private readonly HashSet<uint> remoteKeys = [];
    private Control? paneFocus;
    private PasswordBox? password;
    private CheckBox? savePassword;
    private (SessionRow? Row, ulong Attempt, ulong ServerQuestion, string Stage, LoginQuestion? Prompt,
        bool Pending, bool Cancelling, string Error, string Detail, string OldKey, string NewKey, bool Jump, string Wait, bool Control,
        bool Challenge, string Issue, bool Dismissed) pane;
    // Closing the offer to log in again lasts until the session is next brought to the front.
    private (SessionRow? Row, long Epoch) dismissedControl;

    // The title names the host of the session in front. Name what failed
    // when it is the hop before it, or when there is no such session.
    private string LoginError(Connection login, bool jump, bool titled = true)
    {
        if (login.Target.RouteNetwork.Length != 0 && IsNetworkError(login.Error))
            return Strings.NetworkError(login.Error, NetworkName(login.Target.RouteNetwork));
        string message = Strings.HostError(login.Error);
        if (login.Target is { Config: true, Jump: null } || login.Target.Address == "" || login.Error is "" or "cancelled") return message;
        bool via = login.Target.Jump != null &&
            (jump || login.Error is "jumpKeyMissing" or "jumpUnsupported" or "jumpChain" or "jumpCycle");
        if (titled && !via) return message;
        return Strings.Concerning(HopName(login.Target, via), message);
    }

    private static string HopName(RemoteHost target, bool jump) =>
        (jump && target.Jump != null ? Strings.JumpHost + " " : "") + target.Destination(jump);

    private bool StartConnection(SessionRow row, JsonObject? open = null, string? alternative = null)
    {
        long origin = navigationEpoch;
        // Restored tabs start on selection and do not pass through Open.
        if (!networkReady && row.Remote is { Deferred: true, Target.RouteNetwork.Length: > 0 } restored)
        {
            EnsureNetwork(ok =>
            {
                if (ok && origin == navigationEpoch && current == row && !row.Hidden &&
                    host.Phase == ClosePhase.Ready && restored.Deferred && restored.Command == 0)
                    StartConnection(row);
            });
            return true;
        }
        var args = alternative == null ? open : new JsonObject
        {
            [alternative == "shell" ? "useShell" : "useSsh"] = true, ["attempt"] = row.Remote!.Attempt
        };
        if (!host.SendTracked(open == null ? "restart" : "open", row.Id, args, result =>
        {
            var login = row.Remote!;
            if (!networkReady && current == row && sessions.Contains(row) && login.AwaitNetwork(result))
            {
                UpdateHeader();
                EnsureNetwork(ok =>
                {
                    if (!sessions.Contains(row) || login.Command != 0 || ok && current == row && StartConnection(row)) return;
                    login.Complete(result);
                    row.RefreshState();
                    UpdateHeader();
                });
                return;
            }
            login.Complete(result);
            if (open != null && login.Target.Tmux && result.Ok() &&
                result.Field("data").Number("view") is var actual && actual != 0 && actual != row.Id)
            {
                var prior = sessions.Find(s => s.Id == actual);
                if (origin == navigationEpoch && !offTerminal && current == row &&
                    prior?.Remote?.Reopens(login.Target, confirmed: true) == true)
                {
                    if (Switch(prior) && prior.Remote is { Stage: "disconnected", Command: 0 })
                        StartConnection(prior);
                }
                Remove(row, false);
                return;
            }
            if (!sessions.Contains(row))
            {
                // A rejected open may retire its provisional view before the error arrives.
                if (open != null && login.Attempt == 0 && result.Str("status") == "error")
                    Report("login", result.Str("code"), row, LoginError(login, false, titled: false));
                return;
            }
            if (open != null && !result.Ok() && login.Attempt == 0 && login.Target.Lookup == null)
            {
                // A failed snapshot may replace an earlier starting snapshot in the poll queue.
                string code = result.Str("code");
                DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, () =>
                {
                    if (host.Closing || login.Attempt != 0 || login.Command != 0) return;
                    if (sessions.Contains(row)) Remove(row, false);
                    Report("login", code, row, LoginError(login, false, titled: false));
                });
                return;
            }
            if (login is { Attempt: 0, Target.Lookup: not null } && !result.Ok() && current == row)
            {
                // Another default may have been chosen while this one was looked up.
                if (login.Error == "missing" && login.Target.Lookup == defaultId)
                {
                    // Keep one session open so that removing this one leaves the window alone.
                    Open(defaultGone: true);
                    if (current != row)
                    {
                        host.Send("close", row.Id, complete: _ => Remove(row, false));
                        return;
                    }
                }
            }
            row.RefreshState();
            UpdateHeader();
            if (row.CloseAfterLogin)
            {
                row.CloseAfterLogin = false;
                RequestClose(row);
            }
        }, out var id)) return false;
        row.Remote!.Begin(id);
        row.RefreshState();
        UpdateHeader();
        return true;
    }

    private bool CancelConnection(SessionRow row)
    {
        if (row.Remote is not { Command: not 0, Cancelling: false } login) return false;
        if (row == current && password != null) password.Password = "";
        if (!host.Cancel(login.Command)) return false;
        login.Cancel();
        row.RefreshState();
        UpdateHeader();
        return true;
    }

    private void ClearLogin()
    {
        if (password != null) password.Password = "";
        password = null;
        savePassword = null;
        paneFocus = null;
        closeComparison = null;
        LoginPane.Visibility = Visibility.Collapsed;
        LoginFields.Children.Clear();
        chooser = null;
        ChooseBody.Children.Clear();
        ChoosePane.Visibility = Visibility.Collapsed;
        // UpdateHeader shows what is left.
        notices.RemoveAll(n => n.Key is "session" or "control" && n.Row?.Remote != null);
    }

    private void ResetTerminalInput()
    {
        CloseFind(false);
        ++inputEpoch;
        remoteKeys.Clear();
        awaitingTextKey = true;
        high = default;
        if (menu.IsOpen) menu.Hide();
        if (button != 0) { CancelDrag(); Terminal.ReleasePointerCaptures(); }
        ClearPaste();
    }

    private void UpdateConnection()
    {
        // The settings page hides this workspace. Keep the same controls only
        // while their session and login question are still current.
        var row = browsing ? null : current;
        var login = row?.Remote;
        var stage = login?.ControlPending == true ? "controlLogin" : login?.Management != null ? "managing" : login?.Stage;
        var proof = login != null && login.FingerprintNotice.Number("attempt") == login.Attempt && login.Attempt != 0
            ? login.FingerprintNotice : row?.State ?? default;
        var nextPane = login == null ? default :
            (row, login.Attempt, login.ServerQuestion, stage!, login.ActiveQuestion, login.Command != 0,
                login.Cancelling, login.Error, row!.State.Str("failureDetail"), proof.Str("oldFingerprint"),
                proof.Str("newFingerprint"), proof.Flag("jump"),
                row.State.Str("moshWait"), login.ControlRequired, login.ControlChallenge, login.ControlIssue,
                dismissedControl == (row, navigationEpoch));
        string wait = login == null ? "" : Strings.MoshWait(row!.State.Str("moshWait"), row.State.Int("moshSeconds"));
        if (login is { Choosing: true } && proof.Str("oldFingerprint") == "" && pane.Control == login.ControlRequired &&
            pane.Challenge == login.ControlChallenge && pane.Issue == login.ControlIssue && pane.Row == row && pane.Attempt == login.Attempt && chooser != null)
        {
            pane = nextPane;
            UpdateChoices(chooser);
            return;
        }
        if (pane == nextPane)
        {
            if (wait.Length != 0 && login?.Stage == "ready") Notify(NoticeKind.Status, "session", wait, row);
            return;
        }
        bool sameQuestion = pane.Row == row && pane.Prompt != null && ReferenceEquals(pane.Prompt, login?.ActiveQuestion);
        if (sameQuestion) { pane = nextPane; return; }
        bool inputChanged = pane.Row != row || pane.Attempt != login?.Attempt ||
            pane.ServerQuestion != login?.ServerQuestion || pane.Stage != stage ||
            pane.Prompt != login?.ActiveQuestion || pane.Cancelling != login?.Cancelling;
        pane = nextPane;
        if (inputChanged)
        {
            ResetTerminalInput();
            SetFocus(false);
        }
        ClearLogin();
        Terminal.IsTabStop = Terminal.IsHitTestVisible = login == null || login.AcceptsInput;
        if (row == null || login == null) return;
        if (login.Cancelling) NotifySession(row, Strings.Cancelling);
        else if (login.ActiveQuestion is { } question) ShowQuestion(row, question);
        else if (login.Management is { } operation)
        {
            NotifySession(row, Strings.RemoteChange(operation.Create, operation.Name),
                (Strings.Cancel, () => { if (login.Management == operation) CancelConnection(row); }));
        }
        else if (login.ControlPending)
        {
            ulong command = login.Command;
            NotifySession(row, Strings.LoginStage("connecting"),
                (Strings.Cancel, () => { if (login.Command == command) CancelConnection(row); }));
        }
        else if (login.Command == 0 && login.ClearedFingerprint != login.Attempt &&
                 pane.OldKey.Length != 0 && pane.NewKey.Length != 0 && login.Stage != "disconnected")
            OfferFingerprintClear(row, login, Strings.HostError("changed"), null);
        else if (login.Choosing)
        {
            chooser = new RemoteChoices(this, row, true);
            ChooseBody.Children.Add(chooser.Body);
            ChoosePane.Visibility = Visibility.Visible;
            UpdateChoices(chooser);
        }
        else if (login.Stage == "disconnected")
        {
            // Trying again can't help. The host was deleted or leads elsewhere by now.
            bool stale = login.Target.Lookup == null && login.Error is "conflict" or "missing";
            string message = !stale ? LoginError(login, pane.Jump) :
                Strings.HostError((login.Target.Config ? "session.config." : "session.") + login.Error);
            bool cleared = !stale && (login.Error == "clearedPin" || login.Attempt != 0 && login.ClearedFingerprint == login.Attempt);
            if (cleared) message = Strings.KeyCleared;
            void Restart()
            {
                if (current == row && !row.Hidden && host.Phase == ClosePhase.Ready &&
                    login.Command == 0 && login.Stage == "disconnected") StartConnection(row);
            }
            if (!stale && !cleared && login.Command == 0 &&
                pane.OldKey.Length != 0 && pane.NewKey.Length != 0)
                OfferFingerprintClear(row, login, message, Restart);
            else if (!stale && login.Command == 0 && row.State.Str("alternative") is "ssh" or "shell")
            {
                ulong attempt = login.Attempt;
                string alternative = row.State.Str("alternative");
                NotifySession(row, message, (alternative == "shell" ? Strings.PlainShell : Strings.UseSsh, () =>
                {
                    if (current == row && login.Attempt == attempt && login.Command == 0 &&
                        login.Stage == "disconnected" && !row.Hidden && host.Phase == ClosePhase.Ready)
                        StartConnection(row, alternative: alternative);
                }), (Strings.Reconnect, Restart));
            }
            else if (login.Command == 0)
            {
                (string, Action) next = stale ? (Strings.Hosts, ShowHosts) :
                    (login.Target.Lookup == null ? Strings.Reconnect : Strings.Retry, Restart);
                if (!cleared && pane.Detail.Length != 0) NotifyDetails(row, message, pane.Detail, next);
                else NotifySession(row, message, next, (Strings.ClosePane, () => RequestClose(row)));
            }
            else NotifySession(row, message);
        }
        else if (login.Stage == "ready" && wait.Length != 0) Notify(NoticeKind.Status, "session", wait, row);
        else if (login.AwaitingNetwork) NotifySession(row, Strings.LoginStage(login.Stage));
        else if (login.Stage != "ready" && login.Command != 0)
        {
            ulong command = login.Command;
            NotifySession(row, Strings.LoginStage(login.Stage),
                (Strings.Cancel, () => { if (command == login.Command) CancelConnection(row); }));
        }
        if ((login.ControlChallenge || login.ControlRequired) && login.Command == 0 &&
            login.Stage is ("ready" or "selecting") && !pane.Dismissed)
        {
            ulong attempt = login.Attempt;
            string message = login.ControlChallenge ? Strings.ControlChallenge :
                (login.ControlIssue.Length == 0 ? "" : login.ControlIssue + "\n") + Strings.ControlLogin;
            (string, Action)[] actions = login.ControlChallenge ? [] : [(Strings.SignIn, () => LoginControl(row, attempt))];
            Notify(NoticeKind.Offer, "control", message, row, close: () =>
            {
                dismissedControl = (row, navigationEpoch);
                Withdraw("control");
            }, actions: actions);
        }
        if (inputChanged && !settings && !modal && !shellMenu.IsOpen && !RemoteMenuOpen && !sessions.Any(s => s.Editing || s.MenuOpen))
        {
            Root.UpdateLayout();
            FocusTerminal();
        }
    }

    private static StackPanel LoginSteps(int currentStep, int first, int end)
    {
        var progress = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8, HorizontalAlignment = HorizontalAlignment.Left };
        string[] labels = [Strings.Connect, Strings.Fingerprint, Strings.SignIn, Strings.ChooseRemote];
        for (int i = first; i < end; ++i)
        {
            progress.Children.Add(new FontIcon { Glyph = i < currentStep ? "\uE73E" : i == currentStep ? "\uECCB" : "\uECCA", FontSize = 13 });
            progress.Children.Add(new TextBlock { Text = labels[i], Style = StyleFor("Subtle") });
        }
        return progress;
    }

    private StackPanel LoginProgress(int currentStep, bool includeRemote)
    {
        // Wrap between steps so the indicator and its label always stay together.
        var first = LoginSteps(currentStep, 0, 2);
        var last = LoginSteps(currentStep, 2, includeRemote ? 4 : 3);
        var lines = new StackPanel { Orientation = Orientation.Horizontal, Spacing = first.Spacing };
        lines.Children.Add(first);
        lines.Children.Add(last);
        void Fit(object sender, SizeChangedEventArgs args)
        {
            double width = first.ActualWidth + lines.Spacing + last.ActualWidth;
            double available = Math.Min(LoginFields.MaxWidth, LoginPane.ActualWidth)
                - LoginFields.Padding.Left - LoginFields.Padding.Right;
            lines.Orientation = width > available ? Orientation.Vertical : Orientation.Horizontal;
        }
        first.SizeChanged += Fit;
        last.SizeChanged += Fit;
        lines.Loaded += (_, _) => LoginPane.SizeChanged += Fit;
        lines.Unloaded += (_, _) => LoginPane.SizeChanged -= Fit;
        return lines;
    }

    private void ShowQuestion(SessionRow row, LoginQuestion question)
    {
        // Preview binding changes the input epoch. Keep replies tied to this
        // instance of the form as well as the question checked by Answer.
        var actions = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
        void Reply(bool accept)
        {
            if (LoginFields.Children.Contains(actions)) Answer(row, question, accept);
        }
        LoginPane.Visibility = Visibility.Visible;
        if (row.Remote?.Management is { } operation)
            LoginFields.Children.Add(new TextBlock { Text = Strings.RemoteChange(operation.Create, operation.Name), TextWrapping = TextWrapping.Wrap });
        else LoginFields.Children.Add(LoginProgress(question.Trust ? 1 : 2, row.Remote?.Pending == true));
        LoginFields.Children.Add(new TextBlock
        {
            Text = question.Trust ? Strings.TrustHost : Strings.SignIn,
            FontSize = 16, FontWeight = FontWeights.SemiBold, Margin = new Thickness(0, 6, 0, 0)
        });
        string target = question.Trust ? KeyOwner(row.Remote!.Target, question.Jump) : question.Target;
        LoginFields.Children.Add(new TextBlock { Text = (question.Jump ? Strings.JumpHost + "  " : "") + target, TextWrapping = TextWrapping.Wrap });
        if (question.Trust)
        {
            LoginFields.Children.Add(new Border
            {
                Style = StyleFor("GroupStyle"), Padding = new Thickness(12, 8, 12, 8),
                Child = new TextBlock
                {
                    Text = question.Algorithm + "  " + question.Fingerprint, FontSize = 13,
                    FontFamily = new FontFamily("Consolas"), TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true
                }
            });
        }
        else
        {
            if (question.Again)
            {
                var refused = new TextBlock { Text = Strings.HostError("passwordRejected"), TextWrapping = TextWrapping.Wrap };
                AutomationProperties.SetLiveSetting(refused, AutomationLiveSetting.Assertive);
                LoginFields.Children.Add(refused);
            }
            string label = question.Passphrase ? Strings.Passphrase : Strings.Password;
            password = new PasswordBox { Header = label, PasswordRevealMode = PasswordRevealMode.Hidden };
            AutomationProperties.SetName(password, label);
            password.KeyDown += (_, e) =>
            {
                if (e.Key != VirtualKey.Enter) return;
                e.Handled = true;
                if (!e.KeyStatus.WasKeyDown) Reply(true);
            };
            LoginFields.Children.Add(password);
            if (!question.Passphrase)
                LoginFields.Children.Add(savePassword = new CheckBox
                {
                    Content = Strings.RememberPassword, IsChecked = row.Remote?.SavesAgain(question) == true
                });
        }
        var accept = new Button { Content = question.Trust ? Strings.Trust : Strings.SignIn };
        if (!question.Trust) accept.Style = StyleFor("AccentButtonStyle");
        var cancel = new Button { Content = Strings.Cancel };
        accept.Click += (_, _) => Reply(true);
        cancel.Click += (_, _) => Reply(false);
        actions.Children.Add(accept);
        actions.Children.Add(cancel);
        LoginFields.Children.Add(actions);
        // An Enter left over from the previous control must not approve a new host key.
        paneFocus = question.Trust ? cancel : password;
    }

    private void Answer(SessionRow row, LoginQuestion question, bool accept)
    {
        var login = row.Remote!;
        if (host.Closing || modal || offTerminal || current != row || bound != row.Id ||
            !ReferenceEquals(question, login.ActiveQuestion) || login.Cancelling || login.Command == 0) return;
        var management = login.Management;
        ulong command = login.Command;
        if (!accept && !question.Trust) { CancelConnection(row); return; }
        void Complete(JsonElement result)
        {
            if (result.Ok() || !Alive(row) || current != row || offTerminal || login.Command != command || login.Cancelling ||
                login.Management != management || login.ActiveQuestion != null) return;
            Report("answer", result.Str("code"), row);
        }
        bool sent;
        if (question.Trust)
            sent = host.Send("answer", row.Id, new()
            {
                ["attempt"] = question.Attempt, ["ask"] = question.Ask, ["accept"] = accept
            }, Complete);
        else
        {
            var field = password;
            if (field == null) return;
            bool save = savePassword?.IsChecked == true;
            login.Answered(question, save);
            try { sent = host.SendPassword(row.Id, question, field.Password.AsSpan(), save, Complete); }
            finally { field.Password = ""; }
        }
        if (sent)
        {
            if (management != null) management.Dismiss(question.Attempt, question.Ask);
            else login.Dismiss(question.Attempt, question.Ask);
        }
        UpdateHeader();
    }
}
