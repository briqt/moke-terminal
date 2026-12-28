// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

namespace MokeTerminal;

internal sealed class WindowShortcuts
{
    private readonly HashSet<uint> held = [];

    // Alt+Left, F6, Browser Back and the two close shortcuts.
    // Escape bubbles through the focused control first.
    internal static bool SettingsBack(uint vk, uint mods) =>
        (mods, vk) is (16, 37) or (0, 117 or 166) or (8 or 12, 0x57);

    internal static bool CanRepeat(uint vk) => vk is 9 or 187 or 189 or 107 or 109;

    internal void Claim(uint vk) => held.Add(vk);

    // A shortcut can change focus, page and modifiers before key-up.
    internal bool ConsumeRemainder(uint vk, bool down, bool repeat)
    {
        if (!down) return held.Remove(vk);
        if (!repeat) held.Remove(vk);
        return repeat && !CanRepeat(vk) && held.Contains(vk);
    }
}
