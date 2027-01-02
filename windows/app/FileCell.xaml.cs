// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Globalization;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Windows.Foundation;

namespace MokeTerminal;

public sealed partial class FileCell : UserControl
{
    private string full = "";
    private FileListing.Entry? data;
    private bool wide;

    public FileCell()
    {
        InitializeComponent();
        LabelArea.SizeChanged += (_, _) => Fit();
    }

    private bool highlighted;
    internal void Highlight(bool selected)
    {
        if (highlighted == selected) return;
        highlighted = selected;
        VisualStateManager.GoToState(this, selected ? "Selected" : "Normal", false);
    }

    internal void Present(ListViewItem container, FileListing.Item item, bool showTime)
    {
        Highlight(container.IsSelected);
        if (data == item.Data && wide == showTime) return;
        wide = showTime;
        data = item.Data;
        full = data.Name;
        var (glyph, kind) = data.Icon switch
        {
            "folder" => ("\uE8B7", "folder"),
            "image" => ("\uEB9F", "picture"),
            _ => ("\uE8A5", "file")
        };
        var link = data.Link;
        var offline = data.Offline;
        Icon.Glyph = glyph;
        Emblem.Glyph = link ? "\uE8A7" : offline ? "\uE753" : "";
        Line.Opacity = data.Hidden ? 0.62 : 1;
        SizeText.Text = data.Directory ? "" : data.Size;
        SizeText.Width = wide ? 72 : double.NaN;
        Modified.Text = data.Modified is { } seconds ? LocalTime(seconds) : "";
        Modified.Visibility = wide ? Visibility.Visible : Visibility.Collapsed;
        var parts = new List<string> { full, FileInspector.Word(kind) };
        if (link) parts.Add(FileInspector.Word("link"));
        if (offline) parts.Add(FileInspector.Word("offline"));
        if (SizeText.Text.Length > 0) parts.Add(SizeText.Text);
        if (Modified.Text.Length > 0) parts.Add(Modified.Text);
        string description = string.Join(" · ", parts);
        AutomationProperties.SetName(container, description);
        int mode = data.Mode;
        if (mode >= 0)
            description += " · " + FileInspector.Word("permissions") + " " + Convert.ToString(mode & 4095, 8).PadLeft(4, '0');
        ToolTipService.SetToolTip(container, description);
        Fit();
    }

    internal static string LocalTime(long seconds)
    {
        if (seconds is < -62135596800 or > 253402300799) return "";
        var local = DateTimeOffset.FromUnixTimeSeconds(seconds).ToLocalTime();
        return Strings.Language == "zh" ? local.ToString("yyyy/M/d H:mm", CultureInfo.InvariantCulture)
            : local.ToString("g", CultureInfo.GetCultureInfo("en-US"));
    }

    // Trim only the screen label, and preserve whole graphemes at both ends.
    private void Fit()
    {
        double width = LabelArea.ActualWidth;
        Label.Text = full;
        if (width <= 0 || full.Length <= 2) return;
        bool Fits()
        {
            Label.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
            return Label.DesiredSize.Width <= width;
        }
        if (Fits()) return;
        var parts = StringInfo.ParseCombiningCharacters(full);
        if (parts.Length < 3) return;
        string Shorten(int length)
        {
            int right = length / 2;
            int dot = full.LastIndexOf('.');
            int at = Array.BinarySearch(parts, dot);
            if (at > 0)
                right = Math.Min(length - 1, Math.Max(right, parts.Length - at));
            return full[..parts[length - right]] + "…" + full[parts[^right]..];
        }
        int lo = 2, hi = parts.Length - 1;
        while (lo < hi)
        {
            int mid = (lo + hi + 1) / 2;
            Label.Text = Shorten(mid);
            if (Fits()) lo = mid;
            else hi = mid - 1;
        }
        Label.Text = Shorten(lo);
    }
}
