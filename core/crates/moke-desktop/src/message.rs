// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! The sentence for each error code of the desktop layer, in one place for
//! every shell. A shell looks the text up and never words a code itself.

pub mod files;

struct Entry(&'static [&'static str], &'static str, &'static str);

/// The text for `code`, in Chinese or else in English. `None` for a code
/// without one, for which the shell shows its generic failure.
///
/// A code can mean something else in one place. Look it up there with that
/// place in front, as in `config.busy` or `manage.stale`. Without an entry
/// of its own it has the common text, except that network dialogs only
/// use network messages. An empty code is a plain disconnect.
pub fn text(code: &str, chinese: bool) -> Option<&'static str> {
    if let Some(reason) = code.strip_prefix("control.")
        && crate::notice::route("control", reason, true) == crate::notice::Route::Silent
    {
        return None;
    }
    let network = |code: &str| {
        NETWORK_TEXTS
            .iter()
            .chain(NETWORK_STATES)
            .find(|entry| entry.0.contains(&code))
    };
    let find = |code: &str| {
        TEXTS
            .iter()
            .chain(files::TEXTS)
            .find(|entry| entry.0.contains(&code))
            .or_else(|| network(code))
    };
    // Dialog errors such as "missing" have a different subject from the
    // host catalog. Only use the bare code if it belongs to networking.
    let Entry(_, zh, en) = if let Some(reason) = code.strip_prefix("network.") {
        network(code).or_else(|| network(reason))
    } else if let Some(reason) = code.strip_prefix("session.config.") {
        // Most of what can go wrong is the same for an entry of the configuration.
        find(code)
            .or_else(|| find(&format!("session.{reason}")))
            .or_else(|| find(reason))
    } else {
        find(code).or_else(|| code.split_once('.').and_then(|(_, code)| find(code)))
    }?;
    Some(if chinese { zh } else { en })
}

