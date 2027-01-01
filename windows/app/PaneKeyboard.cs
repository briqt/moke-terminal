// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

namespace MokeTerminal;

// A key, its character messages and its release can straddle a focus change.
// A paste decision owns its release even after the prompt disappears.
internal sealed class PaneKeyboard
{
    private readonly HashSet<uint> pasteKeys = [];
    private readonly HashSet<uint> remoteKeys = [];
    private bool awaitingTextKey;
    private char high;

    internal void ClaimPaste(uint vk) => pasteKeys.Add(vk);

    internal bool ConsumePaste(uint vk, bool down, bool repeat)
    {
        if (down && repeat) return pasteKeys.Contains(vk);
        return pasteKeys.Remove(vk) && !down;
    }

    internal bool AcceptRemote(uint vk, bool down, bool repeat)
    {
        if (!down) return remoteKeys.Remove(vk);
        if (repeat) return remoteKeys.Contains(vk);
        remoteKeys.Add(vk);
        return true;
    }

    internal void Leave(bool remote)
    {
        remoteKeys.Clear();
        if (remote) awaitingTextKey = true;
        high = default;
    }

    internal void ResetCharacter() => high = default;
    internal void BeginText() => awaitingTextKey = false;
    internal bool AwaitingTextKey => awaitingTextKey;

    internal string Character(char c)
    {
        if (awaitingTextKey || char.IsControl(c)) return "";
        if (char.IsHighSurrogate(c)) { high = c; return ""; }
        var text = char.IsLowSurrogate(c) ? high == 0 ? "" : new string([high, c]) : c.ToString();
        high = default;
        return text;
    }
}
