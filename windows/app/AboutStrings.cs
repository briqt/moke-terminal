// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

namespace MokeTerminal;

internal static partial class Strings
{
    internal static string About => Zh ? "关于" : "About";
    internal static string Homepage => Zh ? "项目主页" : "Project homepage";
    internal static string Releases => Zh ? "更新日志" : "Changelog";
    internal static string Licenses => Zh ? "许可证" : "Licenses";
    internal static string Notices => Zh ? "第三方许可证" : "Third-party licenses";
    internal static string LicenseError => Zh ? "无法读取许可证。" : "Couldn't read the license.";
    internal static string Crashes => Zh ? "崩溃记录" : "Crash reports";
    internal static string CrashDetected => Zh ? "上次运行时意外退出。" : "The app closed unexpectedly last time.";
    internal static string ViewReport => Zh ? "查看记录" : "View report";
    internal static string NoReports => Zh ? "暂无记录" : "No reports";
    internal static string ReadReportsError => Zh ? "无法读取崩溃记录。" : "Couldn't read crash reports.";
    internal static string DeleteReport => Zh ? "删除此记录？" : "Delete this report?";
    internal static string DeleteReportError => Zh ? "无法删除记录。" : "Couldn't delete the report.";
    internal static string SaveReportError => Zh ? "无法保存记录。" : "Couldn't save the report.";
    internal static string ReportSaved => Zh ? "已保存" : "Saved";
    internal static string ReportCopied => Zh ? "已复制" : "Copied";
}
