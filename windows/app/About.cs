// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Reflection;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;

namespace MokeTerminal;

public sealed partial class MainWindow
{
    private readonly StackPanel about = new();
    private readonly Button aboutButton = new();
    private readonly Border aboutHighlight = new();
    private StackPanel? reports;

    private void ShowAbout(string? reportId)
    {
        if (reports == null)
        {
            const string project = "https://github.com/briqt/moke-terminal";
            var version = typeof(App).Assembly.GetCustomAttribute<AssemblyInformationalVersionAttribute>()
                ?.InformationalVersion ?? CrashHandling.Version.ToString();
            var product = Group(about, $"Moke Terminal   {version} · {CrashHandling.Architecture}");
            product.Children.Add(new HyperlinkButton { Content = Strings.Homepage, NavigateUri = new Uri(project) });
            product.Children.Add(new HyperlinkButton { Content = Strings.Releases, NavigateUri = new Uri(project + "/releases") });
            reports = Group(about, Strings.Crashes);
            var licenses = Group(about, Strings.Licenses);
            licenses.Children.Add(LicensePanel(false));
            licenses.Children.Add(LicensePanel(true));
        }
        ClearError("crash");
        LoadReports(reportId);
    }

    private static Expander LicensePanel(bool thirdParty)
    {
        string label = thirdParty ? Strings.Notices : "GPL-3.0-or-later";
        var panel = new Expander
        {
            Header = label, HorizontalAlignment = HorizontalAlignment.Stretch,
            HorizontalContentAlignment = HorizontalAlignment.Stretch
        };
        AutomationProperties.SetAutomationId(panel, thirdParty ? "ThirdPartyLicenses" : "ProjectLicense");
        panel.Expanding += async (_, _) =>
        {
            if (panel.Content != null) return;
            var body = new StackPanel { Spacing = 8 };
            panel.Content = body;
            var text = new TextBox
            {
                IsReadOnly = true, AcceptsReturn = true,
                TextWrapping = TextWrapping.Wrap, MaxHeight = 320
            };
            ScrollViewer.SetVerticalScrollBarVisibility(text, ScrollBarVisibility.Auto);
            AutomationProperties.SetName(text, label);
            body.Children.Add(text);
            string root = AppContext.BaseDirectory;
            try
            {
                if (!thirdParty)
                {
                    text.Text = await File.ReadAllTextAsync(Path.Combine(root, "LICENSE"));
                    return;
                }
                // Use the package's notices, including the separately staged console.
                var files = await Task.Run(() =>
                {
                    var paths = new List<string>();
                    try
                    {
                        paths.AddRange(Directory.GetFiles(Path.Combine(root, "licenses"), "*.txt")
                            .Where(f => !Path.GetFileName(f).Equals("project.txt", StringComparison.OrdinalIgnoreCase))
                            .OrderBy(f => f, StringComparer.OrdinalIgnoreCase));
                    }
                    catch (Exception error) when (error is IOException or UnauthorizedAccessException)
                    {
                        // The console is staged separately from the other components.
                    }
                    string console = Path.Combine(root, "conpty", "LICENSE.txt");
                    if (File.Exists(console)) paths.Add(console);
                    return paths;
                });
                if (files.Count == 0)
                {
                    text.Text = Strings.LicenseError;
                    return;
                }
                var choice = new ComboBox { HorizontalAlignment = HorizontalAlignment.Stretch };
                AutomationProperties.SetName(choice, label);
                foreach (string file in files) choice.Items.Add(Path.GetRelativePath(root, file));
                body.Children.Insert(0, choice);
                choice.SelectionChanged += async (_, _) =>
                {
                    int index = choice.SelectedIndex;
                    if (index < 0) return;
                    text.Text = "";
                    string content;
                    try { content = await File.ReadAllTextAsync(files[index]); }
                    catch (Exception) { content = Strings.LicenseError; }
                    if (choice.SelectedIndex == index) text.Text = content;
                };
                choice.SelectedIndex = 0;
            }
            catch (Exception) { text.Text = Strings.LicenseError; }
        };
        return panel;
    }
}