const NETWORK_TEXTS: &[Entry] = &[
    Entry(
        &["network.uploadStopped"],
        "上传已中断。",
        "The upload was interrupted.",
    ),
    Entry(
        &["network.uploadPending"],
        "上传正在收尾，请稍后重试。",
        "The upload is still stopping. Try again shortly.",
    ),
    Entry(
        &["network.missing", "loginStoreMissing"],
        "此网络已删除。如仍需要，请返回后重新添加。",
        "This network was deleted. Go back and add it again if needed.",
    ),
    Entry(
        &["network.invalid", "loginStoreInvalid", "INVALID_ARGUMENT"],
        "网络设置无效。请检查输入。",
        "Invalid network settings. Check the fields.",
    ),
    Entry(
        &["network.address"],
        "请填写有效的代理地址。",
        "Enter a valid proxy address.",
    ),
    Entry(
        &["network.port"],
        "请填写 1–65535 之间的代理端口。",
        "Enter a proxy port from 1 to 65535.",
    ),
    Entry(
        &["ROUTE_CHANGED"],
        "连接配置已更改，请重新打开连接。",
        "Connection settings have changed. Open the connection again.",
    ),
    Entry(
        &["PEER_CAP_MISMATCH"],
        "控制服务器与目标主机的旧版 Tailscale（低于 1.106）不兼容，无法连接。请升级控制服务器，或将目标主机的 Tailscale 升级到 1.106 或更高版本。",
        "The control server isn't compatible with the older Tailscale (below 1.106) on the host. Update the control server, or update Tailscale on the host to 1.106 or later.",
    ),
    Entry(
        &["TARGET_UNREACHABLE"],
        "无法访问目标主机，它可能已离线。",
        "The host can't be reached. It may be offline.",
    ),
    Entry(
        &["TARGET_REFUSED"],
        "目标主机拒绝连接。",
        "The host refused the connection.",
    ),
    Entry(&["TIMEOUT"], "连接超时。", "The connection timed out."),
    Entry(
        &["INTERNAL", "network.panic"],
        "内置网络发生错误。",
        "An internal network error occurred.",
    ),
    Entry(
        &["CANCELLED", "network.cancelled"],
        "已取消网络操作。",
        "Network operation cancelled.",
    ),
    Entry(
        &["network.closed"],
        "内置网络已关闭。",
        "Built-in networking is closed.",
    ),
    Entry(
        &["ALREADY_STARTED"],
        "此网络已启动。",
        "This network is already running.",
    ),
    Entry(
        &["LIMIT"],
        "同时使用的网络过多，请稍后重试或关闭一些会话。",
        "Too many networks are in use at once. Try again shortly or close some sessions.",
    ),
    Entry(
        &[
            "network.read",
            "network.unreadable",
            "networkRead",
            "loginStoreUnreadable",
        ],
        "无法读取网络资料，原数据已保留。",
        "Couldn't read the saved networks. The data has been kept.",
    ),
    Entry(
        &["networkMissing"],
        "所选网络已删除，请重新选择。",
        "The selected network was deleted. Choose another.",
    ),
    Entry(
        &["network.conflict", "network.stale", "loginStoreConflict"],
        "网络已更改，请重新打开。",
        "This network changed. Open it again.",
    ),
    Entry(
        &["network.write", "loginStoreIo"],
        "无法保存网络，请检查安全存储。",
        "Couldn't save the network. Check secure storage.",
    ),
    Entry(
        &["loginStoreEncryption", "network.encryption"],
        "无法加密网络设置，原数据未被覆盖。",
        "Couldn't encrypt network settings. The stored data has not been replaced.",
    ),
    Entry(
        &["network.unconfirmed"],
        "无法确认操作结果，请返回列表查看网络及登录状态。",
        "Couldn't confirm the result. Check the network and login status in the list.",
    ),
    Entry(
        &["network.offline"],
        "本机已退出，但未能通知控制服务器。请在管理控制台移除本机。",
        "This device logged out, but the control server could not be notified. Remove this device in the admin console.",
    ),
    Entry(
        &["network.duplicateNetwork", "loginStoreDuplicate"],
        "已有同名网络。",
        "A network with this name already exists.",
    ),
    Entry(
        &["network.limit", "loginStoreLimit"],
        "Tailscale 网络已达上限。",
        "The Tailscale network limit has been reached.",
    ),
    Entry(&["network.nameRequired"], "请填写名称。", "Enter a name."),
    Entry(
        &["network.control"],
        "请填写有效的 HTTPS 地址，不能包含用户名、密码、? 或 #。",
        "Enter a valid HTTPS URL without credentials, a query or a fragment.",
    ),
    Entry(
        &["network.authKey"],
        "请填写有效的认证密钥，不能包含空格或换行。",
        "Enter a valid auth key without spaces or line breaks.",
    ),
    Entry(
        &["network.device"],
        "设备名过长或含无效字符。",
        "The device name is too long or contains invalid characters.",
    ),
    Entry(
        &["network.proxyUser"],
        "代理用户名过长或含无效字符。",
        "The proxy username is too long or contains invalid characters.",
    ),
    Entry(
        &["network.proxyPassword"],
        "代理密码过长或含无效字符。",
        "The proxy password is too long or contains invalid characters.",
    ),
    Entry(
        &["network.ca"],
        "请填写有效的 PEM 证书，或留空。",
        "Enter a valid PEM certificate or leave it blank.",
    ),
    Entry(
        &["network.proxyCredentials"],
        "代理地址、用户名或证书已更改，请重新填写密码。",
        "The proxy endpoint, username or certificate changed. Enter the password again.",
    ),
    Entry(
        &["network.browser"],
        "无法打开授权页，请重试。",
        "Couldn't open the authorization page. Try again.",
    ),
    Entry(
        &[
            "network.failed",
            "bridgeLost",
            "NOT_STARTED",
            "NOT_INITIALIZED",
        ],
        "内置网络不可用，请重试。",
        "Built-in networking is unavailable. Try again.",
    ),
    Entry(
        &["inUse"],
        "请先关闭使用此网络的会话。",
        "Close the sessions using this network first.",
    ),
    Entry(
        &["loginPaused"],
        "网络已保存，请稍后重试登录。",
        "Network saved. Try logging in again later.",
    ),
    Entry(
        &["NEEDS_LOGIN"],
        "请先登录所选网络。",
        "Log in to the selected network first.",
    ),
    Entry(
        &["NEEDS_MACHINE_AUTH"],
        "等待管理员批准本机加入网络。",
        "Waiting for an administrator to approve this device.",
    ),
    Entry(
        &["LOGIN_EXPIRED"],
        "网络登录已过期，请重新登录。",
        "Network login expired. Log in again.",
    ),
    Entry(
        &["REGISTRATION_REFUSED"],
        "控制服务器拒绝添加本机，请检查认证密钥或设备审批设置。",
        "The control server refused this device. Check the auth key or device approval settings.",
    ),
    Entry(
        &["CONTROL_CHANGED"],
        "控制服务器已更改，请检查网络设置。",
        "The control server changed. Check the network settings.",
    ),
    Entry(
        &["NOT_READY"],
        "暂时无法连接控制服务器。",
        "The control server is temporarily unavailable.",
    ),
    Entry(
        &["NOT_IN_TAILNET", "NAME_NOT_FOUND"],
        "在所选网络中找不到目标设备。",
        "Device not found in the selected network.",
    ),
    Entry(
        &["PROXY_AUTH"],
        "代理认证失败，请检查用户名和密码。",
        "Proxy authentication failed. Check the username and password.",
    ),
    Entry(
        &["PROXY_TLS"],
        "无法验证代理证书。",
        "Couldn't verify the proxy certificate.",
    ),
    Entry(
        &["PROXY_UNREACHABLE"],
        "无法连接代理。",
        "Couldn't reach the proxy.",
    ),
    Entry(
        &["PROXY_REFUSED"],
        "代理拒绝连接。",
        "The proxy refused the connection.",
    ),
    Entry(
        &["PROXY_NO_UDP"],
        "代理不支持 UDP，无法使用 mosh。",
        "This proxy does not support UDP, which mosh requires.",
    ),
    Entry(
        &["BUSY", "network.busy"],
        "网络暂时不可用，请稍后重试。",
        "Network temporarily unavailable. Try again later.",
    ),
    Entry(
        &["network.leaveTailnet"],
        "本机也会退出此 tailnet。",
        "This device also leaves the tailnet.",
    ),
    Entry(
        &["network.removal"],
        "使用此网络的会话将关闭。主机配置会保留，重新连接前需改选网络。此操作无法撤销。",
        "Sessions using this network will close. Saved hosts will need another network to reconnect. This can't be undone.",
    ),
    Entry(
        &["network.logout"],
        "使用此网络的会话将关闭，本机将退出此网络。",
        "Sessions using this network will close and this device will log out.",
    ),
    Entry(
        &["network.noUdp"],
        "此代理不支持 mosh。",
        "This proxy does not support mosh.",
    ),
    Entry(
        &["network.udp"],
        "使用 mosh 需要代理支持 UDP 转发。",
        "The proxy must support UDP forwarding to use mosh.",
    ),
    Entry(
        &["network.plain"],
        "HTTP 代理的认证信息以明文传输。",
        "HTTP proxy credentials are sent in plain text.",
    ),
];

