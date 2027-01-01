// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Input;

namespace MokeTerminal;

public sealed partial class PaneView
{
    private bool focus;
    private nint lastInput;
    private char high;
    private long inputEpoch;
    private bool awaitingTextKey;
    private readonly HashSet<uint> remoteKeys = [];

    internal bool HasFocus => focus;

    internal bool BeforeKey(Native.Key key, bool down)
    {
        if (down) CancelDrop();
        if (key.Vk is 17 or 162 or 163) LinkModifier(down);
        if (pasteKeys.Contains(key.Vk))
        {
            if (!down || (key.Flags & (1u << 30)) != 0)
            {
                if (!down) pasteKeys.Remove(key.Vk);
                return true;
            }
            pasteKeys.Remove(key.Vk);
        }
        return false;
    }

    internal bool HandleKey(Native.Key key, bool down, uint mods)
    {
        if (window.SidebarOpen || !focus || !active || !CanType || offTerminal || window.ShellMenuOpen || menu.IsOpen) return false;
        if (pendingPaste is { } prompt && down && !(key.Vk == 115 && mods == 16))
        {
            int allowed = Native.moke_shortcut(host.Handle, key);
            if (allowed == Native.Pass) return false;
            if (!host.Check(allowed)) return true;
            pasteKeys.Add(key.Vk);
            if ((key.Flags & (1u << 30)) == 0)
            {
                if (key.Vk == 13 && mods == 0) FinishPaste(prompt, true);
                else if ((key.Vk == 27 && mods == 0) || (key.Vk == 67 && mods == 8)) FinishPaste(prompt, false);
            }
            return true;
        }
        if (current?.Remote != null)
        {
            // Don't send an orphaned release or auto-repeat after an input boundary.
            if (!down && !remoteKeys.Remove(key.Vk)) return true;
            if (down && (key.Flags & (1u << 30)) != 0 && !remoteKeys.Contains(key.Vk)) return true;
            if (down) remoteKeys.Add(key.Vk);
        }
        int status = Native.moke_key(host.Handle, bound, key);
        if (status == Native.Pass)
        {
            // XAML may deliver a character after its original question has gone away.
            if (down) awaitingTextKey = false;
            return false;
        }
        host.Check(status);
        return true;
    }

    internal void RestoreFocus()
    {
        if (active && CanType && !modal && !offTerminal && Terminal.FocusState != FocusState.Unfocused) SetFocus(true);
    }

    internal void SetFocus(bool on)
    {
        if (!on) CancelDrop();
        if (!attached || host.Closing || (on && (window.SidebarOpen || offTerminal || modal || !CanType))) return;
        var input = Native.GetFocus();
        if (on && input == 0 && Native.IsChild(hwnd, lastInput) != 0) input = lastInput;
        if (on && (input == 0 || (input != hwnd && Native.IsChild(hwnd, input) == 0))) return;
        if (on == focus && (!on || input == lastInput)) return;
        int status = Native.moke_focus(host.Handle, bound, on ? input : 0);
        if (status == Native.Busy)
        {
            DispatcherQueue.TryEnqueue(() => SetFocus(active && Terminal.FocusState != FocusState.Unfocused));
            return;
        }
        if (!host.Check(status)) return;
        if (on) lastInput = input;
        else
        {
            remoteKeys.Clear();
            if (current?.Remote != null) awaitingTextKey = true;
        }
        focus = on;
        if (on && active) dropFocus?.TrySetResult(true);
        high = default;
    }
    private void GotTerminal(object sender, RoutedEventArgs args)
    {
        if (active) SetFocus(true);
    }
    private void LostTerminal(object sender, RoutedEventArgs args) => SetFocus(false);

    private void Character(UIElement sender, CharacterReceivedRoutedEventArgs e)
    {
        if (!focus || host.Closing || !CanType || !active || modal || offTerminal) return;
        if (pendingPaste != null || awaitingTextKey) { e.Handled = true; return; }
        CancelDrop();
        char c = e.Character;
        if (char.IsControl(c)) return;
        if (char.IsHighSurrogate(c)) { high = c; return; }
        var value = char.IsLowSurrogate(c) ? high == 0 ? "" : new string([high, c]) : c.ToString();
        high = default;
        if (value.Length != 0) host.Text(bound, value);
        e.Handled = true;
    }
    internal void ResetTerminalInput()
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
}
