// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private FileInspector? inspector;
    private int fileWidth = 340;
    private bool filesOpen, arrangingFiles, fileDrag;
    private double fileStart;
    private int originalWidth;
    private bool FileAvailable => inspector != null && !offTerminal && current is { Hidden: false };
    private double FileSpace => FileAvailable && filesOpen ? fileWidth : 0;
    private double FileToolWidth => FileAvailable ? 30 : 0;

    private void RestoreFiles(JsonElement data)
    {
        fileWidth = Math.Clamp(data.Int("filesWidth", 340), 280, 560);
        filesOpen = data.Flag("filesOpen");
    }

    private void EnableFiles()
    {
        if (inspector != null) return;
        if (filesOpen && !themed)
        {
            // Start with the sidebar closed before the first layout decides
            // whether both panes fit. Avoid an inline close during restore.
            Workspace.IsPaneOpen = false;
        }
        inspector = new(this, host);
        if (filesOpen)
        {
            void Restored(SplitView sender, object args)
            {
                FileSplit.PaneOpened -= Restored;
                var row = current;
                DispatcherQueue.TryEnqueue(() =>
                {
                    if (row == current && filesOpen && FileAvailable && inspector.Overlay &&
                        inspector.HasFocus && !inspector.Busy && !host.Closing) FocusTerminal();
                });
            }
            FileSplit.PaneOpened += Restored;
        }
        FileProgress.Click += (_, _) => ShowTransfers();
        FileSlot.Children.Add(inspector);
        Describe(FileButton, FileInspector.Word("title") + " (Ctrl+Shift+E)");
        FileButton.Click += (_, _) => ToggleFiles(false);
        FileSplit.AddHandler(UIElement.PointerPressedEvent, new PointerEventHandler((_, e) =>
        {
            if (!filesOpen || !inspector.Overlay || !FileAvailable) return;
            if (e.GetCurrentPoint(FileSplit).Position.X >= FileSplit.ActualWidth - FileSplit.OpenPaneLength) return;
            ShowFiles(false);
            FocusTerminal();
        }), true);
        FileSplit.PaneClosed += (_, _) =>
        {
            // Changing display mode can finish an earlier close asynchronously.
            // Only explicit actions write the user's visibility preference.
            if (!filesOpen || !FileAvailable || FileSplit.IsPaneOpen || host.Closing) return;
            DispatcherQueue.TryEnqueue(() =>
            {
                if (filesOpen && FileAvailable && !host.Closing) FileSplit.IsPaneOpen = true;
            });
        };
        var grip = new SidebarGrip { Width = 8, HorizontalAlignment = HorizontalAlignment.Left };
        FileSlot.Children.Add(grip);
        grip.PointerPressed += (_, e) =>
        {
            if (!e.GetCurrentPoint(Root).Properties.IsLeftButtonPressed) return;
            fileStart = e.GetCurrentPoint(Root).Position.X;
            originalWidth = fileWidth;
            e.Handled = fileDrag = grip.CapturePointer(e.Pointer);
        };
        grip.PointerMoved += (_, e) =>
        {
            if (!fileDrag) return;
            fileWidth = Math.Clamp(originalWidth + (int)Math.Round(fileStart - e.GetCurrentPoint(Root).Position.X), 280, 560);
            Layout(Root.ActualWidth);
            e.Handled = true;
        };
        grip.PointerReleased += (_, e) => grip.ReleasePointerCapture(e.Pointer);
        grip.PointerCaptureLost += (_, _) =>
        {
            if (!fileDrag) return;
            fileDrag = false;
            if (fileWidth != originalWidth) Save("filesWidth", fileWidth);
        };
        grip.DoubleTapped += (_, e) =>
        {
            e.Handled = true;
            fileWidth = 340;
            Save("filesWidth", fileWidth);
            Layout(Root.ActualWidth);
        };
        SyncFiles();
    }

    private void SyncFiles(bool retry = true)
    {
        if (inspector == null || host.Closing) return;
        var visible = FileAvailable ? Visibility.Visible : Visibility.Collapsed;
        if (FileButton.Visibility != visible)
        {
            FileButton.Visibility = visible;
            Layout(Root.ActualWidth);
        }
        var row = FileAvailable && filesOpen && Native.IsIconic(hwnd) == 0 && current?.Id == view.Bound ? current : null;
        inspector.Bind(row, retry);
        UpdateTransferBadge();
    }

    private void LayoutFiles(double room, double scale)
    {
        if (inspector == null || arrangingFiles) return;
        arrangingFiles = true;
        try
        {
            bool show = FileAvailable && filesOpen;
            Native.moke_measure((uint)Math.Round(scale * 96), 40, 1, TerminalFont, out var grid);
            var (width, cover) = WindowLayout.FilePane(room, fileWidth, scale, grid.Width);
            var mode = cover ? SplitViewDisplayMode.Overlay : SplitViewDisplayMode.Inline;
            if (FileSplit.DisplayMode != mode) FileSplit.DisplayMode = mode;
            FileSplit.OpenPaneLength = width;
            FileSplit.IsPaneOpen = show;
            inspector.Overlay = cover;
            FileButton.Style = StyleFor(show ? "SelectedFileTool" : "Tool");
        }
        finally { arrangingFiles = false; }
    }

    private void ShowFiles(bool open)
    {
        if (inspector == null || filesOpen == open) return;
        filesOpen = open;
        Save("filesOpen", open);
        Layout(Root.ActualWidth);
        SyncFiles();
        Root.UpdateLayout();
    }

    private void ToggleFiles(bool keyboard)
    {
        if (!FileAvailable || inspector == null || modal || host.Phase != ClosePhase.Ready) return;
        if (keyboard && filesOpen && inspector.HasFocus) { FocusTerminal(); return; }
        DismissSidebar();
        ShowFiles(!filesOpen);
        if (filesOpen && keyboard) inspector.FocusList();
        else FocusTerminal();
    }

    private Action? FileShortcut(uint key, uint mods)
    {
        if (!FileAvailable || inspector == null || expandOnce || RowBusy || view.ConfirmingPaste ||
            view.Finding || inspector.Busy || host.Phase != ClosePhase.Ready || paneMenu != null) return null;
        if (key == 'E' && mods == 12 && (view.CanType || current?.Remote?.Stage == "disconnected" || inspector.HasFocus)) return () => ToggleFiles(true);
        if (!filesOpen) return null;
        if (key == 117 && mods == 8 && view.HasFocus) return inspector.FocusList;
        if (key == 117 && (mods == 0 || mods == 8) && inspector.HasFocus)
            return () => Toggle.Focus(FocusState.Keyboard);
        if (key == 27 && mods == 0 && view.HasFocus && inspector.Overlay) return () => ShowFiles(false);
        return null;
    }

    internal void RetryFileBinding() => DispatcherQueue.TryEnqueue(() => SyncFiles(false));

    internal void LeaveFileList()
    {
        if (inspector?.Overlay == true) ShowFiles(false);
        FocusTerminal();
    }

    internal void ReconnectFiles(ulong id)
    {
        if (current is { Remote: { Stage: "disconnected", Command: 0 } } row && row.Id == id) StartConnection(row);
    }
}
