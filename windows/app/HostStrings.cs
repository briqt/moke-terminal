// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

namespace MokeTerminal;

internal static partial class Strings
{
    internal static string Local => Zh ? "本机" : "Local";
    internal static string Hosts => Zh ? "主机" : "Hosts";
    internal static string MyHosts => Zh ? "我的主机" : "My hosts";
    internal static string Configuration => Zh ? "SSH 配置" : "SSH configuration";
    internal static string SystemConfiguration => Zh ? "系统配置" : "System configuration";
    internal static string NativeClient => Zh ? "需本机 ssh" : "Local ssh required";
    internal static string Unavailable => Zh ? "不可连接" : "Unavailable";
    internal static string Details => Zh ? "详情" : "Details";
    internal static string Omitted => Zh ? "未采用的设置" : "Unused settings";
    internal static string HiddenHosts(int count, bool show) => show
        ? (Zh ? "隐藏代码托管主机" : "Hide code hosts")
        : (Zh ? $"已隐藏 {count} 台代码托管主机" : count == 1 ? "1 code host hidden" : $"{count} code hosts hidden");
    internal static string Represented(int count) => Zh ? $"{count} 台与已保存的主机相同" :
        count == 1 ? "1 matches a saved host" : $"{count} match saved hosts";
    internal static string ConfigurationError(string reason) => reason switch
    {
        "permission" => Zh ? "无法确认 SSH 配置的文件权限。请检查文件及引用。" : "Could not verify permissions. Check the SSH configuration and included files.",
        "too_large" => Zh ? "SSH 配置过大，无法读取。" : "The SSH configuration is too large to read.",
        "unsupported" => Zh ? "部分 SSH 配置无法识别。" : "Some SSH settings are unsupported.",
        "busy" => Zh ? "SSH 配置正在更新，请稍后重试。" : "The SSH configuration is changing. Try again shortly.",
        _ => Zh ? "无法读取 SSH 配置。" : "Could not read the SSH configuration."
    };
    internal static string ShowConfig(int count, bool expanded) => expanded
        ? (Zh ? "收起" : "Collapse") : Zh ? $"显示 {count} 台主机" : $"Show {count} hosts";
    internal static string ConfigReason(string mode, string reason)
    {
        string message = mode == "local" ? (Zh ? "此配置需要在本机终端使用 ssh 连接。" : "Use ssh in a local terminal for this configuration.")
            : (Zh ? "无法使用此配置连接。" : "Cannot connect using this configuration.");
        return reason == "" ? message : $"{reason}  ·  {message}";
    }
    internal static string ConfigChanged => Zh ? "SSH 配置已变更。请在主机页确认后重新连接。" :
        "SSH settings changed. Check the host details before reconnecting.";
    internal static string SearchHosts => Zh ? "搜索主机" : "Search hosts";
    internal static string NoHosts => Zh ? "暂无主机" : "No hosts yet";
    internal static string NoMatch => Zh ? "未找到匹配的主机" : "No matching hosts";
    internal static string AddHost => Zh ? "添加主机" : "Add host";
    internal static string EditHost => Zh ? "编辑主机" : "Edit host";
    internal static string Refresh => Zh ? "刷新" : "Refresh";
    internal static string Delete => Zh ? "删除" : "Delete";
    internal static string More => Zh ? "更多" : "More";
    internal static string DeleteHost => Zh ? "删除此主机？" : "Delete this host?";
    internal static string CannotUndo => Zh ? "此操作无法撤销。" : "This can't be undone.";
    internal static string Back => Zh ? "返回" : "Back";
    internal static string Save => Zh ? "保存" : "Save";
    internal static string SaveConnect => Zh ? "保存并连接" : "Save and connect";
    internal static string HostName => Zh ? "名称" : "Name";
    internal static string HostGroup => Zh ? "分组" : "Group";
    internal static string UserName => Zh ? "用户名" : "Username";
    internal static string Address => Zh ? "主机地址" : "Host address";
    internal static string Port => Zh ? "端口" : "Port";
    internal static string PasswordOnConnect => Zh ? "SSH 连接时输入密码。" : "Enter your password when connecting over SSH.";
    internal static string Latest => Zh ? "当前保存的主机" : "Currently saved host";
    internal static string LoadSaved => Zh ? "使用已保存的内容" : "Use saved details";
    internal static string KeepDraft => Zh ? "保留我的修改" : "Keep my changes";
    internal static string Incompatible => Zh ? "终端组件不支持 SSH 连接。请更新应用。" :
        "The terminal component does not support SSH. Update the app.";
    internal static string AttentionNeeded => Zh ? "需要处理" : "Needs attention";
    internal static string SessionCount(int count) => Zh ? $"{count} 个会话" : count == 1 ? "1 session" : $"{count} sessions";
    internal static string LastConnection(long milliseconds)
    {
        if (milliseconds <= 0 || milliseconds > 253402300799999) return "";
        var time = DateTimeOffset.FromUnixTimeMilliseconds(milliseconds).LocalDateTime;
        var now = DateTime.Now;
        if (time > now || time.Date == now.Date) return time.ToString("HH:mm");
        if (time.Date == now.Date.AddDays(-1)) return Zh ? "昨天" : "Yesterday";
        return time.ToString(Zh ? "M 月 d 日" : "MMM d", System.Globalization.CultureInfo.InvariantCulture);
    }

