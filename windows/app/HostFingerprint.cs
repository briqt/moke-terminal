// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using Microsoft.UI.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private Action? closeComparison;
    // Why clearing failed, when another page had taken the place of the form.
    private (SessionRow Row, ulong Attempt, string Text)? clearIssue;

    // The strip only says that the key differs. Comparing and clearing takes
    // the pane, like the question about a new key.
    private void OfferFingerprintClear(SessionRow row, Connection login, string message, Action? restart)
    {
        var shown = pane;
        if (clearIssue is { } issue && issue.Row == row && issue.Attempt == shown.Attempt) message = issue.Text;
        string endpoint = KeyOwner(login.Target, shown.Jump);
        string hop = shown.Jump ? Strings.JumpHost : Strings.TargetHost;
        string target = $"{hop} {endpoint}";
        // The settings can cover the form, which then has to go on after them.
        bool Current() => pane == shown && current == row && !row.Hidden &&
            login.Command == 0 && host.Phase == ClosePhase.Ready;
        bool Active() => Current() && !offTerminal;

        void Offer() => NotifySession(row, message, (Strings.CompareKeys, () => Compare()),
            (Strings.ClosePane, () => { if (Active()) RequestClose(row); }));

        void Close()
        {
            LoginPane.Visibility = Visibility.Collapsed;
            LoginFields.Children.Clear();
            closeComparison = null;
            paneFocus = null;
            if (!Active()) return;
            Offer();
            FocusTerminal();
        }

        void Form(string title, string text, (string Name, string Key)[] keys, string note, string problem, params (string Label, Action Run)[] choices)
        {
            Withdraw("session");
            LoginFields.Children.Clear();
            void Add(FrameworkElement element) => LoginFields.Children.Add(element);
            Add(new TextBlock { Text = title, FontSize = 16, FontWeight = FontWeights.SemiBold, TextWrapping = TextWrapping.Wrap });
            Add(new TextBlock { Text = text, TextWrapping = TextWrapping.Wrap });
            var lines = new StackPanel { Spacing = 4 };
            foreach (var (name, key) in keys)
            {
                lines.Children.Add(new TextBlock { Text = name, Style = StyleFor("Subtle") });
                lines.Children.Add(new TextBlock
                {
                    Text = key, FontSize = 13, FontFamily = new FontFamily("Consolas"),
                    TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true
                });
            }
            Add(new Border { Style = StyleFor("GroupStyle"), Padding = new Thickness(12, 8, 12, 8), Child = lines });
            if (problem.Length != 0) Add(Announced(new TextBlock { Text = problem, TextWrapping = TextWrapping.Wrap }, AutomationLiveSetting.Assertive));
            if (note.Length != 0) Add(new TextBlock { Text = note, TextWrapping = TextWrapping.Wrap });
            var actions = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
            foreach (var (label, run) in choices)
            {
                var button = new Button { Content = label };
                button.Click += (_, _) => { if (Active()) run(); };
                actions.Children.Add(button);
            }
            Add(actions);
            LoginPane.Visibility = Visibility.Visible;
            Root.UpdateLayout();
            // The harmless choice comes first and takes the keyboard.
            paneFocus = (Button)actions.Children[0];
            if (!offTerminal) paneFocus.Focus(FocusState.Programmatic);
            UpdateStrip();
        }

        void Compare(string problem = "")
        {
            if (!Current()) return;
            closeComparison = Close;
            Form(Strings.CompareKeys, target,
                [(Strings.PreviousKey, shown.OldKey), (Strings.NewKey, shown.NewKey)],
                Strings.CheckKey, problem,
                restart == null ? [(Strings.Cancel, Close), (Strings.ClearSavedKey, Confirm)] :
                    [(Strings.Cancel, Close), (Strings.Reconnect, restart), (Strings.ClearSavedKey, Confirm)]);
        }

        void Confirm() => Form(Strings.ClearSavedKey, Strings.ClearKeyConfirm(shown.Jump ? target : endpoint), [(Strings.PreviousKey, shown.OldKey)], "", "",
            (Strings.Cancel, () => Compare()), (Strings.ClearKey, Clear));

        void Clear()
        {
            foreach (var button in ((StackPanel)LoginFields.Children[^1]).Children.OfType<Button>()) button.IsEnabled = false;
            void Complete(JsonElement result)
            {
                if (login.Attempt != shown.Attempt) return;
                if (result.Ok())
                {
                    login.ClearedFingerprint = shown.Attempt;
                    login.FingerprintNotice = default;
                }
                string problem = result.Ok() ? "" : result.Str("code") == "conflict" ? Strings.KeyRecordChanged : Strings.ClearKeyFailed;
                clearIssue = null;
                if (pane == shown && current == row)
                {
                    if (problem.Length != 0) { Compare(problem); return; }
                    pane = default;
                    UpdateConnection();
                }
                else if (problem.Length != 0) clearIssue = (row, shown.Attempt, problem);
            }
            if (!host.Send("clearFingerprint", row.Id, new()
                { ["attempt"] = shown.Attempt, ["jump"] = shown.Jump, ["saved"] = shown.OldKey }, Complete))
                Complete(default);
        }
        Offer();
    }
}
