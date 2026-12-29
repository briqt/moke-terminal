<div align="center">

# Moke Terminal

**原生终端：本机 Shell、SSH、mosh 与 Telnet，内置 Tailscale。**<br/>
同一个 Rust 内核，每个系统各用自己的界面技术写一套界面。

Android 已发布，Windows 为预览版，macOS 与 Linux 开发中。

[![CI](https://github.com/briqt/moke-terminal/actions/workflows/ci.yml/badge.svg)](https://github.com/briqt/moke-terminal/actions/workflows/ci.yml)
[![正式版](https://img.shields.io/github/v/release/briqt/moke-terminal?sort=semver&label=%E6%AD%A3%E5%BC%8F%E7%89%88)](https://github.com/briqt/moke-terminal/releases/latest)
[![预览版](https://img.shields.io/github/v/release/briqt/moke-terminal?include_prereleases&sort=semver&label=%E9%A2%84%E8%A7%88%E7%89%88)](https://github.com/briqt/moke-terminal/releases?q=prerelease%3Atrue)
[![许可](https://img.shields.io/badge/license-GPL--3.0--or--later-blue)](LICENSE)

[安装](#安装) · [支持的系统](#支持的系统) · [功能](#功能) · [架构](#架构) · [使用说明](#使用说明)

[English](README.md) · **简体中文**

<img src="docs/screenshot-connections.png" alt="主机" width="19%"/> <img src="docs/screenshot-terminal.png" alt="终端" width="19%"/> <img src="docs/screenshot-tmux.png" alt="远端会话" width="19%"/> <img src="docs/screenshot-files.png" alt="远端文件" width="19%"/> <img src="docs/screenshot-appearance.png" alt="外观（浅色主题）" width="19%"/>
<br/><sub>Android 版：主机、终端、远端会话、远端文件、外观</sub>

</div>

## 支持的系统

| 系统 | 状态 | 获取 |
|---|---|---|
| Android 手机与平板<br/><sub>Android 11+，arm64-v8a</sub> | 已发布 | [最新正式版][stable] |
| Windows<br/><sub>Windows 10 2004+，x64</sub> | 预览 | [预览版][pre] |
| macOS | 开发中 | |
| Linux | 开发中 | |
| iPhone 与 iPad | 计划中 | |
| 鸿蒙 | 计划中 | |

「开发中」指已经动工，暂无可安装的版本；「计划中」尚未编写代码。以上均不设日期。

## 安装

- **Android**：从[最新正式版][stable]下载 `moke-terminal-<tag>.apk`，按系统提示安装。已安装 0.3.0 或更早版本时请保留旧版，见[从旧版应用迁移](docs/android.zh-CN.md#从旧版应用迁移)。
- **Windows 预览版**：从最新的[预览版][pre]下载 `moke-terminal-<tag>-windows-x64-setup.exe`。仅为当前用户安装，无需管理员权限。程序尚未签名，系统可能提示未知发布者；开启「智能应用控制」的电脑会拦截安装程序。

预览版的发布页同时提供两个系统的文件。Android 版可在应用内更新，默认只检查正式版，也可开启预览版。

<details>
<summary>检查安装包的构建来源</summary>

发布的文件附有构建来源证明，可用 GitHub CLI 检查：

```bash
gh attestation verify moke-terminal-<tag>.apk --repo briqt/moke-terminal
```

自 0.3.1-rc.4 起，每个版本另附 `SHA256SUMS.txt`，列出各文件的 SHA-256 校验值。v0.3.0-rc.1 及更早的版本在仓库改名前构建：文件名为 `moke-<tag>.apk`，仓库写 `briqt/moke`。

</details>

## 功能

| | Android | Windows 预览版 |
|---|---|---|
| 本机 Shell | – | PowerShell、命令提示符、WSL、Git Bash |
| SSH | 密码、密钥或 Tailscale SSH 登录，可经跳板机 | 密码、密钥或密钥代理登录，可经一台跳板机 |
| SSH 配置 | 从文件或粘贴的内容导入 | 自动列出其中的主机，不修改该文件 |
| SSH 密钥 | 生成或导入，多台主机可共用 | 生成或导入，多台主机可共用 |
| mosh | 内置客户端 | – |
| Telnet | ✓ | – |
| Tailscale 与代理 | 内置，不占用系统 VPN | – |
| 远端会话（tmux） | 打开、新建、重命名、结束 | 打开、新建、重命名 |
| 会话列表 | 按主机分组；程序等你时标记并通知 | 按主机分组；标记需要处理的会话 |
| 远端文件（SFTP） | 浏览、断点续传、预览、编辑 | – |
| 端口转发 | ✓ | – |
| 滚屏历史查找 | ✓ | ✓ |
| 链接与上传 | 打开链接，预览远端路径，粘贴或分享文件即可上传 | – |
| 加密的配置备份 | 存到 WebDAV 服务器或文件 | – |
| 应用内更新 | ✓ | – |
| 外观 | 浅色与深色，五种色调，可跟随壁纸；字体与配色 | 浅色与深色，透明效果，字号 |
| 语言 | 14 种，多数为机器翻译 | 简体中文、英语 |

本页按当前源码编写，部分功能可能只在预览版中提供。各版本的内容见[更新日志](CHANGELOG.zh-CN.md)。

保存的密码与私钥加密存储，密钥由系统保管：Android 上是 Android Keystore，Windows 上是当前用户的数据保护。无需注册账号，应用不收集使用数据。崩溃报告只存在本机，Android 版可由你决定是否发送。

## 程序等你时收到提醒

不在查看的会话中，有程序响铃或发出通知时，列表会标记该会话。Android 版还会发送系统通知。

许多程序默认不响铃。请在程序自己的设置中把通知方式选为终端响铃，再测试：运行 `sleep 5; printf '\a'`，并在结束前切换到其他会话。Android 上仍未收到提醒时，见[排查步骤](docs/android.zh-CN.md#程序等你时收到提醒)。

## 架构

```mermaid
flowchart TB
    android["<b>Android</b><br/>Kotlin · Compose"]
    windows["<b>Windows</b><br/>C# · WinUI 3"]
    later["<b>macOS · Linux</b><br/>开发中"]:::pending

    desktop["<b>桌面层</b> · Rust<br/>本机 Shell · SSH 配置"]
    core["<b>共用内核</b> · Rust<br/>会话与 tmux<br/>文件 · 存储规则<br/>终端引擎<br/>SSH · SFTP · mosh · Telnet"]
    net["<b>网络模块</b> · Go<br/>Tailscale · 代理"]

    android --->|UniFFI| core
    windows -->|C 接口| desktop
    later -.-> desktop
    desktop --> core
    core --> net

    classDef pending stroke-dasharray: 5 5
```

实线是代码中已有的部分。Windows 预览版尚未包含网络模块。

| 部分 | 技术 |
|---|---|
| Android 界面 | Kotlin 与 Jetpack Compose，终端视图用 Canvas 绘制 |
| Windows 界面 | C# 与 WinUI 3，预先编译为本机代码；终端用 Direct2D 与 DirectWrite 绘制 |
| macOS 界面（开发中） | Swift 与 AppKit |
| Linux 界面（开发中） | Rust，GTK 4 与 libadwaita |
| 绑定 | Kotlin 经 UniFFI，Windows 经一组 C 接口 |
| 内核 | Rust；SSH 与 SFTP 基于 russh，终端仿真基于 libghostty-vt，mosh 客户端为独立实现 |
| 网络模块 | Go，基于 Tailscale 的 tsnet |
| Windows 本机 Shell | ConPTY |

这些选择与速度和手感的关系：

- 协议、终端仿真和文件传输都是编译后的 Rust 代码，各系统共用同一份。
- 终端与外围界面都是原生的，不由网页或跨平台界面框架绘制，输入法、滚动和窗口的表现与系统其他应用一致。Android 上的文件预览与编辑器是例外，使用系统 WebView。
- 内核每次交出完整的一帧，未变化的行直接复用。Windows 上由单独的线程绘制，可见画面变化时才重绘，未显示的会话不绘制。

目录结构与各系统的构建方法见 [CONTRIBUTING](CONTRIBUTING.zh-CN.md#目录结构)。

## 使用说明

- [Android](docs/android.zh-CN.md)：从旧版应用迁移、内置 Tailscale、mosh、提醒、后台保持连接
- [Windows](docs/windows.zh-CN.md)：本机 Shell、SSH 主机、远端会话、快捷键、复制与粘贴
- [更新日志](CHANGELOG.zh-CN.md)

## 反馈

欢迎通过 [issue](https://github.com/briqt/moke-terminal/issues) 反馈问题、提出建议。安全问题请按 [SECURITY](SECURITY.md) 私下报告。不接受外部 Pull Request，原因见 [CONTRIBUTING](CONTRIBUTING.zh-CN.md)。

## 社区

[学 AI，上 Linux DO](https://linux.do/)

## 许可

Moke Terminal 采用 **GPL-3.0-or-later**，见 [LICENSE](LICENSE)。内置的 `terminal-view/` 模块采用 Apache-2.0。各目录适用的许可见 [COPYRIGHT.md](COPYRIGHT.md)，第三方组件、字体及其许可见 [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES.zh-CN.md)。分发时须遵守各组件许可及对应源码提供义务。

[stable]: https://github.com/briqt/moke-terminal/releases/latest
[pre]: https://github.com/briqt/moke-terminal/releases?q=prerelease%3Atrue
