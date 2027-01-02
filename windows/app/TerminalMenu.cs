// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json.Nodes;
using Microsoft.UI.Xaml.Controls;
using Windows.Foundation;

namespace MokeTerminal;

public sealed partial class PaneView
{
    private readonly MenuFlyout menu = new();
    private readonly MenuFlyoutItem copy = new() { Text = Strings.Copy };
    private readonly MenuFlyoutItem select = new() { Text = Strings.SelectAll };
    private readonly MenuFlyoutItem paste = new() { Text = Strings.Paste };
    private ulong menuView;
    private string menuAction = "";
    private Action? sessionAction;
    private int baseMenuItems;
    private long menuEpoch;
    private JsonObject? pasteTarget;

    private void SetupMenu()
    {
        select.Click += (_, _) => menuAction = "selectAll";
        copy.Click += (_, _) => menuAction = "copy";
        paste.Click += (_, _) => menuAction = "paste";
        SetupLinkMenu();
        menu.Items.Add(copy);
        menu.Items.Add(paste);
        menu.Items.Add(select);
        SetupFind();
        baseMenuItems = menu.Items.Count;
        menu.Closed += (_, _) =>
        {
            var action = menuAction;
            var session = sessionAction;
            sessionAction = null;
            menuAction = "";
            if (host.Closing || window.SidebarOpen || window.RemoteMenuOpen || modal || offTerminal || menuEpoch != inputEpoch || !CanType) return;
            FocusTerminal();
            if (bound != menuView || current?.Id != menuView) return;
            if (session != null) { session(); return; }
            if (action.Length == 0) return;
            if (action == "find") OpenFind();
            else if (action == "openLink") OpenLink(menuView, menuLink);
            else if (action != "paste")
            {
                var row = current;
                host.Send(action, menuView, action == "copyLink" ? new() { ["url"] = menuLink } : null, result =>
                    window.Report(action is "copy" or "copyLink" ? "copy" : "terminal", result.Str("code"), row));
            }
            else
            {
                // The flyout can close before the terminal regains keyboard focus.
                long epoch = menuEpoch;
                ulong view = menuView;
                var target = pasteTarget;
                void Submit()
                {
                    if (epoch != inputEpoch || view != bound || !active || !focus || !CanType ||
                        window.SidebarOpen || window.RemoteMenuOpen || modal || offTerminal || menu.IsOpen || host.Closing) return;
                    var source = current;
                    host.Send(action, view, target, result => window.Report("paste", result.Str("code"), source,
                        attached: epoch == inputEpoch && view == bound && focus && CanType && !offTerminal));
                }
                if (focus) Submit();
                else DispatcherQueue.TryEnqueue(Submit);
            }
        };
    }

    internal void ShowMenu()
    {
        long epoch = inputEpoch;
        DispatcherQueue.TryEnqueue(() =>
        {
            if (!focus || epoch != inputEpoch || host.Closing || !CanType) return;
            double scale = Panel.XamlRoot.RasterizationScale;
            var status = Native.moke_menu_point(host.Handle, bound, out int x, out int y);
            if (status == Native.Empty) ShowMenu(new Point(Panel.ActualWidth / 2, Panel.ActualHeight / 2));
            else if (host.Check(status)) ShowMenu(new Point(x / scale, y / scale));
        });
    }

    private void ShowMenu(Point point, string link = "", bool opens = false)
    {
        if (!CanType) return;
        bool question = current?.Remote?.ServerQuestion is > 0;
        ShowLink(question ? "" : link, !question && opens);
        select.IsEnabled = !question;
        findItem.IsEnabled = !question;
        menuView = bound;
        menuEpoch = inputEpoch;
        pasteTarget = current?.Remote?.PasteTarget();
        menuAction = "";
        copy.IsEnabled = !question && current?.HasSelection == true;
        sessionAction = null;
        while (menu.Items.Count > baseMenuItems) menu.Items.RemoveAt(menu.Items.Count - 1);
        if (!question)
        {
            TelnetMenu();
            if (current != null) window.PaneActions(menu, current, action => sessionAction = action);
            current?.AddTerminalActions(menu, action => sessionAction = action);
        }
        menu.ShowAt(Panel, point);
    }

    private readonly MenuFlyoutSubItem coding = new() { Text = Strings.Charset };
    private readonly MenuFlyoutSubItem backspace = new() { Text = Strings.Backspace };

    private void TelnetMenu()
    {
        if (menu.Items.Contains(coding))
        {
            menu.Items.Remove(coding);
            menu.Items.Remove(backspace);
        }
        if (current is not { Remote: { Target.Telnet: true } connection } row) return;
        ulong attempt = connection.Attempt;
        string charset = row.State.Str("telnetCharset");
        string erase = row.State.Str("telnetBackspace");
        void Group(MenuFlyoutSubItem group, string selected, params (string Label, string Value)[] choices)
        {
            group.Items.Clear();
            foreach (var (label, value) in choices)
            {
                var item = new ToggleMenuFlyoutItem { Text = label, IsChecked = selected == value };
                item.Click += (_, _) =>
                {
                    if (current != row || connection.Attempt != attempt || !CanType) return;
                    host.Send("telnetCoding", row.Id, new()
                    {
                        ["attempt"] = attempt,
                        ["telnetCharset"] = group == coding ? value : charset,
                        ["telnetBackspace"] = group == backspace ? value : erase
                    });
                };
                group.Items.Add(item);
            }
            menu.Items.Add(group);
        }
        Group(coding, charset, ("UTF-8", "UTF_8"), ("GB18030 / GBK", "GB18030"));
        Group(backspace, erase, (Strings.Del, "DEL"), (Strings.CtrlH, "CTRL_H"));
    }
}
