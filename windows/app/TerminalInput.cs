// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Input;

namespace MokeTerminal;

public sealed partial class PaneView
{
    private bool focus;
    private nint lastInput;
    private long inputEpoch;
    private readonly PaneKeyboard keyboard = new();

    internal bool HasFocus => focus;

    internal bool BeforeKey(Native.Key key, bool down)
    {
        if (down) CancelDrop();
        if (key.Vk is 17 or 162 or 163) LinkModifier(down);
        return keyboard.ConsumePaste(key.Vk, down, (key.Flags & (1u << 30)) != 0);
    }

    internal bool HandleKey(Native.Key key, bool down, uint mods)
    {
        if (!window.OwnsKeyboard(this) || window.SidebarOpen || !focus || !active || !CanType || offTerminal || window.ShellMenuOpen || menu.IsOpen) return false;
        if (pendingPaste is { } prompt && down && !(key.Vk == 115 && mods == 16))
        {
            int allowed = Native.moke_shortcut(host.Handle, key);
            if (allowed == Native.Pass) return false;
            if (!host.Check(allowed)) return true;
            keyboard.ClaimPaste(key.Vk);
            if ((key.Flags & (1u << 30)) == 0)
            {
                if (key.Vk == 13 && mods == 0) FinishPaste(prompt, true);
                else if ((key.Vk == 27 && mods == 0) || (key.Vk == 67 && mods == 8)) FinishPaste(prompt, false);
            }
            return true;
        }
        if (current?.Remote != null && !keyboard.AcceptRemote(key.Vk, down, (key.Flags & (1u << 30)) != 0)) return true;
        int status = Native.moke_key(host.Handle, bound, key);
        if (status == Native.Pass)
        {
            // XAML may deliver a character after its original question has gone away.
            if (down) keyboard.BeginText();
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
        if (!window.OwnsKeyboard(this) || host.Closing || (on && (window.SidebarOpen || offTerminal || modal || !CanType))) return;
        var input = Native.GetFocus();
        if (on && input == 0 && Native.IsChild(hwnd, lastInput) != 0) input = lastInput;
        if (on && (input == 0 || (input != hwnd && Native.IsChild(hwnd, input) == 0))) return;
        if (on == focus && (!on || input == lastInput)) return;
        int status = Native.moke_focus(host.Handle, bound, on ? input : 0);
        if (status == Native.Busy)
        {
            long epoch = inputEpoch;
            DispatcherQueue.TryEnqueue(() =>
            {
                if (epoch == inputEpoch && window.OwnsKeyboard(this)) SetFocus(active && Terminal.FocusState != FocusState.Unfocused);
            });
            return;
        }
        if (!host.Check(status)) return;
        if (on)
        {
            lastInput = input;
            keyboard.ResetCharacter();
        }
        else keyboard.Leave(current?.Remote != null);
        focus = on;
        if (on && active) dropFocus?.TrySetResult(true);
    }

    private void GotTerminal(object sender, RoutedEventArgs args)
    {
        // Pointer presses and keyboard traversal select the pane synchronously.
        // A queued GotFocus for an earlier control must never select it again.
        if (active && Terminal.FocusState != FocusState.Unfocused) SetFocus(true);
    }
    private void LostTerminal(object sender, RoutedEventArgs args)
    {
        if (Terminal.FocusState == FocusState.Unfocused) SetFocus(false);
    }

    private void Character(UIElement sender, CharacterReceivedRoutedEventArgs e)
    {
        if (!window.OwnsKeyboard(this) || !focus || host.Closing || !CanType || !active || modal || offTerminal) return;
        if (pendingPaste != null || keyboard.AwaitingTextKey) { e.Handled = true; return; }
        CancelDrop();
        var value = keyboard.Character(e.Character);
        if (value.Length == 0) return;
        host.Text(bound, value);
        e.Handled = true;
    }

    internal void ResetTerminalInput()
    {
        CloseFind(false);
        ++inputEpoch;
        keyboard.Leave(remote: true);
        if (menu.IsOpen) menu.Hide();
        if (button != 0) { CancelDrag(); Terminal.ReleasePointerCaptures(); }
        ClearPaste();
    }
}
