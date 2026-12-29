// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Globalization;
using System.Text.Json;

namespace MokeTerminal;

internal static partial class Strings
{
    private static readonly bool Zh = CultureInfo.CurrentUICulture.TwoLetterISOLanguageName == "zh";
    internal static string Language => Zh ? "zh" : "en";
    internal static string Terminal => Zh ? "终端" : "Terminal";
    internal static string Output => Zh ? "终端内容" : "Terminal output";
    internal static string Copy => Zh ? "复制" : "Copy";
    internal static string Paste => Zh ? "粘贴" : "Paste";
    internal static string PasteLines(int count) => Zh ? $"粘贴 {count} 行文本？" :
        count == 1 ? "Paste 1 line of text?" : $"Paste {count} lines of text?";
    internal static string PasteWarning => Zh ? "当前程序会逐行执行粘贴的内容。" :
        "The current program will run the pasted text line by line.";
    internal static string Upload => Zh ? "上传" : "Upload";
    internal static string UploadTo(string host) => Zh ? $"上传到 {host}" : $"Upload to {host}";
    internal static string AskUpload(string host) => UploadTo(host) + (Zh ? "？" : "?");
    internal static string FileCount(int count, long bytes) => (Zh ? $"{count} 个文件，共 " : count == 1 ? "1 file, " : $"{count} files, ") + FileSize(bytes);
    internal static string MoreFiles(int count) => Zh ? $"… 另有 {count} 个文件" : count == 1 ? "… 1 more file" : $"… {count} more files";
    internal static string PreparingUpload => Zh ? "正在准备上传" : "Preparing the upload";
    // The width stays while the number grows.
    internal static string Uploading(int count, string name, int percent) =>
        (Zh ? count == 1 ? $"正在上传 {name}" : $"正在上传 {count} 个文件" : count == 1 ? $"Uploading {name}" : $"Uploading {count} files") +
        " · " + Math.Min(percent, 100).ToString().PadLeft(3, '\u2007') + "%";
    internal static string Uploaded(int count) => Zh ? "已上传，未插入路径。" :
        count == 1 ? "Uploaded. The path wasn't inserted." : "Uploaded. The paths weren't inserted.";
    internal static string InsertPath(int count) => Zh ? "插入路径" : count == 1 ? "Insert path" : "Insert paths";
    internal static string FileSize(long bytes)
    {
        string[] units = ["B", "KB", "MB", "GB", "TB"];
        double size = bytes;
        int unit = 0;
        for (; size >= 1000 && unit < units.Length - 1; ++unit) size /= 1024;
        return size.ToString(unit == 0 || size >= 100 ? "0" : "0.0", CultureInfo.CurrentCulture) + " " + units[unit];
    }
    internal static string PasteMore(int count) => Zh ? $"… 另有 {count} 行" :
        count == 1 ? "… 1 more line" : $"… {count} more lines";
    internal static string SelectAll => Zh ? "全选" : "Select all";
    internal static string Sessions => Zh ? "会话" : "Sessions";
    internal static string Collapse => Zh ? "收起侧栏" : "Collapse sidebar";
    internal static string Expand => Zh ? "展开侧栏" : "Expand sidebar";
    internal static string Attention(int count) => Zh ? $"{count} 个会话需要处理" :
        count == 1 ? "1 session needs attention" : $"{count} sessions need attention";
    internal static string New(string name) => Zh ? $"新建 {name}".TrimEnd() : $"New {name}".TrimEnd();
    internal static string Shells => Zh ? "新建会话菜单" : "New session menu";
    internal static string Default => Zh ? "默认" : "Default";
    internal static string SetDefault => Zh ? "设为默认" : "Set as default";
    internal static string Rename => Zh ? "修改标题" : "Edit title";
    internal static string Duplicate => Zh ? "复制会话" : "Duplicate session";
    internal static string CloseSession => Zh ? "关闭会话" : "Close session";
    internal static string ConfirmSession => Zh ? "关闭此会话？" : "Close this session?";
    internal static string ConfirmWindow => Zh ? "关闭窗口？" : "Close window?";
    internal static string Running(string name) => Zh ? $"{name} 正在运行，关闭后将被终止。" : $"{name} is running and will be terminated.";
    internal static string RunningCount(int count) => Zh ? $"{count} 个会话中有程序正在运行，关闭后将被终止。" :
        count == 1 ? "A program is running in one session and will be terminated." :
        $"Programs are running in {count} sessions and will be terminated.";
    internal static string Unknown => Zh ? "无法确认是否有程序在运行。" : "Couldn't confirm whether a program is running.";
    internal static string Close => Zh ? "关闭" : "Close";
    internal static string Cancel => Zh ? "取消" : "Cancel";
    internal static string Undo => Zh ? "撤销" : "Undo";
    internal static string Closed(string name) => Zh ? $"已关闭 {name}" : $"Closed {name}";
    internal static string Missing(string name, string actual) => Zh ? $"未找到 {name}，已打开 {actual}。" : $"{name} wasn't found. Opened {actual}.";
    internal static string ChangeDefault => Zh ? "更改默认" : "Change default";
    internal static string Ended(string name) => Zh ? $"{name} 已结束。" : $"{name} has exited.";
    internal static string Restart => Zh ? "重新启动" : "Restart";
    internal static string Clean => Zh ? "不加载配置文件启动" : "Start without a profile";
    internal static string Retry => Zh ? "重试" : "Retry";
    internal static string Details => Zh ? "详情" : "Details";
    internal static string Failed(string name, string reason) =>
        (Zh ? $"无法启动 {name}。" : $"Couldn't start {name}. ") + (reason switch
        {
            "missing" => Zh ? "未找到程序。" : "Program not found.",
            "denied" => Zh ? "没有运行权限。" : "Access denied.",
            "blocked" => Zh ? "系统已阻止运行。" : "The system blocked the program.",
            _ => Zh ? "请检查程序和起始目录。" : "Check the program and starting folder."
        });
    internal static string Help(string reason) => reason switch
    {
        "missing" => Zh ? "请检查程序是否已安装。" : "Check that the program is installed.",
        "denied" or "blocked" => Zh ? "请检查程序的运行权限。" : "Check permission to run the program.",
        _ => Zh ? "暂无其他错误信息。" : "No additional error information is available."
    };
    internal static string Concerning(string subject, string message) => Zh ? $"{subject}：{message}" : $"{subject}: {message}";
    internal static string HideDetails => Zh ? "收起" : "Hide details";
    internal static string ErrorNumber(string code) => Zh ? $"系统错误 {code}" : $"System error {code}";
    internal static string Settings => Zh ? "设置" : "Settings";
    internal static string Appearance => Zh ? "外观" : "Appearance";
    internal static string Input => Zh ? "终端与输入" : "Terminal and input";
    internal static string Preview => Zh ? "终端预览" : "Terminal preview";
    internal static string Interface => Zh ? "界面" : "Interface";
    internal static string Theme => Zh ? "主题" : "Theme";
    internal static string[] Themes => Zh ? ["跟随系统", "浅色", "深色"] : ["System", "Light", "Dark"];
    internal static string ColorScheme => Zh ? "配色" : "Color scheme";
    internal static string MoreSchemes => Zh ? "更多（仅深色）" : "More (dark only)";
    internal static string LightScheme(string name) => Zh ? $"浅色主题使用 {name}。" : $"The light theme uses {name}.";
    internal static string SystemColors => Zh ? "系统对比度主题已开启，终端使用系统颜色。" : "A Windows contrast theme is on. Terminals use its colors.";
    internal static string HighContrast => Zh ? "高对比度" : "High contrast";
    internal static string SystemHighContrast => Zh ? "系统已开启高对比度。" : "High contrast is on in Windows.";
    internal static string Transparency => Zh ? "透明效果" : "Transparency effects";
    internal static string TerminalTransparent => Zh ? "终端背景透明" : "Transparent terminal background";
    internal static string Opacity => Zh ? "不透明度" : "Opacity";
    internal static string NoTransparency => Zh ? "系统已关闭透明效果。" : "Transparency is off in Windows.";
    internal static string Typography => Zh ? "排版" : "Typography";
    internal static string FontSize => Zh ? "字号" : "Font size";
    internal static string Scrolling => Zh ? "输入与滚动" : "Input and scrolling";
    internal static string RightClick => Zh ? "右键" : "Right-click";
    internal static string OpenMenu => Zh ? "打开菜单" : "Open menu";
    internal static string CopyOrPaste => Zh ? "复制或粘贴" : "Copy or paste";
    internal static string RightClickHint => Zh ? "按住 Shift 右键单击可打开菜单。程序启用鼠标模式时，右键单击发送给程序。" :
        "Shift+right-click opens the menu. Programs that capture the mouse receive regular right-clicks.";
    internal static string CopyOnSelect => Zh ? "选中即复制" : "Copy on selection";
    internal static string TmuxScroll => Zh ? "tmux 滚屏" : "tmux scrolling";
    internal static string TmuxScrollHint => Zh ? "滚动查看 tmux 历史。会更改服务器上 tmux 的鼠标模式与默认滚轮绑定，对其他连接同样生效。" :
        "Scroll to view tmux history. Changes tmux mouse mode and default wheel bindings on the server, which affects other connections.";
    internal static string DefaultShell => Zh ? "默认打开" : "Open by default";
    internal static string DefaultHint => Zh ? "「+」和 Ctrl+Shift+T 打开此项。启动时无会话可恢复，也会打开此项。" : "Used for +, Ctrl+Shift+T and startup when there are no sessions to restore.";
    internal static string Auto(string name) => name.Length == 0 ? (Zh ? "自动" : "Automatic") :
        Zh ? $"自动（{name}）" : $"Automatic ({name})";
    internal static string Unavailable => Zh ? "未找到" : "Not found";
    internal static string StartAt => Zh ? "新会话的起始目录" : "Starting folder for new sessions";
    internal static string[] Folders => Zh ? ["当前会话的目录", "主目录"] : ["Current session's folder", "Home folder"];
    internal static string RestoreWindow => Zh ? "恢复上次的窗口" : "Restore previous window";
    internal static string NotConnected => Zh ? "未连接" : "Not connected";
    internal static string UnavailableHost => Zh ? "主机不可用" : "Unavailable host";
    internal static string ManualShell => Zh ? "请手动打开此启动项。" : "Open this custom profile manually.";
    internal static string Ask => Zh ? "关闭前询问" : "Ask before closing";
    internal static string On => Zh ? "开" : "On";
    internal static string Off => Zh ? "关" : "Off";

