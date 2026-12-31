// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

namespace MokeTerminal;

internal static partial class Strings
{
    internal static string DefaultGone(OpenChoice choice, string name, string opened)
    {
        if (choice.Source == "config")
            return Zh ? $"默认主机 {choice.Key} 已不在 SSH 配置中，已打开 {opened}。" :
                $"The default host {choice.Key} is no longer in the SSH configuration. Opened {opened}.";
        return Zh ? $"默认主机{(name == "" ? "" : $" {name} ")}已删除，已打开 {opened}。" :
            $"The default host{(name == "" ? "" : " " + name)} was deleted. Opened {opened}.";
    }
    internal static string LocalShells => Zh ? "本机 Shell" : "Local shells";
}
