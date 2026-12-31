// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Globalization;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Windows.Foundation;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private static Grid CardAddress(string address, string route)
    {
        var line = Columns(2);
        line.RowSpacing = 2;
        // The parent button keeps the full accessible name and tooltip.
        var endpoint = new TextBlock { Style = StyleFor("Subtle"), Text = address, TextTrimming = TextTrimming.CharacterEllipsis };
        var via = new TextBlock { Style = StyleFor("Subtle"), Text = route, TextTrimming = TextTrimming.CharacterEllipsis };
        Cell(line, endpoint, 0);
        Cell(line, via, 1);
        var probe = new TextBlock { Style = StyleFor("Subtle") };
        double Width(string text)
        {
            probe.Text = text;
            probe.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
            return Math.Ceiling(probe.DesiredSize.Width);
        }

        // Keep the end of a long address, including its port. Never split a grapheme.
        string Fit(string full, double available)
        {
            if (full.Length == 0 || Width(full) <= available) return full;
            var starts = StringInfo.ParseCombiningCharacters(full);
            string Shorten(int keep)
            {
                int left = keep / 2;
                int right = keep - left;
                return full[..starts[left]] + "…" + (right == 0 ? "" : full[starts[^right]..]);
            }
            int low = 0, high = starts.Length - 1;
            while (low < high)
            {
                int mid = (low + high + 1) / 2;
                if (Width(Shorten(mid)) <= available) low = mid;
                else high = mid - 1;
            }
            return Shorten(low);
        }
        line.SizeChanged += (_, e) =>
        {
            double width = e.NewSize.Width;
            if (width <= 0) return;
            probe.Language = line.Language;
            bool below = Native.moke_route_below(width, Width(address), Width(route), line.ColumnSpacing) != 0;
            if (below && line.RowDefinitions.Count == 1)
                line.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
            Grid.SetColumnSpan(endpoint, below || route == "" ? 2 : 1);
            Grid.SetColumn(via, below ? 0 : 1);
            Grid.SetColumnSpan(via, below ? 2 : 1);
            Grid.SetRow(via, below ? 1 : 0);
            if (!below && line.RowDefinitions.Count > 1) line.RowDefinitions.RemoveAt(1);
            line.ColumnDefinitions[1].Width = GridLength.Auto;
            via.HorizontalAlignment = below ? HorizontalAlignment.Left : HorizontalAlignment.Right;
            endpoint.Text = Fit(address, width);
            via.Text = Fit(route, width);
        };
        return line;
    }
}
