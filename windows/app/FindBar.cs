// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using Microsoft.UI.Input;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Windows.System;
using Windows.UI.Core;
using static MokeTerminal.MainWindow;

namespace MokeTerminal;

internal static partial class Strings
{
    internal static string Find => Zh ? "查找" : "Find";
    internal static string FindEarlier => Zh ? "上一处" : "Previous match";
    internal static string FindLater => Zh ? "下一处" : "Next match";
    internal static string CloseFind => Zh ? "关闭查找" : "Close find";
    internal static string FindScreen => Zh ? "仅查找当前屏幕" : "Current screen only";
    internal static string FindLimit => Zh ? "超出查找范围" : "Search limit reached";
    internal static string FindFailed => Zh ? "无法查找" : "Search unavailable";
    internal static string MatchCount(int current, int total) =>
        total == 0 ? (Zh ? "无匹配" : "No matches") :
        Zh ? $"第 {current} 处，共 {total} 处" : $"Match {current} of {total}";
}

public sealed partial class PaneView
{
    private ulong findQuery;
    private bool findComposing;
    private readonly MenuFlyoutItem findItem = new() { Text = Strings.Find, KeyboardAcceleratorTextOverride = "Ctrl+Shift+F" };
    internal bool Finding => FindBar.Visibility == Visibility.Visible;
    internal bool CanFind => window.FindSupported && !offTerminal && CanType && current?.State.Str("phase") == "ready" &&
        current.Remote is null or { Stage: "ready", Management: null };

    private void FitFind(double width)
    {
        bool stack = width < 320;
        FindBar.Margin = stack ? new Thickness(4, 4, 4, 0) : new Thickness(0, 10, 16, 0);
        FindBar.Padding = stack ? new Thickness(4, 3, 4, 3) : new Thickness(11, 3, 5, 3);
        FindBar.ColumnSpacing = stack ? 1 : 4;
        FindIcon.Visibility = stack ? Visibility.Collapsed : Visibility.Visible;
        Grid.SetColumnSpan(FindBox, stack ? 4 : 1);
        Grid.SetColumn(FindCount, stack ? 1 : 2);
        Grid.SetRow(FindCount, stack ? 1 : 0);
        Grid.SetRow(FindPrevious, stack ? 1 : 0);
        Grid.SetRow(FindNext, stack ? 1 : 0);
        Grid.SetRow(FindScope, stack ? 2 : 1);
        FindScope.TextWrapping = stack ? TextWrapping.Wrap : TextWrapping.NoWrap;
        FindCount.TextTrimming = TextTrimming.CharacterEllipsis;
    }

    private void SetupFind()
    {
        if (Splits) SizeChanged += (_, args) => FitFind(args.NewSize.Width);
        Describe(FindPrevious, Strings.FindEarlier);
        Describe(FindNext, Strings.FindLater);
        Describe(FindDismiss, Strings.CloseFind);
        FindBox.PlaceholderText = Strings.Find;
        FindScope.Text = Strings.FindScreen;
        AutomationProperties.SetName(FindBox, Strings.Find);
        AutomationProperties.SetLiveSetting(FindCount, AutomationLiveSetting.Polite);
        findItem.Click += (_, _) => menuAction = "find";
        menu.Items.Add(findItem);
        FindPrevious.Click += (_, _) => StepFind(false);
        FindNext.Click += (_, _) => StepFind(true);
        FindDismiss.Click += (_, _) => CloseFind(true);
        FindBox.TextCompositionStarted += (_, _) => findComposing = true;
        FindBox.TextCompositionEnded += (_, _) => findComposing = false;
        FindBox.TextChanged += (_, _) => { if (Finding) SubmitFind(); };
        FindBar.KeyDown += FindKey;
        SizeChanged += (_, e) => FindBar.Width = Math.Clamp(e.NewSize.Width - 32, 0, 380);
    }

