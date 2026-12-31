// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

namespace MokeTerminal;

internal enum WindowKey
{
    None, ChangeFocus, TerminalMenu, NextSession, PreviousSession, NextAttention, Session, NewSession, Shell,
    CloseSession, Hosts, Sidebar, Find, CloseFind, Settings, LargerFont, SmallerFont, ResetFont
}

internal sealed class WindowShortcuts
{
    private readonly HashSet<uint> held = [];

    // The only keys the window takes. A focused terminal passes every other key to its program.
    // Modifiers are 4 for Shift, 8 for Ctrl and 16 for Alt.
    internal static WindowKey For(uint vk, uint mods, bool terminal, bool finding) => (mods, vk) switch
    {
        (0, 117) when !terminal => WindowKey.ChangeFocus,
        (8, 117) => WindowKey.ChangeFocus,
        (0, 93) when terminal => WindowKey.TerminalMenu,
        (8, 9) => WindowKey.NextSession,
        (12, 9) => WindowKey.PreviousSession,
        (12, 'J') => WindowKey.NextAttention,
        (24, >= '1' and <= '9') => WindowKey.Session,
        (12, 'T') => WindowKey.NewSession,
        (12, >= '1' and <= '9') => WindowKey.Shell,
        (12, 'W') => WindowKey.CloseSession,
        (12, 'H') => WindowKey.Hosts,
        (12, 'B') => WindowKey.Sidebar,
        (12, 'F') => WindowKey.Find,
        (0, 27) when terminal && finding => WindowKey.CloseFind,
        (8, 188) => WindowKey.Settings,
        (8 or 12, 187 or 107) => WindowKey.LargerFont,
        (8, 189 or 109) => WindowKey.SmallerFont,
        (8, '0' or 96) => WindowKey.ResetFont,
        _ => WindowKey.None
    };

    // Alt+Left, F6, Browser Back and the two close shortcuts.
    // Escape bubbles through the focused control first.
    internal static bool SettingsBack(uint vk, uint mods) =>
        (mods, vk) is (16, 37) or (0 or 8, 117) or (0, 166) or (8 or 12, 0x57);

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
