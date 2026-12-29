// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! The sentence for each error code of the desktop layer, in one place for
//! every shell. A shell looks the text up and never words a code itself.

struct Entry(&'static [&'static str], &'static str, &'static str);

/// The text for `code`, in Chinese or else in English. `None` for a code
/// without one, for which the shell shows its generic failure.
///
/// A code can mean something else in one place. Look it up there with that
/// place in front, as in `config.busy` or `manage.stale`. Without an entry
/// of its own it has the common text. An empty code is a plain disconnect.
pub fn text(code: &str, chinese: bool) -> Option<&'static str> {
    let find = |code: &str| TEXTS.iter().find(|entry| entry.0.contains(&code));
    let Entry(_, zh, en) =
        find(code).or_else(|| code.split_once('.').and_then(|(_, code)| find(code)))?;
    Some(if chinese { zh } else { en })
}

const TEXTS: &[Entry] = &[
    Entry(
        &["systemConfigUnreadable"],
        "无法读取系统 SSH 配置。",
        "Couldn't read the system SSH configuration.",
    ),
    Entry(
        &["clearFailed"],
        "无法清除主机指纹。",
        "Couldn't clear the host fingerprint.",
    ),
    Entry(
        &["operation"],
        "无法完成操作。",
        "Unable to complete the request.",
    ),
    // Reaching the host.
    Entry(&["connect"], "连接失败。", "Connection failed."),
    Entry(
        &["unknownHost"],
        "无法解析主机名。",
        "Couldn't resolve the host name.",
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
    Entry(&["protocol"], "SSH 协议错误。", "SSH protocol error."),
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
        "This jump host’s connection settings are unsupported.",
    ),
    Entry(
        &["jumpKeyMissing"],
        "未找到跳板机的私钥。",
        "The jump host’s private key is missing.",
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
        &["config.read"],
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
        &["config.unsupported"],
        "部分 SSH 配置项不受支持。",
        "Some SSH configuration options aren't supported.",
    ),
    Entry(
        &["config.busy"],
        "SSH 配置正在更新，请稍后重试。",
        "The SSH configuration is changing. Try again shortly.",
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
        &["selectAuth"],
        "请选择认证方式。",
        "Select an authentication method.",
    ),
    Entry(&["selectJump"], "请选择跳板机。", "Select a jump host."),
    Entry(&["keyInUse"], "此密钥正在使用。", "This key is in use."),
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
        &["manage.notInstalled"],
        "未安装 tmux。",
        "tmux isn't installed.",
    ),
    Entry(
        &["manage.read"],
        "无法读取远端会话。",
        "Couldn't read remote sessions.",
    ),
    Entry(
        &["trustNotSaved"],
        "主机指纹未保存，仅本次连接信任此密钥。",
        "Host fingerprint not saved. This key is trusted for this connection only.",
    ),
];

/// Copy the shared text for an error code. Returns its length in UTF-16 units
/// or zero for an unknown code. Takes no host and runs on any thread.
///
/// # Safety
/// A non-null code must point to len readable bytes. A non-null out must
/// be aligned and writable for units UTF-16 code units.
#[cfg_attr(target_os = "macos", unsafe(no_mangle))]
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
    for Entry(codes, zh, en) in TEXTS {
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
    assert_eq!(text("manage.other", true), None);
}
