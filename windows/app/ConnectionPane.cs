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
        bool Pending, bool Cancelling, string Error, string Detail, string OldKey, string NewKey, bool Jump, string Wait, bool Control, bool Challenge) pane;

    private string LoginError(Connection login, bool jump)
    {
        if (login.Target.RouteNetwork.Length != 0 && IsNetworkError(login.Error))
            return Strings.NetworkError(login.Error, NetworkName(login.Target.RouteNetwork));
        string message = Strings.HostError(login.Error);
        if (login.Target.Config || login.Target.Address == "" || login.Error is "" or "cancelled") return message;
        bool via = jump || login.Error is "jumpKeyMissing" or "jumpUnsupported" or "jumpChain" or "jumpCycle";
        string endpoint = login.Target.Destination(via);
        return (via && login.Target.Jump != null ? Strings.JumpHost + "  " : "") + endpoint + "\n" + message;
    }

    private bool StartConnection(SessionRow row, JsonObject? open = null, bool useSsh = false)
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
        var args = useSsh ? new JsonObject { ["useSsh"] = true, ["attempt"] = row.Remote!.Attempt } : open;
        if (!host.SendTracked(open == null ? "restart" : "open", row.Id, args, result =>
        {
            var login = row.Remote!;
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
                    ShowError("ssh", LoginError(login, false));
                return;
            }
            if (open != null && !result.Ok() && login.Attempt == 0 && login.Target.Lookup == null)
            {
                // A failed snapshot may replace an earlier starting snapshot in the poll queue.
                bool cancelled = result.Str("status") == "cancelled";
                DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, () =>
                {
                    if (host.Closing || login.Attempt != 0 || login.Command != 0) return;
                    if (sessions.Contains(row)) Remove(row, false);
                    if (!cancelled) ShowError("ssh", LoginError(login, false));
                });
                return;
            }
            if (login is { Attempt: 0, Target.Lookup: not null } && !result.Ok() && current == row)
            {
                if (login.Error == "missing")
                {
                    // Keep one session open so that removing this one leaves the window alone.
                    Open(defaultGone: true);
                    if (current != row)
                    {
                        host.Send("close", row.Id, complete: _ => Remove(row, false));
                        return;
                    }
                }
                // Only the resolved host says that it needs the built-in network.
                if (login.Error == "NOT_INITIALIZED" && !networkReady)
                    EnsureNetwork(ok =>
                    {
                        if (ok && current == row && login is { Attempt: 0, Command: 0 }) StartConnection(row);
                    });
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
        LoginPane.Visibility = Visibility.Collapsed;
        LoginFields.Children.Clear();
        chooser = null;
        ChooseBody.Children.Clear();
        ChoosePane.Visibility = Visibility.Collapsed;
        ConnectionBar.Children.Clear();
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
        var nextPane = login == null ? default :
            (row, login.Attempt, login.ServerQuestion, stage!, login.ActiveQuestion, login.Command != 0,
                login.Cancelling, login.Error, row!.State.Str("failureDetail"), row.State.Str("oldFingerprint"),
                row.State.Str("newFingerprint"), row.State.Flag("jump"),
                Strings.MoshWait(row.State.Str("moshWait"), row.State.Int("moshSeconds")), login.ControlRequired, login.ControlChallenge);
        if (login is { Choosing: true } && pane.Control == login.ControlRequired &&
            pane.Challenge == login.ControlChallenge && pane.Row == row && pane.Attempt == login.Attempt && chooser != null)
        {
            pane = nextPane;
            UpdateChoices(chooser);
            return;
        }
        if (pane == nextPane) return;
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
        if (login.Cancelling) ConnectionBar.Children.Add(Bar(Strings.Cancelling, false));
        else if (login.ActiveQuestion is { } question) ShowQuestion(row, question);
        else if (login.Management is { } operation)
        {
            ConnectionBar.Children.Add(Bar(Strings.RemoteChange(operation.Create, operation.Name), false,
                (Strings.Cancel, () => { if (login.Management == operation) CancelConnection(row); })));
        }
        else if (login.ControlPending)
        {
            ulong command = login.Command;
            ConnectionBar.Children.Add(Bar(Strings.LoginStage("connecting"), false,
                (Strings.Cancel, () => { if (login.Command == command) CancelConnection(row); })));
        }
        else if (login.Choosing)
        {
            chooser = new RemoteChoices(this, row, true);
            ChooseBody.Children.Add(chooser.Body);
            ChoosePane.Visibility = Visibility.Visible;
            UpdateChoices(chooser);
        }
        else if (login.Stage == "disconnected")
        {
            bool staleConfig = login.Target.Config && login.Target.Lookup == null && login.Error is "conflict" or "missing";
            string message = staleConfig ? Strings.ConfigChanged : LoginError(login, pane.Jump);
            bool cleared = login.Attempt != 0 && login.ClearedFingerprint == login.Attempt;
            if (cleared) message = Strings.KeyCleared;
            else if (login.Error == "changed")
            {
                if (pane.OldKey.Length != 0) message += $"\n{Strings.PreviousKey}  {pane.OldKey}";
                if (pane.NewKey.Length != 0) message += $"\n{Strings.NewKey}  {pane.NewKey}";
            }
            void Restart()
            {
                if (current == row && !row.Hidden && host.Phase == ClosePhase.Ready &&
                    login.Command == 0 && login.Stage == "disconnected") StartConnection(row);
            }
            if (!cleared && login.Command == 0 && login.Error == "changed" &&
                pane.OldKey.Length != 0 && pane.NewKey.Length != 0)
                OfferFingerprintClear(row, login, Restart);
            else if (login.Command == 0 && login.Error is "moshMissing" or "moshNoReply")
            {
                ulong attempt = login.Attempt;
                ConnectionBar.Children.Add(Bar(message, false, (Strings.UseSsh, () =>
                {
                    if (current == row && login.Attempt == attempt && login.Command == 0 &&
                        login.Stage == "disconnected" && !row.Hidden && host.Phase == ClosePhase.Ready)
                        StartConnection(row, useSsh: true);
                }), (Strings.Reconnect, Restart)));
            }
            else if (login.Command == 0)
            {
                ConnectionBar.Children.Add(Bar(message, false,
                    staleConfig ? (Strings.Hosts, ShowHosts) : (login.Target.Lookup == null ? Strings.Reconnect : Strings.Retry, Restart),
                    (Strings.ClosePane, () => RequestClose(row))));
            }
            else ConnectionBar.Children.Add(Bar(message, false));
            if (!cleared && login.Command == 0 && pane.Detail.Length != 0 && ConnectionBar.Children[0] is Grid failed)
                AddDetails(failed, pane.Detail);
        }
        else if (login.Stage == "ready" && pane.Wait.Length != 0)
            ConnectionBar.Children.Add(Bar(pane.Wait, false));
        else if (login.Stage != "ready" && login.Command != 0)
        {
            ulong command = login.Command;
            ConnectionBar.Children.Add(Bar(Strings.LoginStage(login.Stage), false,
                (Strings.Cancel, () => { if (command == login.Command) CancelConnection(row); })));
        }
        if (login.ControlChallenge && login.Command == 0 && login.Stage is ("ready" or "selecting"))
            ConnectionBar.Children.Add(Bar(Strings.ControlChallenge, false));
        else if (login.ControlRequired && login.Command == 0 && login.Stage is ("ready" or "selecting"))
        {
            ulong attempt = login.Attempt;
            ConnectionBar.Children.Add(Bar(Strings.ControlLogin, false, (Strings.SignIn, () => LoginControl(row, attempt))));
        }
        if (ConnectionBar.Children.Count > 0 && ConnectionBar.Children[0] is Grid bar && bar.Children.Count > 1)
            paneFocus = bar.Children[1] as Button;
        if (inputChanged && !settings && !modal && !shellMenu.IsOpen && !RemoteMenuOpen && !sessions.Any(s => s.Editing || s.MenuOpen))
        {
            Root.UpdateLayout();
            FocusTerminal();
        }
    }

    // The original error is there to look up or to pass on, so it can be selected.
    private static void AddDetails(Grid bar, string detail)
    {
        var text = new TextBlock { Text = detail, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true, MaxWidth = 420 };
        var details = new Button
        {
            Content = Strings.Details, MinWidth = 0, MinHeight = 26, Padding = new Thickness(8, 3, 8, 3),
            Flyout = new Flyout { Content = text }
        };
        Grid.SetColumn(details, bar.ColumnDefinitions.Count);
        bar.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        bar.Children.Add(details);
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
        LoginFields.Children.Add(new TextBlock { Text = (question.Jump ? Strings.JumpHost + "  " : "") + question.Target, TextWrapping = TextWrapping.Wrap });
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
                    Content = Strings.RememberPassword, IsChecked = question.Again && row.Remote?.SavePassword == true
                });
        }
        var accept = new Button { Content = question.Trust ? Strings.Trust : Strings.SignIn, Style = StyleFor("AccentButtonStyle") };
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
            if (result.Ok() || result.Str("code") == "stale" || !sessions.Contains(row) || row.Hidden ||
                current != row || offTerminal || login.Command != command || login.Cancelling ||
                login.Management != management || login.ActiveQuestion != null) return;
            ShowError("ssh", Strings.HostError(result.Str("code")));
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
            bool save = login.SavePassword = savePassword?.IsChecked == true;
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
