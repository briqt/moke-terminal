// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private OpenChoice defaultId = OpenChoice.Shell(""), savedDefault = OpenChoice.Shell("");
    private readonly List<OpenChoice?> defaultChoices = [];

    // What a saved default host was called when it was last listed.
    private string defaultHostName = "";

    // The worker reports a missing host before the first list arrives.
    private bool DefaultGone => defaultId.Gone(listError == "" ? savedHosts : null, configError == "" ? configuration : null);

    private void RememberDefaultName()
    {
        if (loading || defaultPending || defaultId.Source != "saved" ||
            savedHosts?.Find(h => h.Id == defaultId.Key)?.Label is not { } name || name == defaultHostName) return;
        defaultHostName = name;
        Save("defaultHostName", name);
    }

    private RemoteHost? DefaultHost()
    {
        if (defaultId.Source == "shell") return null;
        var known = configuration.Find(defaultId.Names) ?? savedHosts?.Find(defaultId.Names);
        // This label is provisional. The native worker resolves the current
        // card before a new connection can present any login questions.
        var label = known?.Label ?? (defaultId.Source == "config" ? defaultId.Key :
            defaultHostName.Length > 0 ? defaultHostName : Strings.UnavailableHost);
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
        Save("defaultShell", id.Patch(), result =>
        {
            if (host.Closing) return;
            bool ok = result.Ok();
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
                RememberDefaultName();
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
        var hosts = (savedHosts ?? []).Concat(configuration.Where(h => !h.Hidden || defaultId.Names(h))).ToList();
        if (hosts.Count != 0) Entry(Strings.Hosts);
        foreach (var h in hosts)
            Entry(h.Config ? $"{h.Label} · {Strings.Configuration}" : h.Label, OpenChoice.For(h), h.CanConnect);
        int selected = defaultChoices.IndexOf(hosts.Find(defaultId.Names) is { } listed ? OpenChoice.For(listed) : defaultId);
        if (selected < 0)
        {
            selected = defaultChoices.Count;
            // The name that a deleted host had would look like one to choose.
            Entry(defaultId.Source == "saved" && DefaultGone ? Strings.UnavailableHost : DefaultHost()?.Label ?? Strings.Unavailable, defaultId, false);
        }
        shellChoice.SelectedIndex = selected;
        loading = wasLoading;
        string name = (DefaultGone ? null : DefaultHost()?.Label) ?? shells.Find(s => s.Id == catalog.Str("default")).Name ?? auto;
        Describe(Add, Strings.New(name));
    }
}
