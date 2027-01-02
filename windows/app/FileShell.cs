// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Runtime.InteropServices;
using System.Runtime.InteropServices.Marshalling;

namespace MokeTerminal;

// The shell can propose permanent deletion when a volume has no recycle
// bin. Reject that step before any item is removed. Only the host may ask
// for and authorize a separate permanent operation.
[GeneratedComInterface]
[Guid("04B0F1A7-9490-44BC-96E1-4296A31252E2")]
internal partial interface IFileOperationProgressSink
{
    [PreserveSig] int StartOperations();
    [PreserveSig] int FinishOperations(int result);
    [PreserveSig] int PreRenameItem(uint flags, nint src, nint name);
    [PreserveSig] int PostRenameItem(uint flags, nint src, nint name, int result, nint target);
    [PreserveSig] int PreMoveItem(uint flags, nint src, nint dest, nint name);
    [PreserveSig] int PostMoveItem(uint flags, nint src, nint dest, nint name, int result, nint target);
    [PreserveSig] int PreCopyItem(uint flags, nint src, nint dest, nint name);
    [PreserveSig] int PostCopyItem(uint flags, nint src, nint dest, nint name, int result, nint target);
    [PreserveSig] int PreDeleteItem(uint flags, nint src);
    [PreserveSig] int PostDeleteItem(uint flags, nint src, int result, nint target);
    [PreserveSig] int PreNewItem(uint flags, nint dest, nint name);
    [PreserveSig] int PostNewItem(uint flags, nint dest, nint name, nint template, uint attributes, int result, nint target);
    [PreserveSig] int UpdateProgress(uint total, uint done);
    [PreserveSig] int ResetTimer();
    [PreserveSig] int PauseTimer();
    [PreserveSig] int ResumeTimer();
}

[GeneratedComClass]
internal sealed partial class RecycleProgress(CancellationToken stop) : IFileOperationProgressSink
{
    internal bool Unavailable, Moved;
    internal int? Result;
    public int StartOperations() => 0;
    public int FinishOperations(int result) => 0;
    public int PreRenameItem(uint flags, nint src, nint name) => 0;
    public int PostRenameItem(uint flags, nint src, nint name, int result, nint target) => 0;
    public int PreMoveItem(uint flags, nint src, nint dest, nint name) => 0;
    public int PostMoveItem(uint flags, nint src, nint dest, nint name, int result, nint target) => 0;
    public int PreCopyItem(uint flags, nint src, nint dest, nint name) => 0;
    public int PostCopyItem(uint flags, nint src, nint dest, nint name, int result, nint target) => 0;
    public int PreDeleteItem(uint flags, nint src)
    {
        const uint RecycleIfPossible = 0x80;
        if (stop.IsCancellationRequested) return FileShell.Cancelled;
        if ((flags & RecycleIfPossible) != 0) return 0;
        Unavailable = true;
        return FileShell.Cancelled;
    }
    public int PostDeleteItem(uint flags, nint src, int result, nint target)
    {
        Result = result;
        Moved = result >= 0 && target != 0;
        return 0;
    }
    public int PreNewItem(uint flags, nint dest, nint name) => 0;
    public int PostNewItem(uint flags, nint dest, nint name, nint template, uint attributes, int result, nint target) => 0;
    public int UpdateProgress(uint total, uint done) => 0;
    public int ResetTimer() => 0;
    public int PauseTimer() => 0;
    public int ResumeTimer() => 0;
}

internal static unsafe partial class FileShell
{
    internal const int Cancelled = unchecked((int)0x800704C7);
    private static readonly Guid Operations = new("3AD05575-8857-4850-9277-11B85BDB8E09");
    private static readonly Guid FileOperation = new("947AAB5F-0A5C-4C13-B4D6-4BF7836FC9F8");
    private static readonly Guid ShellItem = new("43826D1E-E718-42EE-BC55-A1E261C37BFE");

    [LibraryImport("ole32")] private static partial int CoInitializeEx(nint reserved, uint flags);
    [LibraryImport("ole32")] private static partial void CoUninitialize();
    [LibraryImport("ole32")] private static partial void CoTaskMemFree(nint pointer);
    [LibraryImport("ole32")] private static partial int CoCreateInstance(in Guid cls, nint outer, uint context, in Guid iid, out nint result);
    [LibraryImport("shell32")] private static partial int SHCreateItemFromParsingName(char* name, nint context, in Guid iid, out nint item);
    [LibraryImport("shell32")] private static partial int SHParseDisplayName(char* name, nint context, out nint pidl, uint attributes, nint result);
    [LibraryImport("shell32")] private static partial int SHOpenFolderAndSelectItems(nint pidl, uint count, nint children, uint flags);
    [LibraryImport("shell32")] private static partial int SHOpenWithDialog(nint window, in OpenAs options);