    internal void UpdateFind()
    {
        var visible = CanFind ? Visibility.Visible : Visibility.Collapsed;
        findItem.Visibility = visible;
        if (Finding && !CanFind) CloseFind(false);
    }

    internal void OpenFind()
    {
        if (!CanFind || window.SidebarOpen || modal || pendingPaste != null || host.Closing) return;
        if (!Finding)
        {
            SetFocus(false);
            FindBar.Visibility = Visibility.Visible;
            FindBar.UpdateLayout();
            PlaceStrip();
            SubmitFind();
        }
        FindBox.Focus(FocusState.Programmatic);
        FindBox.SelectAll();
    }

    private void SubmitFind()
    {
        FindCount.Text = "";
        AutomationProperties.SetName(FindCount, "");
        FindPrevious.IsEnabled = FindNext.IsEnabled = false;
        var remote = current?.Remote;
        if (!host.SendTracked("find", bound, new()
        {
            ["text"] = FindBox.Text,
            ["attempt"] = remote?.Attempt ?? 0,
            ["paneSample"] = remote?.PaneSample ?? 0
        }, result =>
        {
            if (Finding && result.Number("id") == findQuery && !result.Ok()) CloseFind(true);
        }, out findQuery)) CloseFind(true);
    }

    // Let the editor and text services see candidate selection and dismissal first.
    private void FindKey(object sender, KeyRoutedEventArgs e)
    {
        const VirtualKey ImeProcessKey = (VirtualKey)0xE5;
        if (!Finding || e.Handled || findComposing || e.OriginalKey == ImeProcessKey) return;
        if (e.Key == VirtualKey.Escape)
        {
            e.Handled = true;
            window.ClaimShortcut(27);
            if (!e.KeyStatus.WasKeyDown) CloseFind(true);
        }
        else if (e.Key == VirtualKey.Enter && FindBox.FocusState != FocusState.Unfocused)
        {
            e.Handled = true;
            bool newer = (InputKeyboardSource.GetKeyStateForCurrentThread(VirtualKey.Shift) & CoreVirtualKeyStates.Down) != 0;
            StepFind(newer);
        }
    }

    private void StepFind(bool newer)
    {
        if (!Finding || !CanFind || FindBox.Text.Length == 0) return;
        host.Send("findStep", bound, new() { ["query"] = findQuery, ["newer"] = newer }, _ => { });
    }

    internal void CloseFind(bool restore, bool notify = true)
    {
        if (!Finding) return;
        FindBar.Visibility = Visibility.Collapsed;
        PlaceStrip();
        if (notify && findQuery != 0)
            host.Send("findClose", bound, new() { ["query"] = findQuery }, _ => { });
        findQuery = 0;
        findComposing = false;
        FindBox.Text = "";
        FindScope.Visibility = Visibility.Collapsed;
        if (restore) FocusTerminal();
    }

    private void FindEvent(ulong view, JsonElement value)
    {
        if (!Finding || view != bound || value.Number("query") != findQuery) return;
        if (value.Flag("closed")) { CloseFind(false, false); return; }
        FindScope.Visibility = value.Flag("screenOnly") ? Visibility.Visible : Visibility.Collapsed;
        if (value.Flag("pending") || FindBox.Text.Length == 0) return;
        int current = value.Int("current"), total = value.Int("total");
        FindPrevious.IsEnabled = FindNext.IsEnabled = total > 0;
        var error = value.Str("error");
        FindCount.Text = error switch
        {
            "limit" => Strings.FindLimit,
            "" => $"{current}/{total}",
            _ => Strings.FindFailed
        };
        AutomationProperties.SetName(FindCount, error == "" ? Strings.MatchCount(current, total) : FindCount.Text);
        var peer = FrameworkElementAutomationPeer.FromElement(FindCount) ?? FrameworkElementAutomationPeer.CreatePeerForElement(FindCount);
        peer?.RaiseAutomationEvent(AutomationEvents.LiveRegionChanged);
    }
}
