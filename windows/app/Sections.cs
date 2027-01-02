// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private readonly Dictionary<string, string> groupNames = [];
    private readonly Dictionary<string, (Button Button, TextBlock Name, TextBlock Count, FontIcon Arrow)> headings = [];
    private readonly HashSet<string> folded = [];
    private readonly TabList tabs = new();
    private readonly Dictionary<ulong, string> sectionHosts = [];
    private readonly List<string> remoteOnly = [];
    private string SectionOf(SessionRow row) => sectionHosts.GetValueOrDefault(row.Id, row.GroupId);

    private void Sections(JsonElement value)
    {
        if (value.ValueKind != JsonValueKind.Array) return;
        groupNames.Clear();
        remoteGroups.Clear();
        sectionHosts.Clear();
        remoteOnly.Clear();
        var ordered = new List<SessionRow>();
        foreach (var section in value.EnumerateArray())
        {
            var id = section.Str("host");
            groupNames[id] = section.Str("name");
            if (tmuxEnabled && section.Field("remote") is { ValueKind: JsonValueKind.Object } remote)
                remoteGroups[id] = new(remote.Number("view"), remote.Number("attempt"),
                    remote.Number("generation"), remote.Str("state"), remote.Int("count", -1));
            if (section.Field("views") is not { ValueKind: JsonValueKind.Array } views) continue;
            if (views.GetArrayLength() == 0 && remoteGroups.ContainsKey(id)) remoteOnly.Add(id);
            foreach (var view in views.EnumerateArray())
                if (view.ValueKind == JsonValueKind.Number && view.TryGetUInt64(out ulong number) &&
                    sectionHosts.TryAdd(number, id) && FindSession(number) is { } row)
                    ordered.Add(row);
        }
        // Keep pending opens and undo slots until their own result arrives.
        var positions = sessions.Select((row, index) => (row, index)).Where(p => ordered.Contains(p.row)).ToArray();
        for (int i = 0; i < positions.Length; ++i) sessions[positions[i].index] = ordered[i];
        ArrangeRows();
        // A rename can arrive without a new remote catalog. Leave the focused row in place.
        foreach (var pane in panes) pane.Chooser?.RefreshHeading();
        browser?.RefreshHeading();
    }

    private readonly HashSet<ulong> foldedTabs = [];

    private void ToggleTab(ulong first)
    {
        if (!foldedTabs.Remove(first)) foldedTabs.Add(first);
        ArrangeRows();
        FocusTerminal();
    }

    internal static JsonObject PaneLabel(SessionRow row) => new()
    {
        ["view"] = row.Id, ["title"] = row.Caption, ["hostId"] = row.GroupId,
        ["host"] = row.Remote?.Target.Label, ["user"] = row.Remote?.Target.User, ["mark"] = row.Mark
    };

    private HashSet<ulong> TabRows()
    {
        var hidden = new HashSet<ulong>();
        var seen = new HashSet<ulong>();
        foreach (var item in sessions)
        {
            if (item.Hidden) continue;
            if (tabs.Get(item.Id) is not { Views.Length: > 1 } tab)
            {
                item.TabPosition(false, false, false, default);
                continue;
            }
            if (!seen.Add(tab.First)) continue;
            var members = tab.Views.Select(FindSession).OfType<SessionRow>().Where(Alive).ToArray();
            bool fold = foldedTabs.Contains(tab.First) && members.Length > 1;
            var result = Native.Layout(new()
            {
                ["ask"] = "tabRows", ["rows"] = new JsonArray([.. members.Select(PaneLabel)]),
                ["folded"] = fold, ["current"] = current?.Id, ["zoom"] = tab.Zoom
            }).Field("rows");
            if (result.ValueKind != JsonValueKind.Array) continue;
            hidden.UnionWith(members.Select(r => r.Id));
            int i = 0;
            foreach (var entry in result.EnumerateArray())
            {
                ulong id = entry.Number("view");
                hidden.Remove(id);
                FindSession(id)?.TabPosition(i == 0, i == result.GetArrayLength() - 1, fold, entry);
                ++i;
            }
        }
        foldedTabs.IntersectWith(seen);
        return hidden;
    }

    private void ArrangeRows()
    {
        int index = 0;
        void Place(UIElement item)
        {
            if (index >= Rows.Children.Count || !ReferenceEquals(Rows.Children[index], item))
            {
                Rows.Children.Remove(item);
                Rows.Children.Insert(index, item);
            }
            ++index;
        }
        var hidden = Splits ? TabRows() : null;
        var groups = sessions.Where(r => !r.Hidden).ToLookup(SectionOf);
        foreach (string id in groups.Select(g => g.Key).Concat(remoteOnly.Where(id => !groups.Contains(id))))
        {
            var group = groups[id];
            if (!headings.TryGetValue(id, out var header))
            {
                var line = new Grid { Margin = new Thickness(10, 0, 8, 0), ColumnSpacing = 12 };
                foreach (var width in new[] { new GridLength(16), new GridLength(1, GridUnitType.Star), GridLength.Auto, GridLength.Auto })
                    line.ColumnDefinitions.Add(new ColumnDefinition { Width = width });
                header = (new Button { Content = line, Style = StyleFor("Quiet"), MinHeight = 28, Margin = new Thickness(4, 0, 4, 0) },
                    new TextBlock { Style = StyleFor("Subtle"), TextTrimming = TextTrimming.CharacterEllipsis },
                    new TextBlock { Style = StyleFor("Subtle") }, new FontIcon { FontSize = 10 });
                line.Children.Add(new ContentControl { Style = StyleFor(id == "" ? "ConsoleIcon" : "HostIcon"), Width = 16, Height = 16 });
                foreach (var item in new FrameworkElement[] { header.Name, header.Count, header.Arrow })
                {
                    Grid.SetColumn(item, line.Children.Count);
                    line.Children.Add(item);
                }
                header.Button.Click += (_, _) =>
                {
                    if (!folded.Remove(id)) folded.Add(id);
                    ArrangeRows();
                };
                headings.Add(id, header);
            }
            bool fold = folded.Contains(id);
            string label = id == "" ? Strings.Local :
                sessions.Find(r => r.GroupId == id)?.Remote?.Target.GroupLabel(groupNames)
                    ?? groupNames.GetValueOrDefault(id, Strings.UnavailableHost);
            header.Name.Text = label;
            header.Count.Text = fold ? (group.Any(r => r.NeedsAttention) ? "▪ " : "") + group.Count() : "";
            header.Arrow.Glyph = fold ? "\uE76C" : "\uE70D";
            AutomationProperties.SetName(header.Button, label + " " + header.Count.Text);
            Place(header.Button);
            var footer = RemoteFooter(id, sessions.Where(r => !r.Hidden && r.GroupId == id));
            foreach (var row in group)
            {
                row.Visibility = fold || hidden?.Contains(row.Id) == true ? Visibility.Collapsed : Visibility.Visible;
                row.EnableRemoteList(GroupSource(row.GroupId) != null);
                var login = row.Remote;
                row.SetManagedSession(allowRename && login is { Command: 0, Stage: "ready", Target.Tmux: true } &&
                    login.HasList(login.Attempt) && !openingRemote.ContainsKey(row.GroupId)
                    ? login.Catalog.Managed(login.Catalog.OwnToken) : null);
                Place(row);
            }
            if (!fold && footer != null) Place(footer);
        }
        while (Rows.Children.Count > index) Rows.Children.RemoveAt(index);
        foreach (var id in headings.Keys.Where(id => !remoteOnly.Contains(id) && !sessions.Any(r => SectionOf(r) == id)).ToArray())
        {
            headings.Remove(id);
            remoteFooters.Remove(id);
            folded.Remove(id);
        }
        SyncRemoteFlyout();
    }
}