const NETWORK_STATES: &[Entry] = &[
    Entry(&["checking"], "正在读取登录状态…", "Reading login status…"),
    Entry(&["network.connecting"], "正在准备登录…", "Preparing login…"),
    Entry(
        &["network.waitingBrowser"],
        "等待授权",
        "Waiting for authorization",
    ),
    Entry(
        &["network.waitingApproval"],
        "等待批准",
        "Waiting for approval",
    ),
    Entry(&["network.notLoggedIn"], "未登录", "Not logged in"),
    Entry(&["network.expired"], "登录已过期", "Login expired"),
    Entry(&["network.active"], "使用中", "Active"),
    Entry(&["network.connected"], "已连接", "Connected"),
    Entry(&["network.loggedIn"], "已登录", "Logged in"),
];

const TEXTS: &[Entry] = &[
    Entry(
        &["manual"],
        "请手动打开此启动项。",
        "Open this entry manually.",
    ),
    // Reaching the host.
    // Without evidence of the cause, no cause is given.
    Entry(&["connect", "protocol"], "连接失败。", "Connection failed."),
    Entry(
        &["unknownHost"],
        "无法解析主机名。",
        "Couldn't resolve the hostname.",
    ),
    Entry(
        &["hostRefused"],
        "目标主机拒绝连接。",
        "The host refused the connection.",
    ),
    Entry(
        &["hostUnreachable"],
        "无法访问目标主机，它可能已离线。",
        "The host can't be reached. It may be offline.",
    ),
    Entry(
        &["jumpRefused"],
        "跳板机拒绝连接。",
        "The jump host refused the connection.",
    ),
    Entry(
        &["jumpUnreachable"],
        "无法访问跳板机，它可能已离线。",
        "The jump host can't be reached. It may be offline.",
    ),
    Entry(
        &["beyondJump"],
        "跳板机无法连接目标主机。",
        "The jump host couldn't connect to the host.",
    ),
    Entry(
        &["networkUnreachable"],
        "网络不可达，请检查本机网络连接。",
        "The network is unreachable. Check this device's network connection.",
    ),
    Entry(
        &["connectTimeout"],
        "连接超时。",
        "The connection timed out.",
    ),
    Entry(
        &["reset"],
        "SSH 连接已断开。",
        "The SSH connection was closed.",
    ),
    Entry(
        &["incompatible"],
        "服务器不支持本应用的加密算法。",
        "The server supports none of this app's encryption algorithms.",
    ),
    Entry(&["", "disconnected"], "连接已断开。", "Disconnected."),
    Entry(&["cancelled"], "已取消连接。", "Connection cancelled."),
    // Host keys.
    Entry(
        &["changed"],
        "主机密钥已变更，可能不是同一台服务器，已拒绝连接。",
        "The host key changed. This may be a different server. Connection rejected.",
    ),
    Entry(
        &["refused"],
        "未信任此主机的密钥，连接已取消。",
        "The host key wasn't trusted. Connection cancelled.",
    ),
    Entry(
        &["revoked"],
        "主机密钥已撤销，已拒绝连接。",
        "The host key was revoked. Connection rejected.",
    ),
    Entry(
        &["unverified"],
        "无法验证主机密钥，已拒绝连接。",
        "Couldn't verify the host key. Connection rejected.",
    ),
    Entry(
        &["trustNotSaved"],
        "主机指纹未保存，仅本次连接信任此密钥。",
        "Host fingerprint not saved. This key is trusted for this connection only.",
    ),
    Entry(
        &["clearFailed"],
        "无法清除主机指纹。",
        "Couldn't clear the host fingerprint.",
    ),
    // Logging in.
    Entry(
        &["auth"],
        "SSH 认证失败，请检查登录凭据。",
        "SSH authentication failed. Check your credentials.",
    ),
    Entry(
        &["authInput"],
        "登录此服务器需要验证码或其他确认，仅支持在终端中登录。",
        "This server asks for a code or an approval to log in, which is only possible in a terminal.",
    ),
    Entry(
        &["passwordRejected"],
        "服务器未接受密码，请重新输入。",
        "The server didn't accept the password. Enter it again.",
    ),
    Entry(
        &["passwordNotSaved"],
        "登录成功，密码未保存。",
        "Logged in, but the password wasn't saved.",
    ),
    Entry(
        &["keyRejected"],
        "服务器未接受此密钥。",
        "The server didn't accept the key.",
    ),
    Entry(
        &["agentLogin"],
        "无法使用密钥代理登录。",
        "Couldn't log in with the SSH agent.",
    ),
    Entry(
        &["agentUnavailable"],
        "无法连接密钥代理。",
        "Couldn't reach the SSH agent.",
    ),
    Entry(
        &["agentEmpty"],
        "密钥代理中暂无密钥。",
        "The SSH agent has no keys.",
    ),
    Entry(
        &["agentRefused"],
        "密钥代理拒绝签名。",
        "The SSH agent declined to sign.",
    ),
    Entry(&["timeout", "stale"], "登录已超时。", "Login timed out."),
    Entry(
        &["opening"],
        "登录成功，无法打开终端。",
        "Logged in, but couldn't open a terminal.",
    ),
    // Starting mosh.
    Entry(
        &["moshNoReply"],
        "未收到 mosh 服务器的 UDP 响应。请确认目标主机的 UDP 端口（默认 60000–61000）可以访问。",
        "No UDP response from the mosh server. Check that its UDP ports (60000–61000 by default) are reachable.",
    ),
    Entry(
        &["moshMissing"],
        "远端未找到 mosh-server，请检查是否已安装，以及 PATH 是否包含它。",
        "mosh-server wasn't found on the host. Check that it is installed and in PATH.",
    ),
    Entry(
        &["moshResolve"],
        "本机无法解析目标主机名。mosh 需要直连目标主机，请改用 SSH。",
        "Couldn't resolve the destination hostname on this device. mosh needs a direct connection. Use SSH instead.",
    ),
    Entry(
        &["moshTimeout"],
        "mosh-server 响应超时。",
        "mosh-server timed out.",
    ),
    Entry(&["moshFailed"], "无法启动 mosh。", "Couldn't start mosh."),
    // Saved hosts and their fields.
    Entry(
        &["conflict"],
        "主机信息已变更。请刷新主机列表。",
        "Host details changed. Refresh the host list.",
    ),
    Entry(
        &["missing"],
        "未找到此主机。请刷新主机列表。",
        "Host not found. Refresh the host list.",
    ),
    Entry(
        &["unsupported"],
        "不支持此主机的连接设置。",
        "The connection settings for this host are unsupported.",
    ),
    Entry(
        &["invalid"],
        "主机信息无效。请检查输入。",
        "Invalid host details. Check the fields.",
    ),
    Entry(&["read"], "无法读取主机数据。", "Couldn't read host data."),
    Entry(&["write"], "无法保存更改。", "Couldn't save changes."),
    Entry(
        &["busy"],
        "终端正忙，请重试。",
        "The terminal is busy. Try again.",
    ),
    Entry(
        &["operation"],
        "无法完成操作。",
        "Unable to complete the request.",
    ),
    Entry(&["user"], "请填写用户名。", "Enter a username."),
    Entry(
        &["address"],
        "请填写有效的主机地址。",
        "Enter a valid host address.",
    ),
    Entry(
        &["port"],
        "请填写 1–65535 之间的端口。",
        "Enter a port from 1 to 65535.",
    ),
    Entry(
        &["forwardPorts"],
        "转发端口无效。",
        "Invalid forward ports.",
    ),
    Entry(
        &["jumpCycle"],
        "跳板机形成循环。",
        "The jump hosts form a loop.",
    ),
    Entry(
        &["jumpChain"],
        "仅支持一台跳板机。",
        "Only one jump host is supported.",
    ),
    Entry(
        &["jumpMissing"],
        "跳板机已删除。请重新选择。",
        "The jump host was deleted. Select another host.",
    ),
    Entry(
        &["jumpUnsupported"],
        "不支持此跳板机的连接设置。",
        "This jump host's connection settings are unsupported.",
    ),
    Entry(
        &["jumpKeyMissing"],
        "未找到跳板机的私钥。",
        "The jump host's private key is missing.",
    ),
    Entry(
        &["selectJump"],
        "请选择跳板机。",
        "Select a jump host.",
    ),
    Entry(
        &["selectAuth"],
        "请选择认证方式。",
        "Select an authentication method.",
    ),
    // Keys.
    Entry(&["selectKey"], "请选择私钥。", "Select a private key."),
    Entry(
        &["keyChanged"],
        "密钥已变更。请重新选择。",
        "The key has changed. Select it again.",
    ),
    Entry(
        &["keyMissing"],
        "未找到私钥。请重新选择。",
        "Private key not found. Select another key.",
    ),
    Entry(
        &["keyFile"],
        "无法读取私钥文件。",
        "Couldn't read the private key file.",
    ),
    Entry(
        &["keyRead"],
        "无法读取已保存的密钥。",
        "Couldn't read saved keys.",
    ),
    Entry(&["keyName"], "请填写密钥名称。", "Enter a key name."),
    Entry(
        &["keySize"],
        "私钥超过 256 KiB。",
        "The private key exceeds 256 KiB.",
    ),
    Entry(
        &["keyExists"],
        "密钥名称已使用。",
        "This key name is already in use.",
    ),
    Entry(
        &["keyInUse"],
        "此密钥正在使用。",
        "This key is in use.",
    ),
    Entry(
        &["wrongPassphrase"],
        "私钥口令错误。",
        "Incorrect key passphrase.",
    ),
    Entry(
        &["passphraseRequired"],
        "请输入私钥口令。",
        "Enter the key passphrase.",
    ),
    Entry(
        &["invalidKey"],
        "私钥无效或格式不受支持。",
        "Invalid or unsupported private key.",
    ),
    Entry(&["generate"], "无法生成密钥。", "Couldn't generate a key."),
    // The SSH configuration.
    Entry(
        &["config.read", "import.read"],
        "无法读取 SSH 配置。",
        "Couldn't read the SSH configuration.",
    ),
    Entry(
        &["permission"],
        "无法确认 SSH 配置的文件权限。请检查文件及引用。",
        "Couldn't verify permissions. Check the SSH configuration and included files.",
    ),
    Entry(
        &["too_large"],
        "SSH 配置过大，无法读取。",
        "The SSH configuration is too large to read.",
    ),
    Entry(
        &["config.unsupported", "import.unsupported"],
        "部分 SSH 配置项不受支持。",
        "Some SSH configuration options aren't supported.",
    ),
    Entry(
        &["config.busy", "import.busy"],
        "SSH 配置正在更新，请稍后重试。",
        "The SSH configuration is changing. Try again shortly.",
    ),
    Entry(
        &["systemConfigUnreadable"],
        "无法读取系统 SSH 配置。",
        "Couldn't read the system SSH configuration.",
    ),
    // Why an entry of the configuration is left to ssh.
    Entry(
        &["config.JumpChain"],
        "仅支持一台跳板机。",
        "Only one jump host is supported.",
    ),
    Entry(
        &["config.JumpLoop"],
        "跳板机相互引用。",
        "Its jump hosts lead back to each other.",
    ),
    Entry(
        &["import.file"],
        "无法读取所选文件。",
        "Couldn't read the selected files.",
    ),
    // Managing remote sessions.
    Entry(
        &["manage.exists"],
        "已有同名的远端会话。",
        "A remote session with this name already exists.",
    ),
    Entry(
        &["manage.invalid"],
        "请填写远端会话名，不能包含点或冒号。",
        "Enter a remote session name without dots or colons.",
    ),
    Entry(
        &["manage.unknown"],
        "无法确认操作结果。请刷新远端会话列表。",
        "Couldn't confirm the result. Refresh the remote session list.",
    ),
    Entry(
        &["manage.stale"],
        "远端会话已变更，请重新选择。",
        "Remote sessions changed. Select again.",
    ),
    Entry(
        &["manage.review"],
        "远端会话列表已变更，请确认名称后重试。",
        "The remote session list changed. Check the name and try again.",
    ),
    Entry(
        &["manage.notInstalled"],
        "未安装 tmux。",
        "tmux isn't installed.",
    ),
    Entry(
        &["remoteUnsupported"],
        "服务器不支持远端会话。",
        "The server doesn't support remote sessions.",
    ),
    Entry(
        &["manage.read"],
        "无法读取远端会话。",
        "Couldn't read remote sessions.",
    ),
    // The window, its settings and its layout.
    Entry(
        &["start.terminal"],
        "无法初始化终端，请重新启动应用。",
        "Couldn't initialize the terminal. Restart the app.",
    ),
    Entry(
        &["settings.read", "storage.read"],
        "无法读取设置，已使用默认设置。",
        "Couldn't read settings. The defaults are in use.",
    ),
    Entry(
        &["settings.invalid"],
        "设置无效。请检查输入。",
        "Invalid settings. Check your input.",
    ),
    Entry(
        &["settings.write", "storage.write"],
        "设置未保存。",
        "Settings weren't saved.",
    ),
    Entry(
        &["storage.recovered"],
        "已恢复设置。",
        "Settings restored.",
    ),
    Entry(
        &["storage.tooBroad"],
        "其他用户可以访问设置目录。",
        "Other users have access to the settings folder.",
    ),
    Entry(
        &["storage.unverified"],
        "无法确认设置目录的权限。",
        "Couldn't verify permissions on the settings folder.",
    ),
    Entry(
        &["storage.layoutWrite"],
        "窗口布局未保存。",
        "The window layout wasn't saved.",
    ),
    // The key for saved data, in the keyring of a Linux desktop.
    Entry(
        &["keyring.denied"],
        "未获准访问密钥环。",
        "Keyring access was denied.",
    ),
    Entry(
        &["keyring.locked"],
        "请解锁密钥环后重试。",
        "Unlock the keyring and try again.",
    ),
    Entry(
        &["keyring.missing"],
        "本机资料的密钥缺失或无效。",
        "The key for saved data is missing or invalid.",
    ),
    Entry(
        &["keyring.unavailable"],
        "密钥环不可用。",
        "The keyring is unavailable.",
    ),
    Entry(
        &["layout.read"],
        "无法恢复上次的窗口。",
        "Couldn't restore the previous window.",
    ),
    // The clipboard and dropped files.
    Entry(&["paste.timeout"], "读取剪贴板超时，未粘贴。", "Reading the clipboard timed out. Nothing was pasted."),
    Entry(
        &["paste.clipboard"],
        "无法粘贴剪贴板内容。",
        "Couldn't paste from the clipboard.",
    ),
    Entry(
        &["paste.interrupted"],
        "粘贴中断，部分内容未发送。",
        "Paste interrupted. Some of the text wasn't sent.",
    ),
    Entry(
        &["drop.clipboard"],
        "文件路径无效，未插入。",
        "Invalid file path. Nothing was inserted.",
    ),
    Entry(
        &["paste.too_large", "drop.too_large"],
        "内容过大，未插入。",
        "The content is too large. Nothing was inserted.",
    ),
    Entry(
        &["paste.path_quoting", "drop.path_quoting"],
        "无法确定此 Shell 的路径引号规则，未插入文件路径。",
        "Unknown quoting rules for this shell. No paths were inserted.",
    ),
    Entry(
        &["paste.megapixels", "upload.megapixels"],
        "图片超过 7500 万像素，无法粘贴。",
        "The image has more than 75 megapixels and can't be pasted.",
    ),
    Entry(
        &["paste.localSsh", "drop.localSsh"],
        "此主机由本机 ssh 连接，无法上传文件和图片。",
        "Files and images can't be uploaded through local ssh.",
    ),
    Entry(
        &["paste.telnet", "drop.telnet"],
        "Telnet 会话无法上传文件和图片。",
        "Files and images can't be uploaded in a Telnet session.",
    ),
    Entry(
        &["paste.windowsServer", "drop.windowsServer"],
        "暂不支持向 Windows 服务器上传文件和图片。",
        "Uploading files and images to Windows servers isn't supported yet.",
    ),
    Entry(
        &["paste.uploading", "drop.uploading"],
        "正在上传，请在完成后重试。",
        "An upload is in progress. Try again when it finishes.",
    ),
    // Files sent to a remote terminal.
    Entry(
        &["upload.folder"],
        "目录无法上传，未上传任何文件。",
        "Folders can't be uploaded. No files were uploaded.",
    ),
    Entry(
        &["upload.source"],
        "无法读取要上传的文件。",
        "Couldn't read the files to upload.",
    ),
    Entry(
        &["upload.clipboard"],
        "无法读取剪贴板中的图片。",
        "Couldn't read the image on the clipboard.",
    ),
    Entry(
        &["upload.too_large"],
        "图片过大，未上传。",
        "The image is too large. Nothing was uploaded.",
    ),
    Entry(
        &["upload.unsafe"],
        "服务器上的临时目录归属或权限异常，未上传。",
        "The temporary folder on the server has an unexpected owner or permissions. Nothing was uploaded.",
    ),
    Entry(
        &["upload.write"],
        "服务器无法写入 /tmp，未上传。请检查可用空间和权限。",
        "The server couldn't write to /tmp. Nothing was uploaded. Check its free space and permissions.",
    ),
    Entry(
        &["upload.noSftp", "files.noSftp"],
        "此服务器无法使用文件传输（SFTP）。",
        "File transfer (SFTP) is unavailable on this server.",
    ),
    Entry(
        &["upload.login"],
        "重新登录 SSH 后才能上传。",
        "Log in to SSH again to upload.",
    ),
    Entry(
        &["upload.disconnected"],
        "连接已断开，未完成上传。",
        "Disconnected. The upload did not finish.",
    ),
    Entry(&["upload.failed"], "上传失败。", "Upload failed."),
    Entry(
        &["copy.clipboard"],
        "剪贴板不可用，未复制。",
        "The clipboard is unavailable. Nothing was copied.",
    ),
    Entry(
        &["copy.too_large"],
        "选中的内容过大，未复制。",
        "The selection is too large. Nothing was copied.",
    ),
    // The terminal and its sessions.
    Entry(
        &["terminal.ime"],
        "输入法不可用。",
        "Text input is unavailable.",
    ),
    Entry(
        &["terminal.input", "terminal.too_large"],
        "输入未送达终端。",
        "The input didn't reach the terminal.",
    ),
    Entry(
        &["terminal.title"],
        "标题过长或包含不支持的字符。",
        "The title is too long or has unsupported characters.",
    ),
    Entry(
        &["terminal.resize"],
        "无法调整终端大小。",
        "Couldn't resize the terminal.",
    ),
    Entry(
        &["terminal.render", "terminal.surface", "terminal.frame"],
        "无法显示终端。",
        "Couldn't display the terminal.",
    ),
    // A session can't be opened again from where it is.
    Entry(
        &["session.missing"],
        "主机列表中已无此主机。如仍需要，请在主机页重新添加。",
        "This host is no longer in the host list. Add it again in Hosts if needed.",
    ),
    Entry(
        &["session.conflict"],
        "主机信息已变更。请从主机页重新打开。",
        "Host details changed. Open the host again from Hosts.",
    ),
    // An entry of the configuration can't be added or edited in Hosts.
    Entry(
        &["session.config.missing", "session.config.conflict"],
        "SSH 配置已变更。请在主机页确认后重新连接。",
        "The SSH configuration changed. Check the host in Hosts before reconnecting.",
    ),
    Entry(
        &["launch.busy"],
        "暂时无法打开会话，请重试。",
        "Can't open the session right now. Try again.",
    ),
    Entry(
        &[
            "launch.start",
            "launch.missing",
            "launch.denied",
            "launch.blocked",
            "launch.rejected",
            "launch.unsupported",
            "duplicate.start",
            "duplicate.denied",
            "duplicate.blocked",
            "duplicate.rejected",
            "duplicate.unsupported",
        ],
        "无法打开会话。",
        "Couldn't open the session.",
    ),
    Entry(
        &["disconnect.unsupported"],
        "无法断开此会话的连接。",
        "Couldn't close the connection of this session.",
    ),
    Entry(
        &["disconnect.stale"],
        "远端会话已变更，未断开连接。",
        "The remote session changed. The connection wasn't closed.",
    ),
    Entry(
        &["hosts.conflict"],
        "主机已保存，未连接。请重新选择主机。",
        "The host was saved but not connected. Select the host again.",
    ),
    Entry(
        &["shells.read"],
        "无法刷新 Shell 列表。",
        "Couldn't refresh the shell list.",
    ),
    // Checking for updates.
    Entry(
        &["update.tlsUnavailable"],
        "系统缺少 TLS 组件，无法检查更新。可前往 GitHub 下载。",
        "System TLS support is missing. Download updates from GitHub.",
    ),
    Entry(&["update.none"], "暂无公开版本。", "No public releases."),
    Entry(
        &["update.limited"],
        "请求过于频繁，请稍后重试。",
        "Too many requests. Try again later.",
    ),
    Entry(
        &["update.server"],
        "服务器暂时不可用，请稍后重试。",
        "The server is unavailable. Try again later.",
    ),
    Entry(
        &["update.unreadable"],
        "无法读取版本信息。",
        "Couldn't read the version info.",
    ),
    Entry(
        &["update.timeout"],
        "连接超时。",
        "The connection timed out.",
    ),
    Entry(
        &["update.certificate"],
        "服务器证书不受信任。",
        "The server certificate isn't trusted.",
    ),
    Entry(
        &["update.network"],
        "无法连接服务器，请检查网络。",
        "Couldn't reach the server. Check your network.",
    ),
    // Crash reports.
    Entry(
        &["report.clipboard"],
        "剪贴板不可用，未复制记录。",
        "The clipboard is unavailable. The report wasn't copied.",
    ),
    Entry(
        &["report.write"],
        "无法保存记录。",
        "Couldn't save the report.",
    ),
    Entry(
        &["report.delete"],
        "无法删除记录。",
        "Couldn't delete the report.",
    ),
];

