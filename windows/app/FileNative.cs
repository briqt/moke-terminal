// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.Windows.Storage.Pickers;
using Windows.ApplicationModel.DataTransfer;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    internal bool InsertFilePath(ulong id, string text)
    {
        if (!active || modal || offTerminal || host.Phase != ClosePhase.Ready || current?.Id != id ||
            !OwnsKeyboard(view) || !view.CanType || view.ConfirmingPaste || view.Finding ||
            text.IndexOfAny(['\r', '\n', '\0']) >= 0) return false;
        FocusTerminal();
        return view.HasFocus && OwnsKeyboard(view) && host.Text(id, text);
    }

    internal async Task<JsonObject> PickPanelFiles(string operation, string name, CancellationToken stop)
    {
        if (operation is "chooseSources" or "chooseFolders")
        {
            var paths = new JsonArray();
            if (operation == "chooseFolders")
            {
                var picker = new FolderPicker(AppWindow.Id)
                {
                    Title = FileInspector.Word("chooseUploads"), CommitButtonText = FileInspector.Word("uploadAction")
                };
                var folders = await AwaitFilePicker(picker.PickMultipleFoldersAsync().AsTask(stop));
                if (folders != null)
                    foreach (var folder in folders) paths.Add(Native.FileKey(folder.Path));
            }
            else
            {
                var picker = new FileOpenPicker(AppWindow.Id);
                picker.FileTypeFilter.Add("*");
                var files = await AwaitFilePicker(picker.PickMultipleFilesAsync().AsTask(stop));
                if (files != null)
                    foreach (var file in files) paths.Add(Native.FileKey(file.Path));
            }
            return paths.Count == 0 ? new() { ["status"] = "cancelled" } : new() { ["status"] = "sources", ["paths"] = paths };
        }
        string? path;
        if (operation == "chooseDirectory")
        {
            var picker = new FolderPicker(AppWindow.Id)
            {
                Title = FileInspector.Word("chooseDownload"), CommitButtonText = FileInspector.Word("downloadHere")
            };
            path = (await AwaitFilePicker(picker.PickSingleFolderAsync().AsTask(stop)))?.Path;
        }
        else
        {
            var picker = new FileSavePicker(AppWindow.Id) { SuggestedFileName = name, ShowOverwritePrompt = true };
            path = (await AwaitFilePicker(picker.PickSaveFileAsync().AsTask(stop)))?.Path;
        }
        return string.IsNullOrEmpty(path) ? new() { ["status"] = "cancelled" } :
            new() { ["status"] = "destination", ["path"] = Native.FileKey(path) };
    }

    internal Task<string> ShellFile(string action, string path, CancellationToken stop) =>
        FileShell.Run(hwnd, action, path, stop);
}

public sealed partial class FileInspector
{
    private readonly Dictionary<(ulong View, ulong Request), CancellationTokenSource> operations = [];

    private void StopPicks()
    {
        foreach (var source in operations.Values.ToArray()) source.Cancel();
    }

    private unsafe (byte[] Data, bool Path)? ReadContent(ulong id, ulong token, bool launch)
    {
        if (id == 0 || token == 0 || host.Closing) return null;
        uint mode = launch ? 1u : 0;
        int status = Native.moke_file_bytes(host.Handle, id, token, mode, null, 0, out var count, out var path);
        if (status == 0 && count == 0) return ([], path != 0);
        if (status != Native.More || count > int.MaxValue) return null;
        var data = new byte[(int)count];
        fixed (byte* buffer = data)
            status = Native.moke_file_bytes(host.Handle, id, token, mode, buffer, count, out _, out path);
        return status == 0 ? (data, path != 0) : null;
    }

    private static JsonObject NativeStatus(string result) => result.StartsWith("files.", StringComparison.Ordinal)
        ? new() { ["status"] = "refused", ["code"] = result }
        : new() { ["status"] = result };

    private static void CopyText(string text)
    {
        var content = new DataPackage();
        content.SetText(text);
        Clipboard.SetContent(content);
    }

    private async void NativeRequest(ulong id, JsonElement value)
    {
        ulong request = value.Number("request");
        string action = value.Str("operation");
        if (request == 0 || operations.ContainsKey((id, request))) return;
        using var source = new CancellationTokenSource();
        operations.Add((id, request), source);
        var stop = source.Token;
        var result = NativeStatus("cancelled");
        try
        {
            if (view != id || id != sent || host.Closing) return;
            switch (action)
            {
                case "copy":
                    CopyText(value.Str("text"));
                    result = NativeStatus("ok");
                    break;
                case "insert":
                    if (window.InsertFilePath(id, value.Str("text"))) result = NativeStatus("ok");
                    break;
                case "chooseSources" or "chooseFolders" or "chooseDirectory" or "saveAs":
                    result = await window.PickPanelFiles(action, value.Str("name"), stop);
                    if (stop.IsCancellationRequested) result = NativeStatus("cancelled");
                    break;
                case "launch" or "open" or "reveal" or "trash":
                    string path;
                    if (action == "launch")
                    {
                        if (ReadContent(id, value.Number("token"), true) is not { Path: true } copy) return;
                        path = Native.FilePath(copy.Data);
                    }
                    else path = Native.FileName(value.Field("path"));
                    result = NativeStatus(await window.ShellFile(action, path, stop));
                    break;
            }
        }
        catch (OperationCanceledException) { }
        catch (Exception)
        {
            if (action == "copy") window.Report("copy", "clipboard");
            result = NativeStatus(action == "trash" ? "files.deleteFailed" : "files.localRead");
        }
        finally
        {
            operations.Remove((id, request));
            // Even if the window has changed panes, an operation that reached
            // the shell belongs to the original request and no other.
            Send(id, "nativeReply", new() { ["request"] = request, ["result"] = result });
        }
    }
}
