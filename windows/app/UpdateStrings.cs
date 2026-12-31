// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

namespace MokeTerminal;

internal static partial class Strings
{
    internal static string Version(string version) => Zh ? $"版本 {version}" : $"Version {version}";
    internal static string CheckUpdates => Zh ? "检查更新" : "Check for updates";
    internal static string CheckingUpdates => Zh ? "正在检查…" : "Checking…";
    internal static string UpToDate(string checkedAt) => Zh ? $"已是最新版本。上次检查：{checkedAt}" : $"Up to date. Last checked: {checkedAt}";
    internal static string NewVersion(string version) => Zh ? $"发现新版本 {version}" : $"New version {version} available";
    internal static string ViewUpdate => Zh ? "查看更新" : "View update";
    internal static string AutoCheck => Zh ? "自动检查更新" : "Check for updates automatically";
    internal static string PreviewUpdates => Zh ? "包含预览版" : "Include pre-releases";
    internal static string UpdateTitle(string version) => Zh ? $"新版 {version}" : $"Update to {version}";
    internal static string UpdateNotes => Zh ? "查看更新说明" : "View release notes";
    internal static string LoadingNotes => Zh ? "正在读取更新说明…" : "Loading release notes…";
    internal static string DownloadPage => Zh ? "前往 GitHub 下载" : "Download from GitHub";
    internal static string UpdateFailed(string version, string current) => Zh
        ? $"未能更新到 {version}，仍在使用 {current}。"
        : $"Couldn't update to {version}. You're still using {current}.";
    internal static string CloseOtherWindows => Zh ? "请先关闭其他 Moke Terminal 窗口。" :
        "Close other Moke Terminal windows first.";
    internal static string NoInstaller(string architecture) => Zh ? $"此版本没有适用于 {architecture} 的安装程序。" :
        $"This release has no installer for {architecture}.";
}