/// Copy the shared text for an error code. Returns its length in UTF-16 units
/// or zero for an unknown code. Takes no host and runs on any thread.
///
/// # Safety
/// A non-null code must point to len readable bytes. A non-null out must
/// be aligned and writable for units UTF-16 code units.
#[cfg_attr(any(windows, target_os = "macos"), unsafe(no_mangle))]
pub unsafe extern "C" fn moke_message(
    code: *const u8,
    len: usize,
    chinese: i32,
    out: *mut u16,
    units: usize,
) -> i32 {
    use std::{
        panic::{AssertUnwindSafe, catch_unwind},
        ptr, slice,
    };
    catch_unwind(AssertUnwindSafe(|| {
        if code.is_null() || len > 64 || (out.is_null() && units != 0) {
            return 0;
        }
        let code = std::str::from_utf8(unsafe { slice::from_raw_parts(code, len) });
        let Some(text) = code.ok().and_then(|code| text(code, chinese != 0)) else {
            return 0;
        };
        let text = text.encode_utf16().collect::<Vec<_>>();
        if text.len() <= units {
            unsafe { ptr::copy_nonoverlapping(text.as_ptr(), out, text.len()) }
        }
        text.len() as i32
    }))
    .unwrap_or(0)
}

#[test]
fn text_lookup_never_writes_a_partial_message() {
    let code = b"trustNotSaved";
    let mut out = [0u16; 128];
    // SAFETY: live slice lengths match each call, including the short buffer.
    unsafe {
        let count = moke_message(code.as_ptr(), code.len(), 1, out.as_mut_ptr(), 1);
        assert!(count > 1 && out.iter().all(|v| *v == 0));
        assert_eq!(
            moke_message(code.as_ptr(), code.len(), 1, out.as_mut_ptr(), 128),
            count
        );
        assert_eq!(
            String::from_utf16(&out[..count as usize]).unwrap(),
            text("trustNotSaved", true).unwrap()
        );
        assert_eq!(
            moke_message(std::ptr::null(), 1, 0, out.as_mut_ptr(), 128),
            0
        );
    }
}