    // For a code without a text of its own.
    internal static string OperationFailed => Zh ? "操作失败。" : "Operation failed.";
    internal static string Notice(string place, string code) => HostError(place + "." + code);
    internal static string CheckAccess
    {
        get
        {
            string folder = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), ".moke");
            return Zh ? $"请在目录属性的「安全」中检查可访问的用户：{folder}" :
                $"Check who has access under Security in the folder properties: {folder}";
        }
    }

    internal static string Detail(JsonElement state, int elapsed)
    {
        if (state.Str("source") == "saved" && state.Str("stage") is "connecting" or "trust" or "login" or "asking" or "opening")
            return LoginStage(state.Str("stage"));
        if (state.Str("message") is { Length: > 0 } text) return text;
        var program = state.Str("program");
        var seconds = (long)state.Int("seconds") + elapsed;
        string duration = seconds < 60 ? (Zh ? $"{seconds} 秒" : $"{seconds} s") :
            seconds < 3600 ? (Zh ? $"{seconds / 60} 分钟" : $"{seconds / 60} min") :
            Zh ? $"{seconds / 3600} 小时" : $"{seconds / 3600} h";
        string detail = state.Str("detail") switch
        {
            "running" => $"{program} · {duration}",
            "fullScreen" => program,
            "working" when state.Field("percent").ValueKind == JsonValueKind.Number => $"{state.Int("percent")}%",
            "working" => program,
            "blocked" => Zh ? "需要处理" : "Needs attention",
            "permission" => Zh ? "等待授权" : "Waiting for permission",
            "answer" => Zh ? "等待回答" : "Waiting for an answer",
            "login" => Zh ? "等待登录" : "Waiting for login",
            "bell" => Zh ? "响铃" : "Bell",
            "notification" => Zh ? "通知" : "Notification",
            "done" => Zh ? $"已完成 · {duration}前" : $"Done · {duration} ago",
            "finished" => Zh ? "命令已结束" : "Command finished",
            "failed" when state.Field("exitCode").ValueKind == JsonValueKind.Number =>
                Zh ? $"失败 · 退出码 {state.Field("exitCode")}" : $"Failed · exit code {state.Field("exitCode")}",
            "failed" => Zh ? "失败" : "Failed",
            "disconnected" => Zh ? "已断开" : "Disconnected",
            "ended" => Zh ? "已结束" : "Ended",
            _ => ""
        };
        if (detail.Length != 0) return detail;
        return state.Str("idle") is { Length: > 0 } idle ? idle : state.Str("directory");
    }
}
