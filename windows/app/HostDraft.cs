// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Runtime.InteropServices;
using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Xaml.Controls;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private Func<RemoteHost?, bool, JsonElement>? reviewHost;
    private ContentDialog? discardHost;

    private static JsonObject? HostValues(RemoteHost? h) => h == null ? null : new()
    {
        ["name"] = h.Name, ["group"] = h.Group, ["address"] = h.Address, ["user"] = h.User,
        ["protocol"] = h.Protocol, ["port"] = h.Port, ["auth"] = h.Auth, ["keyId"] = h.KeyId,
        ["jumpHostId"] = h.JumpId, ["networkId"] = h.NetworkId, ["passwordSaved"] = h.PasswordSaved,
        ["tmux"] = h.Tmux, ["telnetCharset"] = h.Charset, ["telnetBackspace"] = h.Backspace,
        ["startupCommand"] = h.Startup, ["forwardPorts"] = h.Forwards, ["loginCommand"] = h.Login,
        ["jump"] = h.Jump is { } via ? new JsonObject {
            ["address"] = via.Address, ["user"] = via.User, ["port"] = via.Port, ["networkId"] = via.NetworkId
        } : null
    };

    private static JsonObject? JumpValues(RemoteHost? h) => h == null ? null : new()
    {
        ["user"] = h.User, ["address"] = h.Address, ["port"] = h.Port,
        ["networkId"] = h.NetworkId, ["protocol"] = h.Protocol, ["jumpHostId"] = h.JumpId
    };

    private unsafe JsonElement ReviewHost(RemoteHost? original, JsonObject draft, RemoteHost? latest, bool cancel, string? keyName)
    {
        var saved = HostValues(latest);
        if (saved != null && keyName != null) saved["keyName"] = keyName;
        if (saved != null && latest != null && networkEntries.TryGetValue(latest.NetworkId, out var network))
            saved["networkName"] = network.Str("name");
        var args = new JsonObject { ["base"] = HostValues(original), ["draft"] = draft,
            ["latest"] = saved, ["cancel"] = cancel, ["chinese"] = Strings.Language == "zh" };
        byte[] data = System.Text.Encoding.UTF8.GetBytes(args.ToJsonString());
        fixed (byte* bytes = data)
        {
            nint result = Native.moke_host_edit(bytes, (nuint)data.Length);
            if (result == 0) return default;
            try
            {
                using var document = JsonDocument.Parse(Marshal.PtrToStringUTF8(result)!);
                return document.RootElement.Clone();
            }
            finally { Native.moke_host_edit_release(result); }
        }
    }

    // Identity, saved password status and revision always belong to the latest record.
    private static RemoteHost DraftFields(RemoteHost? original, JsonElement values) =>
        (original ?? new RemoteHost("", "", "", "", "", 22, "", 0)) with
        {
            Name = values.Str("name"), Group = values.Str("group"), Address = values.Str("address"),
            User = values.Str("user"), Protocol = values.Str("protocol"), KeyId = values.Str("keyId"),
            Auth = values.Str("auth"), JumpId = values.Str("jumpHostId"), NetworkId = values.Str("networkId"),
            Tmux = values.Flag("tmux"), Startup = values.Str("startupCommand"), Login = values.Str("loginCommand"),
            Forwards = values.Str("forwardPorts"), Charset = values.Str("telnetCharset"), Backspace = values.Str("telnetBackspace")
        };

    private void LeaveHost(bool cancel)
    {
        if (reviewHost == null) ShowList();
        else DeferHostLeave(() => { }, cancel);
    }

    private bool DeferHostLeave(Action resume, bool cancel = false)
    {
        if (ShowsBackups && DeferBackupLeave(resume)) return true;
        if (reviewHost == null || !browsing) return false;
        if (hostWrite || discardHost != null) return true;
        var decision = reviewHost(null, cancel);
        if (!cancel && (decision.ValueKind != JsonValueKind.Object || decision.Flag("ask")))
        {
            ConfirmDiscard(resume);
            return true;
        }
        ShowList();
        return false;
    }

    private async void ConfirmDiscard(Action resume)
    {
        var page = editPage;
        var dialog = discardHost = new ContentDialog
        {
            XamlRoot = Root.XamlRoot, RequestedTheme = Root.ActualTheme, Title = Strings.DiscardHost,
            CloseButtonText = Strings.KeepEditing, PrimaryButtonText = Strings.DiscardChanges,
            DefaultButton = ContentDialogButton.Close
        };
        ContentDialogResult result;
        try { result = await dialog.ShowAsync(); }
        catch (Exception e) { Native.OutputDebugString($"Discard changes {e.HResult}\n"); return; }
        finally { discardHost = null; }
        if (result != ContentDialogResult.Primary || editPage != page || !browsing || host.Closing || hostWrite) return;
        ShowList();
        resume();
    }
}
