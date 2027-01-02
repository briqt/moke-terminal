// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text;
using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media.Imaging;
using Windows.Graphics.Imaging;
using Windows.System;
using static MokeTerminal.MainWindow;

namespace MokeTerminal;

public sealed partial class FileInspector
{
    private ulong previewRevision, content;
    private long previewEpoch;
    private string? previewKey;
    private bool original;
    private SoftwareBitmapSource? bitmap;
    private double originalWidth;
    private bool Previewing => Preview.Visibility == Visibility.Visible;

    private void SetupPreview()
    {
        Describe(PreviewBack, Word("back"));
        Describe(PreviewOpen, Word("external"));
        Describe(PreviewReload, Word("reload"));
        Describe(PreviewMore, Word("more"));
        Describe(Picture, Word("zoom"));
        AutomationProperties.SetName(PreviewQuery, Word("find"));
        InfoOpen.Content = Word("external");
        InfoDownload.Content = Word("download");
        PreviewBack.Click += (_, _) => Command("back");
        PreviewReload.Click += (_, _) => Command("reload");
        PreviewMore.Click += (_, _) => ShowActions(PreviewMore, false, preview: true);
        void Open()
        {
            if (Previewing && previewKey != null)
                Send(view, "open", new() { ["key"] = Native.FileKey(previewKey), ["revision"] = previewRevision });
        }
        PreviewOpen.Click += (_, _) => Open();
        InfoOpen.Click += (_, _) => Open();
        InfoDownload.Click += (_, _) =>
        {
            if (previewKey != null) Send(view, "download", new()
            {
                ["keys"] = Keys([previewKey]), ["choose"] = false, ["revision"] = previewRevision
            });
        };
        ImageView.SizeChanged += (_, _) => FitPicture();
        Picture.Tapped += (_, _) => { original = !original; FitPicture(); };
        PreviewQuery.TextCompositionStarted += (_, _) => composing = true;
        PreviewQuery.TextCompositionEnded += (_, _) => composing = false;
        Preview.PreviewKeyDown += PreviewKey;
    }

    private void PreviewKey(object sender, KeyRoutedEventArgs e)
    {
        if (Busy || e.Handled || e.OriginalKey == (VirtualKey)0xE5) return;
        bool search = ContainsFocus(PreviewQuery);
        if (e.Key == VirtualKey.Escape && search)
        {
            PreviewQuery.Visibility = Visibility.Collapsed;
            PreviewText.Focus(FocusState.Programmatic);
        }
        else if (e.Key == VirtualKey.Enter && search)
        {
            var text = PreviewText.Text;
            var query = PreviewQuery.Text;
            if (query.Length > 0)
            {
                int at = text.IndexOf(query, Math.Min(text.Length, PreviewText.SelectionStart + PreviewText.SelectionLength),
                    StringComparison.CurrentCultureIgnoreCase);
                if (at < 0) at = text.IndexOf(query, StringComparison.CurrentCultureIgnoreCase);
                if (at >= 0) PreviewText.Select(at, query.Length);
            }
        }
        else if (e.Key == VirtualKey.F && Down(VirtualKey.Control) && PreviewText.Visibility == Visibility.Visible) SearchPreview();
        else if (e.Key == VirtualKey.Escape || e.Key == VirtualKey.Space && !search)
        {
            if (!e.KeyStatus.WasKeyDown) Command("back");
        }
        else return;
        e.Handled = true;
        window.ClaimShortcut((uint)e.Key);
    }

    private void SearchPreview()
    {
        PreviewQuery.Visibility = Visibility.Visible;
        PreviewQuery.Focus(FocusState.Programmatic);
        PreviewQuery.SelectAll();
    }

    private void SetWrap(bool wrap)
    {
        PreviewText.TextWrapping = wrap ? TextWrapping.Wrap : TextWrapping.NoWrap;
        ScrollViewer.SetHorizontalScrollBarVisibility(PreviewText, wrap ? ScrollBarVisibility.Disabled : ScrollBarVisibility.Auto);
    }

    private void FitPicture()
    {
        if (bitmap != null && ImageView.ActualWidth > 0)
            Picture.Width = original ? originalWidth : ImageView.ActualWidth;
    }

    private void ClearPreviewBody()
    {
        Picture.Source = null;
        bitmap?.Dispose();
        bitmap = null;
        PreviewText.Text = PreviewQuery.Text = "";
        PreviewText.Visibility = ImageView.Visibility = PreviewInfo.Visibility = PreviewQuery.Visibility = Visibility.Collapsed;
        original = false;
    }

    private void DismissPreview(bool restore)
    {
        ++previewEpoch;
        if (!Previewing) return;
        bool focus = restore && ContainsFocus(Preview);
        Preview.Visibility = Visibility.Collapsed;
        ClearPreviewBody();
        content = 0;
        previewKey = null;
        Bar.Visibility = Files.Visibility = Visibility.Visible;
        Filter.Visibility = Filter.Text.Length == 0 ? Visibility.Collapsed : Visibility.Visible;
        Status();
        if (focus) FocusList();
    }

