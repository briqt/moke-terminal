// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

namespace MokeTerminal;

internal static partial class Strings
{
    internal static string Local => Zh ? "本机" : "Local";
    internal static string Hosts => Zh ? "主机" : "Hosts";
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
        "changed" => Zh ? "主机指纹已变更，连接已中止。请核实服务器身份。" :
            "The host key changed. Connection stopped. Verify the server’s identity.",
        "refused" => Zh ? "未信任此主机，连接已中止。" : "Host key rejected. Connection stopped.",
        "auth" => Zh ? "登录失败。请检查用户名和密码。" : "Sign-in failed. Check your username and password.",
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
