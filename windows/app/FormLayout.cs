// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using Microsoft.UI.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private const double NarrowFormWidth = 548;

    private static TextBlock FormLabel(string text) => new() { Text = text, Style = StyleFor("Subtle") };

    private static PasswordBox FormPassword(string label)
    {
        var field = new PasswordBox { Header = FormLabel(label), PasswordRevealMode = PasswordRevealMode.Hidden };
        AutomationProperties.SetName(field, label);
        return field;
    }

    private (Grid Surface, StackPanel Fields, Button Back) FormPage(string title, Action goBack)
    {
        var back = new Button { Style = StyleFor("Tool"), Content = new FontIcon { Glyph = "\uE72B", FontSize = 14 } };
        Describe(back, Strings.Back);
        back.Click += (_, _) => { if (!hostWrite) goBack(); };
        var header = Columns(2);
        header.ColumnDefinitions[0].Width = GridLength.Auto;
        Cell(header, back, 0);
        Cell(header, new TextBlock
        {
            Text = title, FontSize = 20, FontWeight = FontWeights.SemiBold,
            VerticalAlignment = VerticalAlignment.Center, TextTrimming = TextTrimming.CharacterEllipsis
        }, 1);
        var fields = new StackPanel { Spacing = 12 };
        var page = new StackPanel
        {
            MaxWidth = 720, Padding = new Thickness(16, 16, 32, 24), Spacing = 14,
            Children = { header, fields }
        };
        page.SizeChanged += (_, e) =>
            fields.Margin = new Thickness(e.NewSize.Width < NarrowFormWidth ? 0 : 36, 0, 0, 0);
        // Stretch the scroll content across the viewport before centering the capped page.
        return (new Grid { Children = { page } }, fields, back);
    }

    private static FrameworkElement FormActions(Button? delete, params Button[] buttons)
    {
        var actions = new StackPanel
        {
            Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, Spacing = 8
        };
        foreach (var button in buttons) actions.Children.Add(button);
        if (delete == null) return actions;

        var row = Columns(1);
        delete.HorizontalAlignment = HorizontalAlignment.Left;
        Cell(row, delete, 0);
        Cell(row, actions, 0);
        void Fit(object sender, SizeChangedEventArgs args)
        {
            bool wrap = delete.ActualWidth + actions.Spacing + actions.ActualWidth > row.ActualWidth;
            if (wrap == (Grid.GetRow(actions) == 1)) return;
            if (wrap) row.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
            Grid.SetRow(actions, wrap ? 1 : 0);
            if (!wrap) row.RowDefinitions.RemoveAt(1);
        }
        row.SizeChanged += Fit;
        delete.SizeChanged += Fit;
        actions.SizeChanged += Fit;
        return row;
    }
}