    private void PreviewNote(string note, bool offer = false)
    {
        ClearPreviewBody();
        PreviewMessage.Text = note;
        InfoOpen.Visibility = offer ? Visibility.Visible : Visibility.Collapsed;
        InfoDownload.Visibility = offer && listing.Location.Str("source") == "remote" ? Visibility.Visible : Visibility.Collapsed;
        PreviewInfo.Visibility = Visibility.Visible;
        if (note.Length > 0) Announce(PreviewMessage);
    }

    private async void PreviewEvent(JsonElement data)
    {
        if (data.Flag("closed")) { DismissPreview(true); return; }
        bool first = !Previewing;
        if (first)
        {
            bool focus = HasFocus;
            previewKey = Native.FileName(data.Field("key"));
            previewRevision = listing.Revision;
            Bar.Visibility = Filter.Visibility = Files.Visibility = MessageArea.Visibility = Visibility.Collapsed;
            Preview.Visibility = Visibility.Visible;
            if (focus) PreviewBack.Focus(FocusState.Programmatic);
        }
        PreviewTitle.Text = data.Str("name");
        ToolTipService.SetToolTip(PreviewTitle, PreviewTitle.Text);
        var line = data.Field("line");
        if (line.Field("parts") is { ValueKind: JsonValueKind.Array } parts)
        {
            PreviewDetails.Text = string.Join(line.Str("separator"), parts.EnumerateArray().Select(part =>
                part.Field("date").ValueKind == JsonValueKind.Number ? FileCell.LocalTime(part.Field("date").GetInt64()) : part.Str("text")));
            ToolTipService.SetToolTip(PreviewDetails, PreviewDetails.Text);
        }
        string error = data.Field("error").Str("text");
        bool changed = data.Flag("changed");
        PreviewReload.Visibility = error.Length != 0 || changed ? Visibility.Visible : Visibility.Collapsed;
        PreviewReload.IsEnabled = !listing.Disconnected;
        PreviewOpen.IsEnabled = InfoOpen.IsEnabled = InfoDownload.IsEnabled = !changed && !listing.Disconnected;
        if (data.Field("confirm") is { ValueKind: JsonValueKind.Object } confirm) Ask(view, confirm);
        ulong token = data.Number("content");
        if (token == 0)
        {
            if (error.Length != 0) { ++previewEpoch; PreviewNote(error); }
            else if (first) PreviewNote(Native.Message("files.loading", Strings.Language == "zh") ?? "");
            return;
        }
        if (token == content) return;
        content = token;
        long epoch = ++previewEpoch;
        var owner = view;
        bool Current() => Previewing && epoch == previewEpoch && owner == view && !host.Closing;
        string type = data.Str("type");
        if (type == "info") { PreviewNote(data.Str("note"), true); return; }
        if (ReadContent(owner, token, false) is not { } bytes) return;
        try
        {
            if (type == "text" && !bytes.Path)
            {
                string encoding = data.Str("encoding");
                string text = await Task.Run(() =>
                {
                    var codec = encoding switch
                    {
                        "UTF-16LE" => Encoding.Unicode,
                        "UTF-16BE" => Encoding.BigEndianUnicode,
                        _ => Encoding.UTF8
                    };
                    return codec.GetString(bytes.Data).TrimStart('\uFEFF');
                });
                if (!Current()) return;
                ClearPreviewBody();
                SetWrap(false);
                PreviewText.FontSize = window.TerminalFont * 2.0 / 3;
                PreviewText.Text = text;
                PreviewText.Visibility = Visibility.Visible;
                return;
            }
            using var pixels = await Task.Run(async () =>
            {
                using Stream source = bytes.Path ? File.OpenRead(Native.FilePath(bytes.Data)) : new MemoryStream(bytes.Data);
                using var stream = source.AsRandomAccessStream();
                var decoder = await BitmapDecoder.CreateAsync(stream);
                if (decoder.PixelHeight == 0 || decoder.PixelWidth == 0 ||
                    decoder.PixelWidth > Native.moke_image_pixels() / decoder.PixelHeight)
                    throw new InvalidDataException();
                return await decoder.GetSoftwareBitmapAsync(BitmapPixelFormat.Bgra8, BitmapAlphaMode.Premultiplied);
            });
            if (!Current()) return;
            var next = new SoftwareBitmapSource();
            try { await next.SetBitmapAsync(pixels); }
            catch { next.Dispose(); throw; }
            if (!Current()) { next.Dispose(); return; }
            ClearPreviewBody();
            originalWidth = pixels.PixelWidth / XamlRoot.RasterizationScale;
            Picture.Source = bitmap = next;
            ImageView.Visibility = Visibility.Visible;
            FitPicture();
        }
        catch (Exception)
        {
            if (Current()) PreviewNote(Word("imageError"), true);
        }
    }
}
