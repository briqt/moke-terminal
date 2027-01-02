// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using Microsoft.UI.Input;
using Windows.System;
using Windows.UI.Core;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Shapes;
using Microsoft.UI.Xaml.Controls;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private OpenChoice[] hostChoices = [];

    private void UpdateHostMenu(JsonElement data)
    {
        var menu = data.Field("menu");
        var entries = menu.ValueKind == JsonValueKind.Array
            ? menu.EnumerateArray().Select(OpenChoice.Read).ToArray() : [];
        if (entries.SequenceEqual(hostChoices) && !shellMenu.IsOpen) return;
        hostChoices = entries;
        FillMenu(menuIssue); // the hosts say nothing about the shells
    }

    private void AddChoice(string name, Action launch, OpenChoice? choice = null, int index = 0, bool isDefault = false,
        Action<SessionRow>? split = null)
    {
        bool selected = index > 0 ? choice?.Key == catalog.Str("default") : isDefault;
        var content = new Grid { Padding = new Thickness(11, 4, 11, 4), ColumnSpacing = 10 };
        var label = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 10 };
        label.Children.Add(new ContentControl { Style = StyleFor(index > 0 ? "ConsoleIcon" : "HostIcon"), Width = 16, Height = 16 });
        label.Children.Add(new TextBlock { Text = name, MaxWidth = 190, TextTrimming = TextTrimming.CharacterEllipsis });
        if (selected) label.Children.Add(new Border { Style = StyleFor("DefaultBadge"),
            Child = new TextBlock { Text = Strings.Default, Style = StyleFor("Subtle") } });
        content.ColumnDefinitions.Add(new ColumnDefinition());
        content.Children.Add(label);
        var entry = new Button { Content = content, Style = StyleFor("Quiet"), MinHeight = 29 };
        Describe(entry, name + (selected ? " " + Strings.Default : ""));
        if (index is > 0 and <= 9)
        {
            string shortcut = $"Ctrl+Shift+{index}";
            content.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            Cell(content, new TextBlock { Text = shortcut, Style = StyleFor("Subtle") }, 1);
            AutomationProperties.SetAcceleratorKey(entry, shortcut);
        }
        entry.Click += (_, _) =>
        {
            launchChoice = CanArrange && split != null && current is { } row &&
                (InputKeyboardSource.GetKeyStateForCurrentThread(VirtualKey.Menu) & CoreVirtualKeyStates.Down) != 0
                ? () => split(row) : launch;
            shellMenu.Hide();
        };
        if (choice != null && choice != defaultId && !isDefault)
        {
            var menu = new MenuFlyout();
            var item = new MenuFlyoutItem { Text = Strings.SetDefault };
            item.Click += (_, _) => { SetDefault(choice); shellMenu.Hide(); };
            menu.Items.Add(item);
            entry.ContextFlyout = menu;
        }
        choices.Children.Add(entry);
    }

    private void AddHostChoices()
    {
        if (!remoteEnabled) return;
        if (choices.Children.Count > 0)
            choices.Children.Add(new Rectangle { Style = StyleFor("PickerDivider") });
        foreach (var choice in hostChoices)
        {
            var target = (choice.Source == "config" ? configuration : savedHosts)?.Find(h => OpenChoice.For(h) == choice);
            if (target is { CanConnect: true })
                AddChoice(target.Label, () => Open(target: target), choice, isDefault: defaultId.Names(target),
                    split: row => Open(target: target, splitAt: row));
            else if (choice == defaultId && !DefaultGone && DefaultHost() is { } missing)
                AddChoice(missing.Label, () => Open(target: missing), choice, isDefault: true,
                    split: row => Open(target: missing, splitAt: row));
        }
        AddChoice(Strings.Hosts, ShowHosts);
    }
}
