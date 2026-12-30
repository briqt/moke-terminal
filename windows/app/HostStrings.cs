// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

namespace MokeTerminal;

internal static partial class Strings
{
    internal static string Local => Zh ? "本机" : "Local";
    internal static string Hosts => Zh ? "主机" : "Hosts";
    internal static string MyHosts => Zh ? "已保存的主机" : "Saved hosts";
    internal static string Configuration => Zh ? "SSH 配置" : "SSH configuration";
    internal static string SystemConfiguration => Zh ? "系统配置" : "System configuration";
    internal static string NativeClient => Zh ? "需本机 ssh" : "Local ssh required";
    internal static string BlockedHost => Zh ? "不可连接" : "Can't connect";
    internal static string Omitted => Zh ? "未采用的设置" : "Unused settings";
    internal static string HiddenHosts(int count, bool show) => show
        ? (Zh ? "隐藏代码托管主机" : "Hide code hosting entries")
        : (Zh ? $"已隐藏 {count} 台代码托管主机" : count == 1 ? "1 code hosting entry hidden" : $"{count} code hosting entries hidden");
    internal static string Represented(int count) => Zh ? $"{count} 台与已保存的主机相同" :
        count == 1 ? "1 matches a saved host" : $"{count} match saved hosts";
    internal static string ConfigurationError(string reason) => HostError("config." + reason);
    internal static string ShowConfig(int count, bool expanded) => expanded
        ? (Zh ? "收起" : "Collapse") : Zh ? $"显示 {count} 台主机" : $"Show {count} hosts";
    internal static string ConfigReason(string mode, string reason, string file, string jump = "")
    {
        if (reason == "systemConfigUnreadable")
            return Zh ? $"无法读取系统 SSH 配置。请使用本机 ssh。\n{file}"
                : $"Couldn't read the system SSH configuration. Use local ssh.\n{file}";
        string message = mode == "local" ? (Zh ? "此配置需要在本机终端使用 ssh 连接。" : "Use ssh in a local terminal for this configuration.")
            : (Zh ? "无法使用此配置连接。" : "Can't connect using this configuration.");
        reason = reason switch
        {
            "JumpChain" => Zh ? "仅支持一台跳板机" : "Only one jump host is supported",
            "JumpLoop" => Zh ? "跳板机相互引用" : "Its jump hosts lead back to each other",
            _ => jump == "" ? reason : Concerning($"{JumpHost} {jump}", reason)
        };
        return reason == "" ? message : $"{reason}  ·  {message}";
    }
    internal static string ConfigChanged => Zh ? "SSH 配置已变更。请在主机页确认后重新连接。" :
        "The SSH configuration changed. Check the host in Hosts before reconnecting.";
    internal static string SearchHosts => Zh ? "搜索主机" : "Search hosts";
    internal static string NoHosts => Zh ? "暂无主机" : "No hosts yet";
    internal static string NoMatch => Zh ? "无匹配的主机" : "No matching hosts";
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
    internal static string Protocol => Zh ? "连接方式" : "Protocol";
    internal static string Charset => Zh ? "字符编码" : "Character encoding";
    internal static string Backspace => Zh ? "退格键" : "Backspace key";
    internal static string Del => Zh ? "标准（DEL）" : "Standard (DEL)";
    internal static string CtrlH => Zh ? "Ctrl+H（^H）" : "Ctrl+H (^H)";
    internal static string LoginCommand => Zh ? "登录后命令" : "Post-login command";
    internal static string ForwardPorts => Zh ? "转发端口" : "Forward ports";
    internal static string TelnetWarning => Zh ? "Telnet 以明文传输全部内容，包括密码。" :
        "Telnet sends everything, including passwords, in plain text.";
    internal static string MoshJump => Zh ? "跳板机仅用于启动 mosh，之后本机直接与此主机通信。本机无法直接访问此主机时，请改用 SSH。" :
        "The jump host only starts mosh. After that, this device talks to the host directly. If this device can't reach the host directly, use SSH.";
    internal static string ControlChallenge => Zh ? "主机要求额外验证，重新连接后才能恢复会话列表和端口转发。" :
        "The host asks for more verification. Reconnect to restore the session list and port forwarding.";
    internal static string ControlLogin => Zh ? "重新登录 SSH 可恢复会话列表和端口转发。" :
        "Sign in to SSH again to restore the session list and port forwarding.";
    internal static string UseSsh => Zh ? "本次改用 SSH" : "Use SSH this time";
    internal static string MoshWait(string code, int seconds) => code switch
    {
        "first" => Zh ? "等待服务器首次响应…" : "Waiting for the server's first response…",
        "server" => Zh ? $"等待服务器响应 · {seconds} 秒" : $"Waiting for server response · {seconds} s",
        "ack" => Zh ? $"等待输入确认 · {seconds} 秒" : $"Waiting for input confirmation · {seconds} s",
        "offline" => Zh ? "网络不可用，恢复后自动继续。" : "Network unavailable. Will resume automatically.",
        "unreachable" => Zh ? "主机不可达，恢复后自动继续。" : "Host unreachable. Will resume automatically.",
        _ => ""
    };
    internal static string Authentication => Zh ? "认证方式" : "Authentication";
    internal static string PrivateKey => Zh ? "私钥" : "Private key";
    internal static string AuthName(string auth) => auth switch
    {
        "key" => PrivateKey,
        "agent" => Zh ? "密钥代理" : "SSH agent",
        _ => Password
    };
    internal static string DeleteKey => Zh ? "删除密钥" : "Delete key";
    internal static string DeleteKeyConfirm(string name) => Zh ? $"删除密钥「{name}」？" : $"Delete the key “{name}”?";
    internal static string KeyUsersChanged => Zh ? "使用此密钥的主机已变更，请重新确认。" :
        "The hosts using this key have changed. Review the list again.";
    internal static string KeyInUse(int count) => Zh
        ? $"以下 {count} 台主机使用此密钥。删除后，请为主机或跳板机另选密钥。"
        : count == 1 ? "1 host uses this key. After deletion, select another key for the host or its jump host."
        : $"{count} hosts use this key. After deletion, select another key for these hosts or their jump hosts.";
    internal static string AddKey => Zh ? "添加密钥" : "Add key";
    internal static string SelectKey => Zh ? "选择密钥" : "Select a key";
    internal static string KeyMissing => Zh ? "密钥已删除" : "Key deleted";
    internal static string JumpHost => Zh ? "跳板机" : "Jump host";
    internal static string Via(string name) => Zh ? $"经 {name}" : $"Via {name}";
    internal static string JumpMissing => Zh ? "跳板机已删除" : "Jump host deleted";
    internal static string Startup => Zh ? "启动命令" : "Startup command";
    internal static string CopyPublicKey => Zh ? "复制公钥" : "Copy public key";
    internal static string KeySource => Zh ? "密钥来源" : "Key source";
    internal static string FromFile => Zh ? "从文件导入" : "Import from file";
    internal static string ChooseKey => Zh ? "选择私钥文件" : "Choose private key file";
    internal static string PasteKey => Zh ? "粘贴私钥" : "Paste private key";
    internal static string GenerateKey => Zh ? "在本机生成" : "Generate on this device";
    internal static string Algorithm => Zh ? "算法" : "Algorithm";
    internal static string Passphrase => Zh ? "私钥口令" : "Key passphrase";
    internal static string RememberPassphrase => Zh ? "保存口令" : "Save passphrase";
    internal static string RememberPassword => Zh ? "保存密码" : "Save password";
    internal static string PasswordSaved => Zh ? "已保存" : "Saved";
    internal static string PasswordOnConnect => Zh ? "连接时输入" : "Enter when connecting";
    internal static string ClearPassword => Zh ? "清除已保存的密码" : "Clear saved password";
    internal static string Multiplexer => Zh ? "终端复用" : "Terminal multiplexer";
    internal static string NoMux => Zh ? "不使用" : "None";
    internal static string ChooseRemote => Zh ? "选择远端会话" : "Select remote session";
    internal static string OtherSessions => Zh ? "其他远端会话" : "Other remote sessions";
    internal static string HostSessions => Zh ? "此主机的远端会话…" : "Remote sessions on this host…";
    internal static string RemoteTitle(string name) => Zh ? $"{name} 上的远端会话" : $"Remote sessions on {name}";
    internal static string PlainShell => Zh ? "使用普通 Shell" : "Use a plain shell";
    internal static string NewRemote => Zh ? "新建远端会话" : "New remote session";
    internal static string RemoteName => Zh ? "远端会话名" : "Remote session name";
    internal static string RenameRemote => Zh ? "重命名远端会话" : "Rename remote session";
    internal static string ReviewName => ManageError("review");
    internal static string RenameTo => Zh ? "重命名" : "Rename";
    internal static string Create => Zh ? "新建" : "Create";
    internal static string Disconnect => Zh ? "断开连接" : "Disconnect";
    internal static string ConfirmDisconnect => Zh ? "断开连接？" : "Disconnect?";
    internal static string DisconnectNote(string host, string name, bool unknown, CloseEffect effect) =>
        unknown ? (Zh ? "无法确认远端会话状态。仅断开本机连接。" : "The remote session state is unknown. Only this connection will close.") :
        name.Length == 0 ? CloseNote(effect, [host]) :
        Zh ? $"断开连接后，{host} 上的「{name}」仍会运行。" : $"“{name}” on {host} will keep running.";
    // Hosts by name while they fit on a line.
    private static string HostList(IReadOnlyList<string> names)
    {
        if (Zh) return string.Concat(names.Take(3).Select(n => $"「{n}」")) + (names.Count > 3 ? $"等 {names.Count} 台主机" : "");
        string shown = string.Join(", ", names.Take(3));
        if (names.Count > 3) return $"{shown} and {names.Count - 3} more";
        int last = shown.Length - names[^1].Length - 2;
        return names.Count == 1 ? shown : $"{shown[..last]} and {names[^1]}";
    }
    internal static string CloseNote(CloseEffect effect, IReadOnlyList<string> hosts)
    {
        string names = HostList(hosts);
        bool one = hosts.Count == 1;
        return effect switch
        {
            CloseEffect.Ends => Zh ? $"将断开与{names}的连接，其中的程序会被终止。" :
                one ? $"The connection to {names} will close and its programs will be terminated." :
                    $"The connections to {names} will close and their programs will be terminated.",
            CloseEffect.Unsure => Zh
                ? $"服务器未响应。断开与{names}的连接后，其中的程序可能仍在运行，且无法重新连接到{(one ? "该" : "这些")}会话。" :
                one ? $"The server isn't responding. If you close the connection to {names}, its programs may keep running, and you won't be able to reconnect to this session." :
                    $"The servers aren't responding. If you close the connections to {names}, their programs may keep running, and you won't be able to reconnect to these sessions.",
            CloseEffect.Keeps => Zh ? $"将断开与{names}的连接，远端会话仍会运行。" :
                one ? $"The connection to {names} will close. Its remote sessions will keep running." :
                    $"The connections to {names} will close. Their remote sessions will keep running.",
            _ => ""
        };
    }
    internal static string RemoteChange(bool create, string name) =>
        create ? (Zh ? $"新建远端会话「{name}」" : $"Create remote session “{name}”") :
            Zh ? $"将远端会话重命名为「{name}」" : $"Rename remote session to “{name}”";
    internal static string ManageError(string code) => HostError("manage." + code);
    internal static string EndedRemote => Zh ? "远端会话已结束。" : "The remote session has ended.";
    internal static string SearchRemote => Zh ? "搜索远端会话" : "Search remote sessions";
    internal static string NoneFound => Zh ? "无匹配的远端会话" : "No matching remote sessions";
    internal static string LastOpened => Zh ? "上次打开" : "Last opened";
    internal static string AlreadyOpen => Zh ? "已打开" : "Opened";
    internal static string CurrentRemote => Zh ? "当前" : "Current";
    internal static string StaleSessions => ManageError("stale");
    internal static string RemoteDetails(RemoteItem item)
    {
        string windows = item.Windows <= 1 ? "" : Zh ? $"{item.Windows} 个窗口" : $"{item.Windows} windows";
        int count = item.Elsewhere;
        if (count <= 0) return windows;
        string connections = item.OwnClientsExcluded
            ? (Zh ? $"另有 {count} 个连接" : count == 1 ? "1 other connection" : $"{count} other connections")
            : (Zh ? $"已有 {count} 个连接" : count == 1 ? "1 connection" : $"{count} connections");
        return windows.Length == 0 ? connections : $"{windows} · {connections}";
    }
    internal static string RemoteStatus(string state, bool brief = false) => state switch
    {
        "offline" => Zh ? "未连接" : "Not connected",
        "notInstalled" => brief ? (Zh ? "未安装" : "Not installed")
            : (Zh ? "远端未安装 tmux。" : "tmux isn't installed on the host."),
        "connecting" or "checking" => Zh ? "正在检查…" : "Checking…",
        _ => brief ? (Zh ? "无法检查" : "Check failed")
            : (Zh ? "无法检查远端会话。" : "Couldn't check remote sessions.")
    };
    internal static string RemoteCount(string name, int count) => count == 0
        ? (Zh ? $"{name} 上暂无远端会话。" : $"No remote sessions on {name}.")
        : Zh ? $"{name} 上有 {count} 个远端会话。"
             : count == 1 ? $"1 remote session on {name}." : $"{count} remote sessions on {name}.";
    internal static string Latest => Zh ? "当前保存的主机" : "Currently saved host";
    internal static string LoadSaved => Zh ? "使用已保存的内容" : "Use saved details";
    internal static string DiscardHost => Zh ? "放弃未保存的修改？" : "Discard unsaved changes?";
    internal static string KeepEditing => Zh ? "继续编辑" : "Keep editing";
    internal static string DiscardChanges => Zh ? "放弃" : "Discard";
    internal static string DeletedHost => Zh ? "这台主机已被删除。" : "This host was deleted.";
    internal static string RoutePassword => Zh ? "连接信息已更改，请重新输入密码。" : "The connection changed. Enter the password again.";
    internal static string KeepDraft => Zh ? "保留当前修改" : "Keep current changes";
    internal static string Incompatible => Zh ? "终端组件不支持 SSH 连接。请更新应用。" :
        "The terminal component doesn't support SSH. Update the app.";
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
    internal static string Fingerprint => Zh ? "主机指纹" : "Host fingerprint";
    internal static string PreviousKey => Zh ? "已保存" : "Saved";
    internal static string TargetHost => Zh ? "目标主机" : "Destination";
    internal static string CompareKeys => Zh ? "核实指纹" : "Compare fingerprints";
    internal static string CheckKey => Zh ? "仅当确认服务器更换过密钥时，才清除已保存的主机指纹。" :
        "Clear the saved fingerprint only if you know the server's key was replaced.";
    internal static string ClearSavedKey => Zh ? "清除已保存的主机指纹" : "Clear saved host fingerprint";
    internal static string ClearKey => Zh ? "清除" : "Clear";
    internal static string ClearKeyConfirm(string target) => Zh ?
        $"清除为 {target} 保存的主机指纹？下次连接时会按新主机处理。" :
        $"Clear the fingerprint saved for {target}? The next connection treats it as a new host.";
    internal static string ClearKeyFailed => Zh ? "无法清除主机指纹，请重试。" : "Couldn't clear the host fingerprint. Try again.";
    internal static string KeyRecordChanged => Zh ? "已保存的指纹有变更，未清除。" : "The saved fingerprint changed. It wasn't cleared.";
    internal static string TrustNotSaved(string target) => Zh
        ? $"未保存 {target} 的主机指纹，仅本次连接信任此密钥。"
        : $"The host fingerprint for {target} wasn't saved. This key is trusted for this connection only.";
    internal static string KeyCleared => Zh ? "已清除主机指纹。" : "Host fingerprint cleared.";
    internal static string NewKey => Zh ? "本次连接" : "This connection";
    internal static string Cancelling => Zh ? "正在取消…" : "Cancelling…";
    internal static string LoginStage(string stage) => stage switch
    {
        "trust" => Zh ? "等待确认主机指纹" : "Waiting for fingerprint confirmation",
        "login" => Zh ? "等待登录" : "Waiting for login",
        "asking" => Zh ? "等待回答" : "Waiting for an answer",
        "selecting" => "SSH",
        "opening" => Zh ? "正在打开终端…" : "Opening terminal…",
        _ => Zh ? "正在连接…" : "Connecting…"
    };

    internal static string HostError(string code) => Native.Message(code, Zh) ?? OperationFailed;
}