#[test]
fn every_code_has_one_sentence_in_both_languages() {
    let mut seen = std::collections::HashSet::new();
    for Entry(codes, zh, en) in TEXTS.iter().chain(NETWORK_TEXTS) {
        assert!(!codes.is_empty() && zh.ends_with('。') && en.ends_with('.'));
        assert!(!en.contains(|c: char| ('\u{4e00}'..='\u{9fff}').contains(&c)));
        for code in *codes {
            assert!(seen.insert(*code), "{code} has two entries");
        }
    }
    assert_eq!(text("hostRefused", true), Some("目标主机拒绝连接。"));
    assert_eq!(text("", false), text("disconnected", false));
    // A place without a text of its own takes the common one.
    assert_ne!(text("manage.stale", false), text("stale", false));
    assert_eq!(text("manage.write", true), text("write", true));
    // A session has no list to refresh. The code of one can have a place itself.
    assert_ne!(text("session.missing", true), text("missing", true));
    assert_eq!(text("session.launch.start", true), text("launch.start", true));
    let entry = text("session.config.missing", true);
    assert_ne!(entry, text("session.missing", true));
    assert_eq!(entry, text("session.config.conflict", true));
    // The configuration itself can be busy as well, which is something else.
    assert_eq!(text("session.config.busy", true), text("busy", true));
    assert_ne!(text("session.config.busy", true), text("config.busy", true));
    assert_eq!(text("manage.other", true), None);
}