    [StructLayout(LayoutKind.Sequential)]
    private struct OpenAs { public char* File; public char* Class; public uint Flags; }

    private static void Release(nint unknown)
    {
        var table = *(nint**)unknown;
        ((delegate* unmanaged[Stdcall]<nint, uint>)table[2])(unknown);
    }

    // A shell extension may wait for a remote volume and may need an STA.
    internal static Task<string> Run(nint window, string action, string path, CancellationToken stop)
    {
        var pending = new TaskCompletionSource<string>(TaskCreationOptions.RunContinuationsAsynchronously);
        var worker = new Thread(() =>
        {
            try
            {
                Marshal.ThrowExceptionForHR(CoInitializeEx(0, 2));
                try
                {
                    if (stop.IsCancellationRequested) { pending.TrySetResult("cancelled"); return; }
                    fixed (char* name = path)
                    {
                        string result = action switch
                        {
                            "open" or "launch" => Open(window, name),
                            "reveal" => Reveal(name),
                            "trash" => Recycle(name, stop),
                            _ => "cancelled"
                        };
                        pending.TrySetResult(result);
                    }
                }
                finally { CoUninitialize(); }
            }
            catch (Exception e) { pending.TrySetResult(Failure(e.HResult)); }
        }) { IsBackground = true, Name = "File operation" };
        worker.SetApartmentState(ApartmentState.STA);
        worker.Start();
        return pending.Task;
    }

    private static string Failure(int status) => (uint)status switch
    {
        0x800704C7 or 0x80004004 => "cancelled",
        0x80070005 => "files.fileDenied",
        0x80070002 or 0x80070003 => "files.itemMissing",
        0x80070020 or 0x80070021 => "files.inUse",
        0x80070013 => "files.readOnly",
        _ => "files.localRead"
    };

    private static string Open(nint window, char* name)
    {
        // OAIF_EXEC only. Never invoke the default association automatically.
        var options = new OpenAs { File = name, Flags = 4 };
        int status = SHOpenWithDialog(window, options);
        return status == 0 ? "ok" : status == 1 ? "cancelled" : Failure(status);
    }

    private static string Reveal(char* name)
    {
        Marshal.ThrowExceptionForHR(SHParseDisplayName(name, 0, out var pidl, 0, 0));
        try { Marshal.ThrowExceptionForHR(SHOpenFolderAndSelectItems(pidl, 0, 0, 0)); }
        finally { CoTaskMemFree(pidl); }
        return "ok";
    }

    private static string Recycle(char* name, CancellationToken stop)
    {
        Marshal.ThrowExceptionForHR(SHCreateItemFromParsingName(name, 0, ShellItem, out var item));
        try
        {
            Marshal.ThrowExceptionForHR(CoCreateInstance(Operations, 0, 1, FileOperation, out var operation));
            try
            {
                // IFileOperation::SetOperationFlags, DeleteItem and PerformOperations.
                const uint Silent = 4, NoConfirmation = 0x10, NoErrorUI = 0x400,
                    RecycleOnDelete = 0x80000, EarlyFailure = 0x100000;
                var table = *(nint**)operation;
                var setFlags = (delegate* unmanaged[Stdcall]<nint, uint, int>)table[5];
                var delete = (delegate* unmanaged[Stdcall]<nint, nint, void*, int>)table[18];
                var perform = (delegate* unmanaged[Stdcall]<nint, int>)table[21];
                Marshal.ThrowExceptionForHR(setFlags(operation, Silent | NoConfirmation | NoErrorUI | RecycleOnDelete | EarlyFailure));
                var progress = new RecycleProgress(stop);
                var sink = ComInterfaceMarshaller<IFileOperationProgressSink>.ConvertToUnmanaged(progress);
                try
                {
                    Marshal.ThrowExceptionForHR(delete(operation, item, sink));
                    int result = perform(operation);
                    if (progress.Moved) return "moved";
                    if (progress.Unavailable) return "unavailable";
                    int error = progress.Result ?? result;
                    if ((uint)error is 0x80270036 or 0x80270037 or 0x80270038 or 0x8027003A)
                        return "unavailable";
                    return error < 0 ? Failure(error) : "files.deleteFailed";
                }
                finally { ComInterfaceMarshaller<IFileOperationProgressSink>.Free(sink); }
            }
            finally { Release(operation); }
        }
        finally { Release(item); }
    }
}
