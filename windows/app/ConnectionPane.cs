// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using Microsoft.UI.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Windows.System;
using static MokeTerminal.MainWindow;

namespace MokeTerminal;

public sealed partial class PaneView
{
    internal bool CanType => attached && current?.Id == bound && current.Remote?.AcceptsInput != false;
    private Control? paneFocus;
    private PasswordBox? password;
    private CheckBox? savePassword;
    private (SessionRow? Row, ulong Attempt, ulong ServerQuestion, string Stage, LoginQuestion? Prompt,
        bool Pending, bool Cancelling, string Error, string Detail, string OldKey, string NewKey, bool Jump, string Wait, bool Control,
        bool Challenge, string Issue, bool Dismissed) pane;
    // Closing the offer to log in again lasts until the session is next brought to the front.
    private (SessionRow? Row, long Epoch) dismissedControl;

    private RemoteChoices? chooser;

    private void SetupLogin()
    {
        LoginPane.KeyDown += (_, e) =>
        {
            if (!window.OwnsKeyboard(this)) return;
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
            ChooseBody.MaxHeight = Math.Max(260, e.NewSize.Height - (narrowPane ? 26 : 50));
            ChooseBody.Width = Math.Min(480, Math.Max(1, e.NewSize.Width - (narrowPane ? 26 : 58)));
        };
    }

    internal void ClearPassword(SessionRow row)
    {
        if (row == current && password != null) password.Password = "";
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
    }

