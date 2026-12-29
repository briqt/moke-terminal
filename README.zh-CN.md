<div align="center">

# Moke Terminal

**跨平台原生终端，支持本机 Shell、SSH、mosh 与 Telnet，内置 Tailscale。**<br/>
共用 Rust 内核，各平台采用原生界面。

[![CI](https://github.com/briqt/moke-terminal/actions/workflows/ci.yml/badge.svg)](https://github.com/briqt/moke-terminal/actions/workflows/ci.yml)
[![正式版](https://img.shields.io/github/v/release/briqt/moke-terminal?sort=semver&label=%E6%AD%A3%E5%BC%8F%E7%89%88)](https://github.com/briqt/moke-terminal/releases/latest)
[![预览版](https://img.shields.io/github/v/release/briqt/moke-terminal?include_prereleases&sort=semver&label=%E9%A2%84%E8%A7%88%E7%89%88)](https://github.com/briqt/moke-terminal/releases?q=prerelease%3Atrue)
[![许可证](https://img.shields.io/badge/license-GPL--3.0--or--later-blue)](LICENSE)

[平台支持](#平台支持) · [安装](#安装) · [功能](#功能) · [架构](#架构) · [文档](#文档)

[English](README.md) · **简体中文**

<img src="docs/screenshot-connections.png" alt="主机" width="19%"/> <img src="docs/screenshot-terminal.png" alt="终端" width="19%"/> <img src="docs/screenshot-tmux.png" alt="远端会话" width="19%"/> <img src="docs/screenshot-files.png" alt="远端文件" width="19%"/> <img src="docs/screenshot-appearance.png" alt="外观（浅色主题）" width="19%"/>
<br/><sub>Android 版：主机、终端、远端会话、远端文件、外观</sub>

</div>

## 平台支持

| 平台 | 状态 | 下载 |
|---|---|---|
| Android<br/><sub>Android 11+，arm64-v8a</sub> | 正式版 | [最新正式版][stable] |
| Windows<br/><sub>Windows 10 2004+，x64</sub> | 预览版 | [最新预览版][pre] |
| macOS | 开发中 | — |
| Linux | 开发中 | — |
| iOS、iPadOS | 计划中 | — |
| HarmonyOS | 计划中 | — |

## 安装

- **Android**：下载 `moke-terminal-<tag>.apk` 并安装。从 0.3.0 及更早版本升级时，请先阅读[从旧版应用迁移](docs/android.zh-CN.md#从旧版应用迁移)。
- **Windows**：下载 `moke-terminal-<tag>-windows-x64-setup.exe` 并运行。仅为当前用户安装，无需管理员权限。安装程序尚未签名，系统可能提示未知发布者；启用「智能应用控制」的电脑会拦截安装。

<details>
<summary>验证安装包</summary>

发布文件附有构建来源证明（SLSA Provenance），可使用 GitHub CLI 验证：

```bash
gh attestation verify moke-terminal-<tag>.apk --repo briqt/moke-terminal
```

自 0.3.1-rc.4 起，每个版本同时提供 `SHA256SUMS.txt`。v0.3.0-rc.1 及更早版本使用旧仓库名构建：文件名为 `moke-<tag>.apk`，验证时仓库填写 `briqt/moke`。

</details>

## 功能

| | Android | Windows |
|---|---|---|
| 本机 Shell | — | PowerShell、命令提示符、WSL、Git Bash |
| SSH 认证 | 密码、SSH 密钥、Tailscale SSH | 密码、SSH 密钥、密钥代理 |
| SSH 跳板机 | ✓ | ✓ |
| SSH 密钥管理 | 生成、导入 | 生成、导入 |
| SSH 配置文件 | 导入 | 自动读取，不修改原文件 |
| mosh | ✓ | — |
| Telnet | ✓ | — |
| 内置 Tailscale | ✓ | — |
| 代理 | HTTP、HTTPS、SOCKS4、SOCKS5 | — |
| tmux 远端会话 | 打开、新建、重命名、结束 | 打开、新建、重命名 |
| 会话提醒 | 列表标记、系统通知 | 列表标记 |
| 远端文件（SFTP） | 浏览、断点续传、预览、编辑 | — |
| 端口转发 | ✓ | — |
| 滚屏历史查找 | ✓ | ✓ |
| 链接与路径识别 | ✓ | — |
| 图片与文件粘贴上传 | ✓ | — |
| 加密配置备份 | WebDAV、本机文件 | — |
| 应用内更新 | ✓ | — |
| 外观 | 浅色与深色、色调、字体、配色方案 | 浅色与深色、透明效果、字号 |
| 界面语言 | 14 种 | 简体中文、英语 |

功能以当前源码为准，部分仅在预览版中提供，详见[更新日志](CHANGELOG.zh-CN.md)。

## 隐私与安全

- 密码、私钥与网络凭据加密存储，加密密钥由 Android Keystore 或 Windows DPAPI 保护。
- 无需注册账号，不收集使用数据。
- 崩溃报告仅保存在本机。Android 版可由用户选择是否发送。

<a id="程序等你时收到提醒"></a>

## 会话提醒

后台会话中的程序响铃或发送通知时，会话列表会标记该会话，Android 版同时发送系统通知。

多数程序默认不响铃，需在程序设置中将通知方式设为终端响铃。可运行 `sleep 5; printf '\a'` 并切换到其他会话进行测试。更多说明见 [Android 使用文档](docs/android.zh-CN.md#会话提醒)。

## 架构

```mermaid
flowchart TB
    android["<b>Android</b><br/>Kotlin · Jetpack Compose"]
    windows["<b>Windows</b><br/>C# · WinUI 3"]
    later["<b>macOS · Linux</b><br/>开发中"]:::pending

    desktop["<b>桌面共用层</b> · Rust<br/>本机 Shell · SSH 配置"]
    core["<b>共用内核</b> · Rust<br/>会话管理 · tmux<br/>文件传输 · 数据存储<br/>终端引擎<br/>SSH · SFTP · mosh · Telnet"]
    net["<b>内置网络</b> · Go<br/>Tailscale · 代理"]

    android --->|UniFFI| core
    windows -->|C ABI| desktop
    later -.-> desktop
    desktop --> core
    core --> net

    classDef pending stroke-dasharray: 5 5
```

<sub>虚线为开发中的部分。Windows 版尚未集成内置网络。</sub>

- **共用内核**：协议、终端仿真、文件传输与会话管理由 Rust 实现，各平台共用同一份代码。
- **原生界面**：各平台使用原生 UI 框架，不采用网页套壳或跨平台 UI 框架。仅 Android 的文件预览与编辑器使用系统 WebView。
- **增量渲染**：内核复用未变化的行。Windows 版由独立线程渲染，仅在可见内容变化时重绘。

### 技术栈

| 模块 | 技术栈 |
|---|---|
| Android | Kotlin、Jetpack Compose，终端视图使用 Canvas 绘制 |
| Windows | C#、WinUI 3、Native AOT，终端视图使用 Direct2D 与 DirectWrite 绘制 |
| macOS（开发中） | Swift、AppKit |
| Linux（开发中） | Rust、GTK 4、libadwaita |
| 共用内核 | Rust，SSH 与 SFTP 基于 russh，终端仿真基于 libghostty-vt，mosh 客户端为独立实现 |
| 内置网络 | Go，基于 Tailscale tsnet |
| 语言绑定 | UniFFI（Kotlin）、C ABI（Windows） |
| 本机伪终端 | ConPTY（Windows） |

目录结构与构建方法见 [CONTRIBUTING](CONTRIBUTING.zh-CN.md#目录结构)。

## 文档

- [Android 使用文档](docs/android.zh-CN.md)
- [Windows 使用文档](docs/windows.zh-CN.md)
- [更新日志](CHANGELOG.zh-CN.md)
- [参与贡献](CONTRIBUTING.zh-CN.md)

## 反馈

问题反馈与功能建议请提交 [Issue](https://github.com/briqt/moke-terminal/issues)，安全漏洞请按[安全策略](SECURITY.md)私下报告。本项目不接受外部 Pull Request，说明见 [CONTRIBUTING](CONTRIBUTING.zh-CN.md#反馈)。

## 社区

[学 AI，上 Linux DO](https://linux.do/)

## 许可证

Moke Terminal 以 **GPL-3.0-or-later** 发布，见 [LICENSE](LICENSE)。`terminal-view/` 模块采用 Apache-2.0。各目录的许可见 [COPYRIGHT](COPYRIGHT.md)，第三方组件见 [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES.zh-CN.md)。

[stable]: https://github.com/briqt/moke-terminal/releases/latest
[pre]: https://github.com/briqt/moke-terminal/releases?q=prerelease%3Atrue
