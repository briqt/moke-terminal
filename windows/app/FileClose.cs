// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private FileDecision? fileDecision;
    private (ulong View, ulong Request)? filePermit;

    private void DecideClose(string note, bool guarded = false)
    {
        string button = disconnect != null ? Strings.Disconnect : Strings.Close;
        if (inspector == null || (closeTarget ?? current) is not { } source)
        {
            if (note.Length == 0) CommitClose(guarded);
            else AskClose(note, button);
            return;
        }
        fileDecision = new FileDecision(this, source.Id, closeTarget, note, button, guarded);
        fileDecision.Advance("start");
    }

    private ContentDialog? closeDialog;

    private void DismissCloseDialog()
    {
        var dialog = closeDialog;
        closeDialog = null;
        DismissDialog(dialog);
    }

    private async void AskClose(string detail, string button)
    {
        host.Phase = ClosePhase.Confirming;
        view.RefusePaste();
        view.SetFocus(false);
        var dialog = new WindowDialog
        {
            Title = disconnect != null ? Strings.ConfirmDisconnect :
                closeTarget == null ? Strings.ConfirmWindow : Strings.ConfirmSession,
            Content = new TextBlock { Text = detail, TextWrapping = TextWrapping.Wrap },
            PrimaryButtonText = button, CloseButtonText = Strings.Cancel,
            PrimaryButtonStyle = StyleFor("DestructiveButton"), DefaultButton = ContentDialogButton.Close
        };
        closeDialog = dialog;
        var result = await ShowDialog(dialog);
        if (result == null || dialog != closeDialog || host.Phase != ClosePhase.Confirming) return;
        closeDialog = null;
        if (result == ContentDialogResult.Primary) AcceptClose();
        else CancelClose();
    }

    private void AcceptClose()
    {
        if (host.Phase != ClosePhase.Confirming) return;
        if (fileDecision == null) { CommitClose(); return; }
        host.Phase = ClosePhase.Checking;
        fileDecision.Advance("accept");
    }

    private void ReopenFiles(ulong id, ulong request)
    {
        if (!host.Closing && request != 0)
            host.Send("files", id, new() { ["action"] = "reopen", ["request"] = request }, _ => { });
    }

    private void AbandonDecision()
    {
        var pending = fileDecision;
        fileDecision = null;
        pending?.Abandon();
        if (filePermit is { } permit) ReopenFiles(permit.View, permit.Request);
        filePermit = null;
    }

    // Only the common close decision can advance to the next phase. Each
    // timeout and reply competes for the same outstanding operation.
    private sealed class FileDecision(MainWindow window, ulong id, SessionRow? target, string note, string button, bool guarded)
    {
        private readonly ulong? attempt = target?.Remote?.Attempt;
        private long operation;
        private JsonNode state = new JsonObject
        {
            ["views"] = target != null ? new JsonArray(target.Id) :
                new JsonArray([.. window.sessions.Where(s => !s.Hidden).Select(s => (JsonNode)s.Id)]),
            ["tab"] = target != null, ["exit"] = target == null || window.sessions.Count(s => !s.Hidden) == 1,
            ["guarded"] = guarded, ["note"] = note, ["button"] = button, ["zh"] = Strings.Language == "zh"
        };

        private bool Valid => window.fileDecision == this && window.closeTarget == target &&
            !window.host.Closing && (target == null || window.Alive(target) && target.Remote?.Attempt == attempt);

        internal void Abandon()
        {
            ++operation;
            if (state["request"] is { } number) window.ReopenFiles(id, number.GetValue<ulong>());
        }

        internal void Advance(string action, JsonElement reply = default)
        {
            if (window.fileDecision != this) return;
            if (!Valid) { window.CancelClose(); return; }
            var query = new JsonObject
            {
                ["ask"] = "files", ["kind"] = "close", ["event"] = action,
                ["state"] = state, ["now"] = Environment.TickCount64
            };
            if (reply.ValueKind == JsonValueKind.Object) query["reply"] = JsonNode.Parse(reply.GetRawText());
            var effect = Native.Layout(query);
            if (effect.Field("state").ValueKind != JsonValueKind.Object) { window.CancelClose(); return; }
            state = JsonNode.Parse(effect.Field("state").GetRawText())!;
            long ticket = ++operation;
            switch (effect.Str("effect"))
            {
                case "send":
                    _ = Send(effect, ticket);
                    break;
                case "ask":
                    window.AskClose(effect.Str("detail"), effect.Str("button"));
                    break;
                case "close":
                    window.fileDecision = null;
                    if (effect.Number("request") != 0) window.filePermit = (id, effect.Number("request"));
                    window.CommitClose(effect.Flag("guarded"));
                    break;
                default:
                    window.CancelClose();
                    if (effect.Str("code") is { Length: > 0 } code)
                        window.Report("close", code, message: Native.Message(code, Strings.Language == "zh"));
                    break;
            }
        }

        private async Task Send(JsonElement effect, long ticket)
        {
            if (effect.Int("afterMs") > 0) await Task.Delay(effect.Int("afterMs"));
            if (ticket != operation || window.fileDecision != this) return;
            if (!Valid) { window.CancelClose(); return; }
            var command = JsonNode.Parse(effect.Field("command").GetRawText())!.AsObject();
            bool prepared = effect.Str("action") == "prepareClose";
            if (!window.host.Send("files", id, command, result =>
            {
                if (ticket == operation && window.fileDecision == this) Advance("reply", result);
                else if (prepared) window.ReopenFiles(id, result.Field("data").Number("request"));
            }))
            {
                Advance("timeout");
                return;
            }
            await Task.Delay(effect.Int("timeoutMs"));
            if (ticket == operation && window.fileDecision == this) Advance("timeout");
        }
    }
}