    private void UpdateConnection()
    {
        // The settings page hides this workspace. Keep the same controls only
        // while their session and login question are still current.
        var row = window.Browsing ? null : current;
        var login = row?.Remote;
        var stage = login?.ControlPending == true ? "controlLogin" : login?.Management != null ? "managing" : login?.Stage;
        var proof = row?.State ?? default;
        var nextPane = login == null ? default :
            (row, login.Attempt, login.ServerQuestion, stage!, login.ActiveQuestion, login.Command != 0,
                login.Cancelling, login.Error, row!.State.Str("failureDetail"), proof.Str("oldFingerprint"),
                proof.Str("newFingerprint"), proof.Flag("jump"),
                row.State.Str("moshWait"), login.ControlRequired, login.ControlChallenge, login.ControlIssue,
                dismissedControl == (row, window.NavigationEpoch));
        string wait = login == null ? "" : Strings.MoshWait(row!.State.Str("moshWait"), row.State.Int("moshSeconds"));
        if (login is { Choosing: true } && proof.Str("oldFingerprint") == "" && pane.Control == login.ControlRequired &&
            pane.Challenge == login.ControlChallenge && pane.Issue == login.ControlIssue && pane.Row == row && pane.Attempt == login.Attempt && chooser != null)
        {
            pane = nextPane;
            window.UpdateChoices(chooser);
            return;
        }
        if (pane == nextPane)
        {
            if (wait.Length != 0 && login?.Stage == "ready") window.Notify(NoticeKind.Status, "session", wait, row);
            return;
        }
        bool sameQuestion = pane.Row == row && pane.Prompt != null && ReferenceEquals(pane.Prompt, login?.ActiveQuestion);
        if (sameQuestion) { pane = nextPane; return; }
        bool inputChanged = pane.Row != row || pane.Attempt != login?.Attempt ||
            pane.ServerQuestion != login?.ServerQuestion || pane.Stage != stage ||
            pane.Prompt != login?.ActiveQuestion || pane.Cancelling != login?.Cancelling;
        window.ClearSessionNotices(pane.Row);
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
                (Strings.Cancel, () => { if (login.Management == operation) window.CancelConnection(row); }));
        }
        else if (login.ControlPending)
        {
            ulong command = login.Command;
            NotifySession(row, Strings.LoginStage("connecting"),
                (Strings.Cancel, () => { if (login.Command == command) window.CancelConnection(row); }));
        }
        else if (login.Command == 0 &&
                 pane.OldKey.Length != 0 && pane.NewKey.Length != 0 && login.Stage != "disconnected")
            OfferFingerprintClear(row, login, Strings.HostError("changed"), null);
        else if (login.Choosing)
        {
            chooser = new RemoteChoices(window, row, true);
            ChooseBody.Children.Add(chooser.Body);
            ChoosePane.Visibility = Visibility.Visible;
            window.UpdateChoices(chooser);
        }
        else if (login.Stage == "disconnected")
        {
            // Trying again can't help. The host was deleted or leads elsewhere by now.
            bool stale = login.Target.Lookup == null && login.Error is "conflict" or "missing";
            string message = !stale ? window.LoginError(login, pane.Jump) :
                Strings.HostError((login.Target.Config ? "session.config." : "session.") + login.Error);
            bool cleared = !stale && proof.Str("reason") == "clearedPin";
            if (cleared) message = Strings.KeyCleared;
            void Restart()
            {
                if (current == row && !row.Hidden && host.Phase == ClosePhase.Ready &&
                    login.Command == 0 && login.Stage == "disconnected") window.StartConnection(row);
            }
            ulong failedAttempt = login.Attempt;
            void Edit() => window.EditFailedHost(row, failedAttempt);
            bool editable = !stale && !cleared && !login.Target.Config &&
                login.Target.Lookup == null && proof.Str("phase") == "failed" && login.Error != "cancelled";
            if (login.Command == 0 && login.EditedHost != null)
                NotifySession(row, Strings.HostUpdated, (Strings.EditHost, Edit), (Strings.Reconnect, Restart));
            else if (!stale && !cleared && login.Command == 0 &&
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
                        window.StartConnection(row, alternative: alternative);
                }), (Strings.Reconnect, Restart));
            }
            else if (login.Command == 0)
            {
                (string, Action) next = stale ? (Strings.Hosts, window.ShowHosts) :
                    (login.Target.Lookup == null ? Strings.Reconnect : Strings.Retry, Restart);
                if (!cleared && pane.Detail.Length != 0)
                    NotifyDetails(row, message, pane.Detail, next, edit: editable ? Edit : null);
                else if (editable) NotifySession(row, message, (Strings.EditHost, Edit), next);
                else NotifySession(row, message, next, (Strings.ClosePane, () => window.RequestClose(row)));
            }
            else NotifySession(row, message);
        }
        else if (login.Stage == "ready" && wait.Length != 0) window.Notify(NoticeKind.Status, "session", wait, row);
        else if (login.AwaitingNetwork) NotifySession(row, Strings.LoginStage(login.Stage));
        else if (login.Stage != "ready" && login.Command != 0)
        {
            ulong command = login.Command;
            NotifySession(row, Strings.LoginStage(login.Stage),
                (Strings.Cancel, () => { if (command == login.Command) window.CancelConnection(row); }));
        }
        if ((login.ControlChallenge || login.ControlRequired) && login.Command == 0 &&
            login.Stage is ("ready" or "selecting") && !pane.Dismissed)
        {
            ulong attempt = login.Attempt;
            string message = login.ControlChallenge ? Strings.ControlChallenge :
                (login.ControlIssue.Length == 0 ? "" : login.ControlIssue + "\n") + Strings.ControlLogin;
            (string, Action)[] actions = login.ControlChallenge ? [] : [(Strings.SignIn, () => window.LoginControl(row, attempt))];
            window.Notify(NoticeKind.Offer, "control", message, row, close: () =>
            {
                dismissedControl = (row, window.NavigationEpoch);
                window.Withdraw("control", row);
            }, actions: actions);
        }
        if (inputChanged && !window.SettingsVisible && !modal && !window.ShellMenuOpen && !window.RemoteMenuOpen && !window.RowBusy)
        {
            UpdateLayout();
            FocusTerminal();
        }
    }

    internal static StackPanel LoginSteps(int currentStep, int first, int end)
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
            if (Splits) lines.Visibility = available < 198 ? Visibility.Collapsed : Visibility.Visible;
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
        string target = question.Trust ? window.KeyOwner(row.Remote!.Target, question.Jump) : question.Target;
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
            password = new PasswordBox { MinWidth = 0, Header = label, PasswordRevealMode = PasswordRevealMode.Hidden };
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
                    MinWidth = 0, Content = new TextBlock { Text = Strings.RememberPassword, TextWrapping = TextWrapping.Wrap }, IsChecked = row.Remote?.SavesAgain(question) == true
                });
        }
        var accept = new Button { Content = question.Trust ? Strings.Trust : Strings.SignIn };
        if (!question.Trust) accept.Style = StyleFor("AccentButtonStyle");
        var cancel = new Button { Content = Strings.Cancel };
        accept.Click += (_, _) => Reply(true);
        cancel.Click += (_, _) => Reply(false);
        actions.Children.Add(accept);
        actions.Children.Add(cancel);
        if (Splits)
        {
            void FitActions(object sender, SizeChangedEventArgs args) =>
                actions.Orientation = LoginPane.ActualWidth < 246 ? Orientation.Vertical : Orientation.Horizontal;
            actions.Loaded += (_, _) =>
            {
                actions.Orientation = LoginPane.ActualWidth < 246 ? Orientation.Vertical : Orientation.Horizontal;
                LoginPane.SizeChanged += FitActions;
            };
            actions.Unloaded += (_, _) => LoginPane.SizeChanged -= FitActions;
        }
        LoginFields.Children.Add(actions);
        // An Enter left over from the previous control must not approve a new host key.
        paneFocus = question.Trust ? cancel : password;
    }

    private void Answer(SessionRow row, LoginQuestion question, bool accept)
    {
        var login = row.Remote!;
        if (!window.OwnsKeyboard(this) || host.Closing || modal || offTerminal || current != row || bound != row.Id ||
            !ReferenceEquals(question, login.ActiveQuestion) || login.Cancelling || login.Command == 0) return;
        var management = login.Management;
        ulong command = login.Command;
        if (!accept && !question.Trust) { window.CancelConnection(row); return; }
        void Complete(JsonElement result)
        {
            if (result.Ok() || !window.Alive(row) || current != row || offTerminal || login.Command != command || login.Cancelling ||
                login.Management != management || login.ActiveQuestion != null) return;
            window.Report("answer", result.Str("code"), row);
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
        window.UpdateHeader();
    }
}
