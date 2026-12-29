// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private OpenChoice defaultId = OpenChoice.Shell(""), savedDefault = OpenChoice.Shell("");
    private readonly List<OpenChoice?> defaultChoices = [];

    // Unknown until the first list arrives. The worker then reports a missing host.
    private bool DefaultDeleted => defaultId.Source == "saved" && savedHosts?.Exists(h => h.Id == defaultId.Key) == false;

    // A saved host that leads to the same place is listed instead of the alias.
    private bool IsDefault(RemoteHost host) => OpenChoice.For(host) == defaultId ||
        !host.Config && defaultId.Source == "config" && host.Aliases.Split(", ").Contains(defaultId.Key);

    private RemoteHost? DefaultHost()
    {
        if (defaultId.Source == "shell") return null;
        var known = configuration.Find(IsDefault) ?? savedHosts?.Find(IsDefault);
        // This label is provisional. The native worker resolves the current
        // card before a new connection can present any login questions.
        var label = known?.Label ?? (defaultId.Source == "config" ? defaultId.Key : Strings.UnavailableHost);
        return new RemoteHost(known?.Id ?? defaultId.Key, "", label, "", "", 0, "", 0)
        {
            Source = known?.Source ?? defaultId.Source, Lookup = defaultId, Tmux = known?.Tmux ?? false
        };
    }

    private void SetDefault(string id) => SetDefault(OpenChoice.Shell(id));

    private void SetDefault(OpenChoice id)
    {
        if (loading || host.Closing) return;
        defaultId = id;
        defaultPending = true;
        long revision = ++defaultRevision;
        Save("defaultShell", id.Patch(), ok =>
        {
            if (host.Closing) return;
            if (ok && revision > savedRevision)
            {
                savedDefault = id;
                savedRevision = revision;
            }
            if (revision == defaultRevision) defaultPending = false;
            if (defaultPending || (revision < defaultRevision && (!ok || revision < savedRevision))) return;
            defaultId = savedDefault;
            long displayedRevision = defaultRevision;
            // Rebuild outside SelectionChanged even on synchronous rejection.
            DispatcherQueue.TryEnqueue(() =>
            {
                if (host.Closing || displayedRevision != defaultRevision) return;
                UpdateDefault();
                RefreshShells();
                if (browsing) DrawCards();
                if (remoteEnabled && !hostWrite && !editingHost) ReadHosts();
            });
        });
    }

    private void UpdateDefault()
    {
        bool wasLoading = loading;
        loading = true;
        shellChoice.Items.Clear();
        defaultChoices.Clear();
        void Entry(string text, OpenChoice? choice = null, bool enabled = true)
        {
            shellChoice.Items.Add(new ComboBoxItem { Content = text, IsEnabled = enabled && choice != null });
            defaultChoices.Add(choice);
        }
        var auto = shells.Find(s => s.Id == catalog.Str("automatic")).Name ?? "";
        Entry(Strings.Auto(auto), OpenChoice.Shell(""));
        if (shells.Count > 0) Entry(Strings.LocalShells);
        foreach (var shell in shells) Entry(shell.Name, OpenChoice.Shell(shell.Id));
        var hosts = (savedHosts ?? []).Concat(configuration.Where(h => !h.Hidden || OpenChoice.For(h) == defaultId)).ToList();
        if (hosts.Count != 0) Entry(Strings.Hosts);
        foreach (var h in hosts)
            Entry(h.Config ? $"{h.Label} · {Strings.Configuration}" : h.Label, OpenChoice.For(h), h.CanConnect);
        int selected = defaultChoices.IndexOf(hosts.Find(IsDefault) is { } listed ? OpenChoice.For(listed) : defaultId);
        if (selected < 0)
        {
            selected = defaultChoices.Count;
            Entry(DefaultHost()?.Label ?? Strings.Unavailable, defaultId, false);
        }
        shellChoice.SelectedIndex = selected;
        loading = wasLoading;
        string name = (DefaultDeleted ? null : DefaultHost()?.Label) ?? shells.Find(s => s.Id == catalog.Str("default")).Name ?? auto;
        Describe(Add, Strings.New(name));
    }
}

internal static partial class Strings
{
    internal static string DefaultDeleted(string opened) => Zh ? $"默认主机已删除，已打开 {opened}。" :
        $"The default host was deleted. Opened {opened}.";
    internal static string LocalShells => Zh ? "本机 Shell" : "Local shells";
    internal static string MissingAlias(string alias) => Zh ? $"SSH 配置中未找到「{alias}」。" :
        $"“{alias}” wasn't found in the SSH configuration.";
}
