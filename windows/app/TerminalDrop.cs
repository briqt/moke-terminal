// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Windows.ApplicationModel.DataTransfer;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private long dropRevision;

    private bool DropTarget => CanType && current?.Remote == null && !host.Closing &&
        !offTerminal && !modal && !expandOnce && pendingPaste == null;

    private void FilesOver(object sender, DragEventArgs e)
    {
        e.AcceptedOperation = DropTarget && e.DataView.Contains(StandardDataFormats.StorageItems)
            ? DataPackageOperation.Copy : DataPackageOperation.None;
        e.Handled = true;
    }

    private async void FilesDropped(object sender, DragEventArgs e)
    {
        e.Handled = true;
        if (!DropTarget || !e.DataView.Contains(StandardDataFormats.StorageItems)) return;
        var wait = e.GetDeferral();
        try { await ReceiveFiles(e.DataView); }
        catch (Exception) { } // The source can disappear during a drag.
        finally { wait.Complete(); }
    }

    private async Task ReceiveFiles(DataPackageView data)
    {
        var view = bound;
        var epoch = inputEpoch;
        var revision = ++dropRevision;
        bool Current() => revision == dropRevision && epoch == inputEpoch && bound == view && DropTarget;
        var items = await data.GetStorageItemsAsync();
        if (!Current() || items.Count == 0) return;
        var paths = new JsonArray();
        foreach (var item in items)
        {
            if (string.IsNullOrEmpty(item.Path)) return;
            paths.Add((JsonNode?)JsonValue.Create(item.Path));
        }
        if (!active) Activate();
        FocusTerminal();
        void Submit()
        {
            if (Current() && active && focus)
                host.Send("dropFiles", view, new() { ["paths"] = paths });
        }
        if (active && focus) Submit();
        else DispatcherQueue.TryEnqueue(Submit);
    }
}
