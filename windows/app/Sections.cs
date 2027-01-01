// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private readonly Dictionary<string, string> groupNames = [];
    private readonly Dictionary<string, (Button Button, TextBlock Name, TextBlock Count, FontIcon Arrow)> headings = [];
    private readonly HashSet<string> folded = [];

    private void Sections(JsonElement value)
    {
        if (value.ValueKind != JsonValueKind.Array) return;
        groupNames.Clear();
        remoteGroups.Clear();
        var ordered = new List<SessionRow>();
        foreach (var section in value.EnumerateArray())
        {
            var id = section.Str("host");
            groupNames[id] = section.Str("name");
            if (tmuxEnabled && section.Field("remote") is { ValueKind: JsonValueKind.Object } remote)
                remoteGroups[id] = new(remote.Number("view"), remote.Number("attempt"),
                    remote.Number("generation"), remote.Str("state"), remote.Int("count", -1));
            if (section.Field("views") is not { ValueKind: JsonValueKind.Array } views) continue;
            foreach (var view in views.EnumerateArray())
                if (view.ValueKind == JsonValueKind.Number && view.TryGetUInt64(out ulong number) &&
                    sessions.Find(s => s.Id == number && s.GroupId == id) is { } row && !ordered.Contains(row))
                    ordered.Add(row);
        }
        // Keep pending opens and undo slots until their own result arrives.
        var positions = sessions.Select((row, index) => (row, index)).Where(p => ordered.Contains(p.row)).ToArray();
        for (int i = 0; i < positions.Length; ++i) sessions[positions[i].index] = ordered[i];
        ArrangeRows();
        // A rename can arrive without a new remote catalog. Leave the focused row in place.
        view.Chooser?.RefreshHeading();
        browser?.RefreshHeading();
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
        foreach (var group in sessions.Where(r => !r.Hidden).GroupBy(r => r.GroupId))
        {
            string id = group.Key;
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
            string label = group.First().Remote?.Target.GroupLabel(groupNames) ?? Strings.Local;
            header.Name.Text = label;
            header.Count.Text = fold ? (group.Any(r => r.NeedsAttention) ? "▪ " : "") + group.Count() : "";
            header.Arrow.Glyph = fold ? "\uE76C" : "\uE70D";
            AutomationProperties.SetName(header.Button, label + " " + header.Count.Text);
            Place(header.Button);
            var footer = RemoteFooter(id, group);
            foreach (var row in group)
            {
                row.Visibility = fold ? Visibility.Collapsed : Visibility.Visible;
                row.EnableRemoteList(footer?.IsEnabled == true);
                var login = row.Remote;
                row.SetManagedSession(allowRename && login is { Command: 0, Stage: "ready", Target.Tmux: true } &&
                    login.HasList(login.Attempt) && !openingRemote.ContainsKey(id)
                    ? login.Catalog.Managed(login.Catalog.OwnToken) : null);
                Place(row);
            }
            if (!fold && footer != null) Place(footer);
        }
        while (Rows.Children.Count > index) Rows.Children.RemoveAt(index);
        foreach (var id in headings.Keys.Where(id => !sessions.Any(r => r.GroupId == id)).ToArray())
        {
            headings.Remove(id);
            remoteFooters.Remove(id);
            folded.Remove(id);
        }
        SyncRemoteFlyout();
    }
}
