// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Windows.ApplicationModel.DataTransfer;
using static MokeTerminal.MainWindow;

namespace MokeTerminal;

public sealed partial class FileInspector
{
    private sealed record DropSource(ulong View, ulong Revision);
    private DropSource? dragSource;
    private string? dropFolder;
    private bool dropping;

    private void SetupDrop()
    {
        Files.AllowDrop = true;
        Files.DragOver += (_, args) =>
        {
            args.Handled = true;
            args.AcceptedOperation = DataPackageOperation.None;
            if (Busy || dropping || Previewing || view == 0 || !listing.Location.Flag("writable") ||
                listing.Disconnected || !args.DataView.Contains(StandardDataFormats.StorageItems)) return;
            if (dragSource == null)
            {
                if (!Command("interaction", new() { ["reason"] = "drag", ["active"] = true })) return;
                dragSource = new(view, listing.Revision);
            }
            if (dragSource.View != view || dragSource.Revision != listing.Revision) return;
            args.AcceptedOperation = DataPackageOperation.Copy;
            var item = Hit(args.OriginalSource);
            string? key = item?.Data.Directory == true ? item.Key : null;
            if (DropNote.Visibility == Visibility.Visible && key == dropFolder) return;
            dropFolder = key;
            var loc = listing.Location;
            var query = Query("drop");
            query["host"] = loc.Str("host");
            query["remote"] = loc.Str("source") == "remote";
            query["short"] = loc.Str("short");
            if (key != null) query["folder"] = item!.Data.Name;
            DropTitle.Text = Native.Layout(query).Str("title");
            DropNote.Visibility = DropTarget.Visibility = Visibility.Visible;
            if (key != null && Container(args.OriginalSource) is { } row)
            {
                var y = row.TransformToVisual(Files).TransformPoint(default).Y;
                DropTarget.Margin = new Thickness(5, Math.Max(0, y), 2, Math.Max(0, Files.ActualHeight - y - row.ActualHeight));
            }
            else DropTarget.Margin = default;
        };
        Files.DragLeave += (_, _) => { if (!dropping) EndDrop(); };
        Files.Drop += ReceiveDrop;
    }

    private void EndDrop()
    {
        DropNote.Visibility = DropTarget.Visibility = Visibility.Collapsed;
        if (dragSource is { } source)
            Send(source.View, "interaction", new() { ["reason"] = "drag", ["active"] = false });
        dragSource = null;
        dropFolder = null;
        dropping = false;
    }

    private async void ReceiveDrop(object sender, DragEventArgs args)
    {
        args.Handled = true;
        if (dragSource is not { } source || dropping) return;
        dropping = true;
        var folder = dropFolder;
        var deferral = args.GetDeferral();
        bool submitted = false;
        try
        {
            var items = await args.DataView.GetStorageItemsAsync();
            if (!ReferenceEquals(source, dragSource) || view != source.View || items.Count == 0) return;
            var paths = new JsonArray();
            foreach (var item in items)
            {
                if (item.Path.Length == 0) { Issue("files.unsupportedItem"); return; }
                paths.Add(Native.FileKey(item.Path));
            }
            submitted = Send(source.View, "drop", new()
            {
                ["revision"] = source.Revision, ["paths"] = paths,
                ["into"] = folder == null ? null : Native.FileKey(folder)
            }, reply =>
            {
                if (!ReferenceEquals(source, dragSource)) return;
                EndDrop();
                if (!reply.Ok()) Issue(reply.Str("code"));
            });
        }
        catch (Exception) { if (view == source.View) Issue("files.localRead"); }
        finally
        {
            if (!submitted && ReferenceEquals(source, dragSource)) EndDrop();
            deferral.Complete();
        }
    }
}
