// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

using Microsoft.Win32;

namespace MokeTerminal;

// The menu belongs to the copy named in the command, including a portable copy.
internal static class FolderMenu
{
    private static readonly (string Place, string Argument)[] Items = [
        ("Directory", "%1"), (@"Directory\Background", "%V"), ("Drive", "%1"), ("DesktopBackground", "%V")
    ];

    private static string Key(string place) => $@"Software\Classes\{place}\shell\{Program.ApplicationId}";
    private static string Icon => $"\"{Environment.ProcessPath}\"";
    private static string Command(string argument) => $"{Icon} \"{argument}\\.\"";

    private static bool Owns(string key, string argument)
    {
        using var entry = Registry.CurrentUser.OpenSubKey(key + @"\command");
        return string.Equals(entry?.GetValue("") as string, Command(argument), StringComparison.OrdinalIgnoreCase);
    }

    internal static bool Enabled()
    {
        try { return Items.All(item => Owns(Key(item.Place), item.Argument)); }
        catch (Exception) { return false; }
    }

    internal static bool Set(bool enabled)
    {
        try
        {
            foreach (var (place, argument) in Items)
            {
                string key = Key(place);
                if (enabled)
                {
                    using var entry = Registry.CurrentUser.CreateSubKey(key);
                    entry.SetValue("", Strings.OpenDirectory);
                    entry.SetValue("Icon", Icon);
                    entry.SetValue("MultiSelectModel", "Single");
                    using var verb = entry.CreateSubKey("command");
                    verb.SetValue("", Command(argument));
                }
                else if (Owns(key, argument)) Registry.CurrentUser.DeleteSubKeyTree(key, false);
            }
            Native.SHChangeNotify(0x08000000, 0, 0, 0);
            return true;
        }
        catch (Exception) { return false; }
    }
}