#[test]
fn control_login_shows_only_actionable_failures() {
    for zh in [false, true] {
        assert_eq!(text("control.stale", zh), None);
        assert_eq!(text("control.controlChallenge", zh), None);
        assert_eq!(text("control.auth", zh), text("auth", zh));
    }
}

#[test]
fn every_network_error_has_its_own_text_in_both_languages() {
    use moke_domain::network::codes::NetCode;

    for chinese in [true, false] {
        let translated = |code: &str| {
            let value = text(code, chinese).unwrap_or_else(|| panic!("no text for {code}"));
            assert!(!value.is_empty(), "{code}");
            value
        };
        for code in NetCode::all().map(NetCode::as_str).chain([
            "networkRead",
            "networkMissing",
            "bridgeLost",
            "inUse",
            "loginPaused",
            "loginStoreUnreadable",
            "loginStoreEncryption",
            "loginStoreMissing",
            "loginStoreConflict",
            "loginStoreDuplicate",
            "loginStoreLimit",
            "loginStoreInvalid",
            "loginStoreIo",
            "checking",
        ]) {
            assert_eq!(translated(code), translated(&format!("network.{code}")));
        }
        for code in [
            "read",
            "write",
            "missing",
            "invalid",
            "conflict",
            "stale",
            "busy",
            "cancelled",
            "closed",
            "unconfirmed",
            "duplicateNetwork",
            "limit",
            "nameRequired",
            "control",
            "authKey",
            "device",
            "address",
            "port",
            "proxyUser",
            "proxyPassword",
            "ca",
            "proxyCredentials",
            "uploadPending",
            "uploadStopped",
            "panic",
        ] {
            let specific = translated(&format!("network.{code}"));
            assert_ne!(Some(specific), text(code, chinese), "{code}");
        }
        assert_eq!(text("network.user", chinese), None);
    }
    for Entry(codes, zh, en) in NETWORK_STATES {
        assert!(!zh.ends_with('。') && !en.ends_with('.'), "{codes:?}");
    }
}

#[test]
fn each_login_failure_has_a_message() {
    for &code in crate::catalog::LOGIN_FAILURES {
        for chinese in [false, true] {
            assert!(text(code, chinese).is_some(), "{code}");
        }
    }
}

#[test]
fn upload_messages_cover_each_failure() {
    for &code in crate::catalog::upload::UPLOAD_FAILURES {
        let key = format!("upload.{code}");
        assert!(TEXTS.iter().any(|entry| entry.0.contains(&key.as_str())), "{key}");
        for chinese in [false, true] {
            let own = text(&key, chinese);
            assert!(own.is_some(), "{key}");
            assert!(code == "failed" || own != text(code, chinese), "{key}");
        }
    }
}
