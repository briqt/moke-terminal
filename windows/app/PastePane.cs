// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using static MokeTerminal.MainWindow;

namespace MokeTerminal;

public sealed partial class PaneView
{
    private sealed record PastePrompt(ulong View, ulong Token, ulong Attempt, ulong Sample, long Epoch, int Top, bool Upload = false);
    private PastePrompt? pendingPaste;

    private bool CurrentPaste(PastePrompt prompt) =>
        !offTerminal && !modal && !host.Closing && window.OwnsKeyboard(this) && CanType &&
        prompt.Epoch == inputEpoch && prompt.View == bound &&
        (current?.Remote is { } remote
            ? remote.Stage == "ready" && remote.Attempt == prompt.Attempt && remote.PaneSample == prompt.Sample
            : prompt.Attempt == 0);

    private void PasteEvent(ulong view, JsonElement value)
    {
        ulong token = value.Number("token");
        if (token == 0) return;
        if (value.Flag("closed"))
        {
            if (pendingPaste?.View == view && pendingPaste.Token == token) ClearPaste();
            return;
        }
        var prompt = new PastePrompt(view, token, value.Number("attempt"), value.Number("paneSample"), inputEpoch, value.Int("top"));
        int lines = value.Int("lines");
        var first = value.Field("first");
        if (!CurrentPaste(prompt) || lines < 1 || first.ValueKind != JsonValueKind.Array ||
            first.GetArrayLength() != Math.Min(lines, 3))
        {
            ReplyPaste(prompt, false);
            return;
        }

        ClearPaste();
        pendingPaste = prompt;
        PasteTitle.Text = Strings.PasteLines(lines);
        PasteNote.Text = Strings.PasteWarning;
        foreach (var line in first.EnumerateArray())
            PastePreview.Children.Add(new TextBlock
            {
                Text = line.GetString() ?? "", FontFamily = new FontFamily("Consolas"),
                FontSize = 12, MinHeight = 17, TextTrimming = TextTrimming.CharacterEllipsis
            });
        int more = lines - first.GetArrayLength();
        if (more > 0) PreviewMore(Strings.PasteMore(more));
        ShowPaste(prompt, Strings.Paste);
    }

    private void PreviewMore(string text) => PastePreview.Children.Add(new TextBlock
    {
        Text = text, Style = StyleFor("Subtle"), MinHeight = 17
    });

    private void ShowPaste(PastePrompt prompt, string action)
    {
        // Keep the keyboard and text services on the original terminal.
        // Each button captures the prompt it was created for.
        Button Choice(string label, bool accept)
        {
            var button = new Button
            {
                Content = label, AllowFocusOnInteraction = false, IsTabStop = false,
                MinWidth = 52, Padding = new Thickness(12, 4, 12, 4)
            };
            if (accept) button.Style = StyleFor("AccentButtonStyle");
            AutomationProperties.SetHelpText(button, PasteTitle.Text + " " + PasteNote.Text);
            button.Click += (_, _) => FinishPaste(prompt, accept);
            return button;
        }
        PasteButtons.Children.Add(Choice(action, true));
        PasteButtons.Children.Add(Choice(Strings.Cancel, false));
        PositionPaste();
        PastePane.Visibility = Visibility.Visible;
    }

    private void PositionPaste()
    {
        if (pendingPaste is not { } prompt) return;
        PasteButtons.Orientation = Panel.ActualWidth < 220 ? Orientation.Vertical : Orientation.Horizontal;
        PasteCard.Width = Math.Clamp(Panel.ActualWidth - 28, 1, 560);
        double top = Math.Clamp(prompt.Top, 10, Math.Max(10, Panel.ActualHeight - (prompt.Upload ? 241 : 224)));
        PasteCard.Margin = new Thickness(14, top, 14, 10);
    }

    private void FinishPaste(PastePrompt prompt, bool accept)
    {
        if (!ReferenceEquals(pendingPaste, prompt)) return;
        if (accept && (!active || !focus || window.SidebarOpen || window.RemoteMenuOpen || menu.IsOpen ||
            window.ShellMenuOpen || Native.IsIconic(hwnd) != 0)) return;
        if (!ReplyPaste(prompt, accept && CurrentPaste(prompt))) return;
        pendingPaste = null;
        HidePaste();
    }

    private bool ReplyPaste(PastePrompt prompt, bool accept) => prompt.Upload
        ? window.DecideUpload(prompt.View, prompt.Token, accept ? "confirm" : "close")
        : host.Send("pasteDecision", prompt.View, new() { ["token"] = prompt.Token, ["accept"] = accept },
            result => window.Report("paste", result.Str("code"), attached: accept && CurrentPaste(prompt) && pendingPaste == null));

    // What is typed once the keyboard is back is new input. A paste from before
    // that has not asked yet no longer does.
    internal void RefusePaste()
    {
        if (attached) host.Send("pasteDecision", bound, new() { ["token"] = 0, ["accept"] = false });
    }

    private void ClearPaste()
    {
        if (pendingPaste is not { } prompt) return;
        pendingPaste = null;
        HidePaste();
        // The terminal withdraws its text by itself. Files wait for an answer.
        if (prompt.Upload) window.DecideUpload(prompt.View, prompt.Token, "close");
    }

    private void HidePaste()
    {
        PastePane.Visibility = Visibility.Collapsed;
        PastePreview.Children.Clear();
        PasteButtons.Children.Clear();
    }
}
