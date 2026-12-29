// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private void OfferFingerprintClear(SessionRow row, Connection login, Action restart)
    {
        var shown = pane;
        string endpoint = login.Target.Destination(shown.Jump);
        string hop = shown.Jump ? Strings.JumpHost : Strings.TargetHost;
        string target = $"{hop}  {endpoint}";
        bool Active() => pane == shown && current == row && !row.Hidden && !offTerminal &&
            login.Stage == "disconnected" && login.Command == 0 && host.Phase == ClosePhase.Ready;

        void Offer()
        {
            ConnectionBar.Children.Clear();
            ConnectionBar.Children.Add(Bar(Strings.ChangedKey(target) +
                $"\n{Strings.PreviousKey}  {shown.OldKey}\n{Strings.NewKey}  {shown.NewKey}", false,
                (Strings.Reconnect, restart), (Strings.ClosePane, () => { if (Active()) RequestClose(row); })));
            ConnectionBar.Children.Add(Bar(Strings.CheckKey, false, (Strings.ClearSavedKey, Confirm)));
        }

        void Confirm()
        {
            if (!Active()) return;
            ConnectionBar.Children.Clear();
            var bar = Bar(Strings.ClearKeyConfirm(target) + "\n" + shown.OldKey, false,
                (Strings.Cancel, Offer), (Strings.ClearKey, Clear));
            ConnectionBar.Children.Add(bar);
            paneFocus = (Button)bar.Children[1];
            paneFocus.Focus(FocusState.Programmatic);
        }

        void Clear()
        {
            if (!Active()) return;
            var bar = (Grid)ConnectionBar.Children[0];
            foreach (var button in bar.Children.OfType<Button>()) button.IsEnabled = false;
            void Complete(JsonElement result)
            {
                if (result.Ok()) login.ClearedFingerprint = shown.Attempt;
                if (pane != shown || current != row || login.Attempt != shown.Attempt) return;
                if (result.Ok())
                {
                    pane = default;
                    UpdateConnection();
                }
                else
                {
                    Offer();
                    ConnectionBar.Children.Add(Bar(result.Str("code") == "conflict"
                        ? Strings.KeyRecordChanged : Strings.ClearKeyFailed, false));
                }
            }
            if (!host.Send("clearFingerprint", row.Id, new()
                { ["attempt"] = shown.Attempt, ["jump"] = shown.Jump, ["saved"] = shown.OldKey }, Complete))
                Complete(default);
        }
        Offer();
    }
}
