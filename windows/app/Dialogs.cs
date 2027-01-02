// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;

namespace MokeTerminal;

// The popup may still be attaching when Opened fires. Bind the automation
// IDs to the template parts themselves, including after a theme change.
internal sealed partial class WindowDialog : ContentDialog
{
    internal Button? CancelButton { get; private set; }

    protected override void OnApplyTemplate()
    {
        base.OnApplyTemplate();
        if (GetTemplateChild("PrimaryButton") is Button confirm)
            AutomationProperties.SetAutomationId(confirm, "Confirm");
        CancelButton = GetTemplateChild("CloseButton") as Button;
        if (CancelButton != null) AutomationProperties.SetAutomationId(CancelButton, "Cancel");
    }
}

public sealed partial class MainWindow
{
    private readonly HashSet<ContentDialog> dialogs = [];
    private Task dialogTail = Task.CompletedTask;
    private WindowDialog? activeDialog, titleDialog;
    private TaskCompletionSource<bool>? retryDialog;

    // Hide starts an animation. Only completion of ShowAsync releases the
    // window for the next dialog. A withdrawn request has no user answer.
    internal void DismissDialog(ContentDialog? dialog)
    {
        if (dialog == null || !dialogs.Remove(dialog) || activeDialog != dialog) return;
        if (retryDialog != null) retryDialog.TrySetResult(false);
        else dialog.Hide();
    }

    internal async Task<ContentDialogResult?> ShowDialog(WindowDialog dialog, Func<Control>? initial = null)
    {
        // Let WinUI give the content its initial focus, then apply the
        // requested target once. Further navigation belongs to the user.
        void FirstFocus(object sender, RoutedEventArgs args)
        {
            dialog.GotFocus -= FirstFocus;
            DispatcherQueue.TryEnqueue(() =>
            {
                if (host.Closing || activeDialog != dialog || !dialogs.Contains(dialog)) return;
                if (initial?.Invoke() is { } target)
                {
                    target.Focus(FocusState.Programmatic);
                    if (target is TextBox field) field.SelectAll();
                }
                else if (dialog.DefaultButton == ContentDialogButton.Close)
                    dialog.CancelButton?.Focus(FocusState.Keyboard);
            });
        }

        var previous = dialogTail;
        var finished = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        dialogTail = finished.Task;
        dialogs.Add(dialog);
        await previous;
        try
        {
            while (!host.Closing && dialogs.Contains(dialog))
            {
                activeDialog = dialog;
                try
                {
                    dialog.XamlRoot = Root.XamlRoot;
                    dialog.RequestedTheme = Root.ActualTheme;
                    dialog.GotFocus += FirstFocus;
                    var result = await dialog.ShowAsync();
                    return !host.Closing && dialogs.Contains(dialog) ? result : null;
                }
                catch (Exception e)
                {
                    Native.OutputDebugString($"Show dialog {e.HResult}\n");
                }
                finally { dialog.GotFocus -= FirstFocus; }
                if (host.Closing || !dialogs.Contains(dialog)) break;
                // Keep the request pending until the user explicitly retries
                // or declines. A display failure must not answer a transfer.
                var retry = retryDialog = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
                Notify(NoticeKind.Failure, "dialog", Strings.DialogFailed, actions:
                    [(Strings.Retry, () => retry.TrySetResult(true)), (Strings.Cancel, () => retry.TrySetResult(false))]);
                bool again = await retry.Task;
                retryDialog = null;
                Withdraw("dialog");
                if (!again) return !host.Closing && dialogs.Contains(dialog) ? ContentDialogResult.None : null;
            }
            return null;
        }
        finally
        {
            dialogs.Remove(dialog);
            activeDialog = null;
            finished.SetResult();
        }
    }
}
