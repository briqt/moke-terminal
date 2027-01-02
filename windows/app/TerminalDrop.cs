// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Windows.ApplicationModel.DataTransfer;

namespace MokeTerminal;

public sealed partial class PaneView
{
    private long dropRevision;
    private TaskCompletionSource<bool>? dropFocus;

    private void CancelDrop()
    {
        ++dropRevision;
        dropFocus?.TrySetResult(false);
        dropFocus = null;
    }

    internal void RestoreAfterActivation()
    {
        if (active && dropFocus != null && DropTarget)
        {
            FocusTerminal();
            if (focus) dropFocus?.TrySetResult(true);
        }
        else RestoreFocus();
    }

    private bool DropTarget => CanType && current?.Remote is not { ServerQuestion: not 0 } && !host.Closing &&
        !offTerminal && !modal && !window.SidebarOpen && pendingPaste == null;

    private void FilesOver(object sender, DragEventArgs e)
    {
        e.AcceptedOperation = DropTarget && e.DataView.Contains(StandardDataFormats.StorageItems)
            ? DataPackageOperation.Copy : DataPackageOperation.None;
        if (e.AcceptedOperation != DataPackageOperation.None && current?.Remote is { Target: { Telnet: false } target })
            e.DragUIOverride.Caption = Strings.UploadTo(target.Label);
        e.Handled = true;
    }

    private async void FilesDropped(object sender, DragEventArgs e)
    {
        e.Handled = true;
        if (!DropTarget || !e.DataView.Contains(StandardDataFormats.StorageItems)) return;
        ActivatePane();
        if (!window.OwnsKeyboard(this)) return;
        var wait = e.GetDeferral();
        try { await ReceiveFiles(e.DataView); }
        catch (Exception) { } // The source can disappear during a drag.
        finally { wait.Complete(); }
    }

    private async Task ReceiveFiles(DataPackageView data)
    {
        var view = bound;
        var epoch = inputEpoch;
        CancelDrop();
        var revision = dropRevision;
        bool Current() => revision == dropRevision && epoch == inputEpoch && bound == view && DropTarget;
        var items = await data.GetStorageItemsAsync();
        if (!Current() || items.Count == 0) return;
        var paths = new JsonArray();
        foreach (var item in items)
        {
            if (string.IsNullOrEmpty(item.Path)) return;
            paths.Add((JsonNode?)JsonValue.Create(item.Path));
        }
        // A drop can arrive before either window activation or keyboard
        // focus. Wait for those transitions on the original binding only.
        var ready = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        dropFocus = ready;
        try
        {
            if (!active) window.Activate();
            if (active && Current()) RestoreAfterActivation();
            if (!await ready.Task.WaitAsync(TimeSpan.FromSeconds(3))) return;
            if (Current() && active && focus)
            {
                var target = current?.Remote?.PasteTarget() ?? new JsonObject();
                target["paths"] = paths;
                host.Send("dropFiles", view, target, result =>
                    window.Report("drop", result.Str("code"), attached: Current() && active && focus));
            }
        }
        catch (TimeoutException) { }
        finally
        {
            if (dropFocus == ready) dropFocus = null;
        }
    }
}