    internal static string Disconnected => Zh ? "已断开" : "Disconnected";
    internal static string Reconnect => Zh ? "重新连接" : "Reconnect";
    internal static string ClosePane => Zh ? "关闭窗格" : "Close pane";
    internal static string TrustHost => Zh ? "信任此主机？" : "Trust this host?";
    internal static string Trust => Zh ? "信任" : "Trust";
    internal static string SignIn => Zh ? "登录" : "Sign in";
    internal static string Password => Zh ? "密码" : "Password";
    internal static string Connect => Zh ? "连接" : "Connect";
    internal static string Fingerprint => Zh ? "主机指纹" : "Host key";
    internal static string PreviousKey => Zh ? "原指纹" : "Previous fingerprint";
    internal static string NewKey => Zh ? "新指纹" : "New fingerprint";
    internal static string Cancelling => Zh ? "正在取消…" : "Cancelling…";
    internal static string LoginStage(string stage) => stage switch
    {
        "trust" => Zh ? "等待确认指纹" : "Waiting for host key confirmation",
        "login" => Zh ? "等待登录" : "Waiting for sign-in",
        "asking" => Zh ? "等待回答" : "Waiting for an answer",
        "opening" => Zh ? "正在打开终端…" : "Opening terminal…",
        _ => Zh ? "正在连接…" : "Connecting…"
    };

    internal static string HostError(string code) => code switch
    {
        "user" => Zh ? "请填写用户名。" : "Enter a username.",
        "address" => Zh ? "请填写有效的主机地址。" : "Enter a valid host address.",
        "port" => Zh ? "端口须为 1 到 65535 之间的整数。" : "Enter a port from 1 to 65535.",
        "permission" or "too_large" => ConfigurationError(code),
        "revoked" => Zh ? "主机指纹已撤销，连接已中止。" : "The host key was revoked. Connection stopped.",
        "unverified" => Zh ? "无法验证主机指纹，连接已中止。" : "Could not verify the host key. Connection stopped.",
        "changed" => Zh ? "主机指纹已变更，连接已中止。请核实服务器身份。" :
            "The host key changed. Connection stopped. Verify the server’s identity.",
        "refused" => Zh ? "未信任此主机，连接已中止。" : "Host key rejected. Connection stopped.",
        "auth" => Zh ? "登录失败。请检查用户名和凭据。" : "Sign-in failed. Check your username and credentials.",
        "write" => Zh ? "无法保存更改。" : "Could not save changes.",
        "read" => Zh ? "无法读取主机数据。" : "Could not read host data.",
        "conflict" => Zh ? "主机信息已变更。请刷新主机列表。" : "Host details changed. Refresh the host list.",
        "missing" => Zh ? "未找到此主机。请刷新主机列表。" : "Host not found. Refresh the host list.",
        "unsupported" => Zh ? "不支持此主机的连接设置。" : "The connection settings for this host are unsupported.",
        "invalid" => Zh ? "主机信息无效。请检查输入。" : "Invalid host details. Check the fields.",
        "busy" => Error("busy"),
        "cancelled" => Zh ? "已取消连接。" : "Connection cancelled.",
        "timeout" or "stale" => Zh ? "登录已超时。" : "Sign-in timed out.",
        "connect" => Zh ? "无法连接到主机。" : "Could not connect to the host.",
        "" => Zh ? "连接已断开。" : "Disconnected.",
        _ => Zh ? "操作失败。" : "Operation failed."
    };
}
