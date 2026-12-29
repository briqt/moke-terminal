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
    internal static string ConfigurationError(string reason) => reason switch
    {
        "permission" => Zh ? "无法确认 SSH 配置的文件权限。请检查文件及引用。" : "Couldn't verify permissions. Check the SSH configuration and included files.",
        "too_large" => Zh ? "SSH 配置过大，无法读取。" : "The SSH configuration is too large to read.",
        "unsupported" => Zh ? "部分 SSH 配置项不受支持。" : "Some SSH configuration options aren't supported.",
        "busy" => Zh ? "SSH 配置正在更新，请稍后重试。" : "The SSH configuration is changing. Try again shortly.",
        _ => Zh ? "无法读取 SSH 配置。" : "Couldn't read the SSH configuration."
    };
    internal static string ShowConfig(int count, bool expanded) => expanded
        ? (Zh ? "收起" : "Collapse") : Zh ? $"显示 {count} 台主机" : $"Show {count} hosts";
    internal static string ConfigReason(string mode, string reason, string file)
    {
        if (reason == "systemConfigUnreadable")
            return Zh ? $"无法读取系统 SSH 配置。请使用本机 ssh。\n{file}"
                : $"Couldn't read the system SSH configuration. Use local ssh.\n{file}";
        string message = mode == "local" ? (Zh ? "此配置需要在本机终端使用 ssh 连接。" : "Use ssh in a local terminal for this configuration.")
            : (Zh ? "无法使用此配置连接。" : "Can't connect using this configuration.");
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
    internal static string ControlChallenge => Zh ? "主机要求额外验证，须重新连接才能恢复远端会话列表和端口转发。mosh 终端可继续使用。" :
        "This host requires additional verification. Reconnect to restore the remote session list and port forwarding. Your mosh terminal is still available.";
    internal static string ControlLogin => Zh ? "重新登录 SSH 以恢复远端会话列表和端口转发。mosh 终端可继续使用。" :
        "Log in to SSH again to restore the remote session list and port forwarding. Your mosh terminal is still available.";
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
    internal static string PasswordOnConnect => Zh ? "连接时如需密码，会提示输入。" : "You'll be prompted for a password if needed.";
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
    internal static string ContinueEditing => Zh ? "继续编辑" : "Continue editing";
    internal static string ReviewName => Zh ? "远端会话列表已变更，请确认名称后重试。" :
        "The remote session list changed. Check the name and try again.";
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
    internal static string ManageError(string code) => code switch
    {
        "exists" => Zh ? "已有同名的远端会话。" : "A remote session with this name already exists.",
        "invalid" => Zh ? "请填写远端会话名，不能包含点或冒号。" :
            "Enter a remote session name without dots or colons.",
        "unknown" => Zh ? "无法确认操作结果。请刷新远端会话列表。" :
            "Couldn't confirm the result. Refresh the remote session list.",
        "stale" => StaleSessions,
        _ => HostError(code)
    };
    internal static string EndedRemote => Zh ? "远端会话已结束。" : "The remote session has ended.";
    internal static string SearchRemote => Zh ? "搜索远端会话" : "Search remote sessions";
    internal static string NoneFound => Zh ? "无匹配的远端会话" : "No matching remote sessions";
    internal static string LastOpened => Zh ? "上次打开" : "Last opened";
    internal static string AlreadyOpen => Zh ? "已打开" : "Opened";
    internal static string CurrentRemote => Zh ? "当前" : "Current";
    internal static string StaleSessions => Zh ? "远端会话已变更，请重新选择。" : "Remote sessions changed. Select again.";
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
    internal static string SignIn => Zh ? "登录" : "Log in";
    internal static string Password => Zh ? "密码" : "Password";
    internal static string Connect => Zh ? "连接" : "Connect";
    internal static string Fingerprint => Zh ? "主机指纹" : "Host fingerprint";
    internal static string PreviousKey => Zh ? "已保存" : "Saved";
    internal static string TargetHost => Zh ? "目标主机" : "Destination";
    internal static string ChangedKey(string target) => Zh ?
        $"{target} 的主机密钥与已保存的不同，可能不是同一台服务器，已拒绝连接。" :
        $"The key of {target} differs from the saved one. This may be a different server. Connection rejected.";
    internal static string CheckKey => Zh ? "仅当确认服务器更换过密钥时，才清除已保存的主机指纹。" :
        "Clear the saved fingerprint only if you know the server’s key was replaced.";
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

    internal static string HostError(string code) => code switch
    {
        "moshNoReply" => Zh ? "未收到 mosh 服务器的 UDP 响应。请确认目标主机的 UDP 端口（默认 60000–61000）可以访问。" :
            "No UDP response from the mosh server. Check that its UDP ports (60000–61000 by default) are reachable.",
        "moshMissing" => Zh ? "远端未找到 mosh-server，请检查是否已安装，以及 PATH 是否包含它。" :
            "mosh-server wasn't found on the host. Check that it is installed and in PATH.",
        "moshResolve" => Zh ? "本机无法解析目标主机名。mosh 需要直连目标主机，请改用 SSH。" :
            "Couldn't resolve the destination hostname on this device. mosh needs a direct connection. Use SSH instead.",
        "moshTimeout" => Zh ? "mosh-server 响应超时。" : "mosh-server timed out.",
        "moshFailed" => Zh ? "无法启动 mosh。" : "Couldn't start mosh.",
        "forwardPorts" => Zh ? "转发端口无效。" : "Invalid forward ports.",
        "user" => Zh ? "请填写用户名。" : "Enter a username.",
        "address" => Zh ? "请填写有效的主机地址。" : "Enter a valid host address.",
        "port" => Zh ? "请填写 1–65535 之间的端口。" : "Enter a port from 1 to 65535.",
        "permission" or "too_large" => ConfigurationError(code),
        "revoked" => Zh ? "主机密钥已撤销，已拒绝连接。" : "The host key was revoked. Connection rejected.",
        "unverified" => Zh ? "无法验证主机密钥，已拒绝连接。" : "Couldn't verify the host key. Connection rejected.",
        "changed" => Zh ? "主机密钥已变更，可能不是同一台服务器，已拒绝连接。" :
            "The host key changed. This may be a different server. Connection rejected.",
        "refused" => Zh ? "未信任此主机的密钥，连接已取消。" : "The host key wasn't trusted. Connection cancelled.",
        "jumpCycle" => Zh ? "跳板机形成循环。" : "The jump hosts form a loop.",
        "jumpChain" => Zh ? "仅支持一台跳板机。" : "Only one jump host is supported.",
        "jumpMissing" => Zh ? "跳板机已删除。请重新选择。" : "The jump host was deleted. Select another host.",
        "jumpUnsupported" => Zh ? "不支持此跳板机的连接设置。" : "This jump host’s connection settings are unsupported.",
        "jumpKeyMissing" => Zh ? "未找到跳板机的私钥。" : "The jump host’s private key is missing.",
        "selectKey" => Zh ? "请选择私钥。" : "Select a private key.",
        "keyChanged" => Zh ? "密钥已变更。请重新选择。" : "The key has changed. Select it again.",
        "keyMissing" => Zh ? "未找到私钥。请重新选择。" : "Private key not found. Select another key.",
        "keyFile" => Zh ? "无法读取私钥文件。" : "Couldn't read the private key file.",
        "keyRead" => Zh ? "无法读取已保存的密钥。" : "Couldn't read saved keys.",
        "keyName" => Zh ? "请填写密钥名称。" : "Enter a key name.",
        "keySize" => Zh ? "私钥超过 256 KiB。" : "The private key exceeds 256 KiB.",
        "keyExists" => Zh ? "密钥名称已使用。" : "This key name is already in use.",
        "wrongPassphrase" => Zh ? "私钥口令错误。" : "Incorrect key passphrase.",
        "passphraseRequired" => Zh ? "请输入私钥口令。" : "Enter the key passphrase.",
        "invalidKey" => Zh ? "私钥无效或格式不受支持。" : "Invalid or unsupported private key.",
        "generate" => Zh ? "无法生成密钥。" : "Couldn't generate a key.",
        "keyRejected" => Zh ? "服务器未接受此密钥。" : "The server didn't accept the key.",
        "agentLogin" => Zh ? "无法使用密钥代理登录。" : "Couldn't log in with the SSH agent.",
        "agentUnavailable" => Zh ? "无法连接密钥代理。" : "Couldn't reach the SSH agent.",
        "agentEmpty" => Zh ? "密钥代理中暂无密钥。" : "The SSH agent has no keys.",
        "agentRefused" => Zh ? "密钥代理拒绝签名。" : "The SSH agent declined to sign.",
        "opening" => Zh ? "登录成功，无法打开终端。" : "Logged in, but couldn't open a terminal.",
        "auth" => Zh ? "SSH 认证失败，请检查用户名和登录凭据。" : "SSH authentication failed. Check the username and credentials.",
        "write" => Zh ? "无法保存更改。" : "Couldn't save changes.",
        "read" => Zh ? "无法读取主机数据。" : "Couldn't read host data.",
        "conflict" => Zh ? "主机信息已变更。请刷新主机列表。" : "Host details changed. Refresh the host list.",
        "missing" => Zh ? "未找到此主机。请刷新主机列表。" : "Host not found. Refresh the host list.",
        "unsupported" => Zh ? "不支持此主机的连接设置。" : "The connection settings for this host are unsupported.",
        "invalid" => Zh ? "主机信息无效。请检查输入。" : "Invalid host details. Check the fields.",
        "busy" => Error("busy"),
        "cancelled" => Zh ? "已取消连接。" : "Connection cancelled.",
        "timeout" or "stale" => Zh ? "登录已超时。" : "Login timed out.",
        "connect" => Zh ? "无法连接到主机。" : "Couldn't connect to the host.",
        "" => Zh ? "连接已断开。" : "Disconnected.",
        _ => Zh ? "操作失败。" : "Operation failed."
    };
}
