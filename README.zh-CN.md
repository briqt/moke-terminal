<div align="center">

# Moke Terminal

**开源的跨平台原生终端与 SSH 客户端，支持本机 Shell、mosh 与 Telnet，内置 Tailscale。**

为 Android、Windows、macOS 与 Linux 分别开发原生界面，共用高性能 Rust 内核。

[![CI](https://github.com/mokelabs/moke-terminal/actions/workflows/ci.yml/badge.svg)](https://github.com/mokelabs/moke-terminal/actions/workflows/ci.yml)
[![正式版](https://img.shields.io/github/v/release/mokelabs/moke-terminal?sort=semver&label=%E6%AD%A3%E5%BC%8F%E7%89%88)](https://github.com/mokelabs/moke-terminal/releases/latest)
[![预览版](https://img.shields.io/github/v/release/mokelabs/moke-terminal?include_prereleases&filter=*-rc.*&sort=semver&label=%E9%A2%84%E8%A7%88%E7%89%88)](https://github.com/mokelabs/moke-terminal/releases?q=prerelease%3Atrue)
[![许可证](https://img.shields.io/badge/license-GPL--3.0--or--later-blue)](LICENSE)

[功能](#功能) · [下载](#下载) · [架构](#架构) · [隐私与安全](#隐私与安全) · [文档](#文档)

[English](README.md) · **简体中文**

<img src="docs/screenshot-terminal.png" alt="Android：终端" width="21.6%"> <img src="docs/screenshot-windows.en.png" alt="Windows：本机与远端主机的会话" width="75%">

</div>

## 功能

- **原生界面**：各平台采用系统原生框架独立开发，遵循系统的窗口、菜单与输入习惯。Android 版针对触屏与平板设计，桌面版针对键盘操作与多会话设计。
- **SSH**：支持密码与密钥认证、跳板机和端口转发，可导入 SSH 配置。
- **mosh**：客户端为 Rust 独立实现，支持预测回显，切换网络后可恢复连接。
- **远端会话**：配合服务器上的 tmux，断开连接后程序继续运行，可从其他设备重新接入。
- **网络**：内置 Tailscale，无需另装客户端；支持按主机设置 HTTP 与 SOCKS 代理。
- **终端**：支持滚屏历史查找、链接识别、多套配色与<a id="程序等你时收到提醒"></a>[会话提醒](docs/android.zh-CN.md#会话提醒)。
- **文件**：可在会话中上传图片与文件。Android 版还支持浏览、下载、预览和编辑远端文件。

### 平台支持

<img src="docs/screenshot-macos.en.png" alt="macOS：本机与远端主机的会话" width="49%"> <img src="docs/screenshot-linux.en.png" alt="Linux：本机与远端主机的会话" width="49%">

| | Android | iOS | HarmonyOS | Windows | macOS | Linux |
|---|:---:|:---:|:---:|:---:|:---:|:---:|
| 原生框架 | Jetpack Compose | 计&#8288;划&#8288;中 | 计划中 | WinUI 3 | AppKit | GTK 4 |
| 本机 Shell | — | — | — | ✓ | ✓ | ✓ |
| SSH、mosh、Telnet | ✓ | — | — | ✓ | ✓ | ✓ |
| tmux 远端会话 | ✓ | — | — | ✓ | ✓ | ✓ |
| Tailscale、代理、端口转发 | ✓ | — | — | ✓ | ✓ | ✓ |
| 远端文件管理 | ✓ | — | — | 开发中 | 开发中 | 开&#8288;发&#8288;中 |
| 配置加密备份 | ✓ | — | — | 计划中 | 计划中 | 计&#8288;划&#8288;中 |

## 下载

| 平台 | 正式版 | 预览版 | 架构 | 系统要求 |
|---|:---:|:---:|---|---|
| Android | [下载][stable] | [下载][pre] | arm64 | Android 11 及以上 |
| Windows | [下载][stable] | [下载][pre] | x64、arm64 | Windows 10 2004 及以上 |
| macOS | [下载][stable] | [下载][pre] | arm64 | macOS 15 及以上，Apple 芯片 |
| Linux | [下载][stable] | [下载][pre] | x64、arm64 | GTK 4.14、libadwaita 1.5 及以上 |

安装说明：[Android](docs/android.zh-CN.md) · [Windows](docs/windows.zh-CN.md#安装与更新)（安装程序未签名） · [macOS](docs/macos.zh-CN.md#首次打开)（应用未公证） · [Linux](docs/linux.zh-CN.md#安装)（deb、rpm） · [验证安装包](SECURITY.md#中文)

从 0.3.0 及更早版本升级 Android 版，请先阅读[从旧版应用迁移](docs/android.zh-CN.md#从旧版应用迁移)。

## 架构

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/architecture.zh-dark.svg">
  <img src="docs/architecture.zh-light.svg" alt="架构：Android 直接使用共用内核；Windows、macOS、Linux 经桌面共用层使用共用内核；内核调用内置网络" width="100%">
</picture>

Rust 内核负责连接、会话管理、终端仿真与文件传输，各平台只需实现界面与系统集成。终端仿真基于 libghostty-vt，SSH 与 SFTP 基于 russh，内置网络基于 Tailscale tsnet。

在 Apple M5 上，内核单线程解析终端输出的吞吐量约为 280 MB/s（彩色）与 530 MB/s（纯文本），不含绘制（[测量方法](CONTRIBUTING.zh-CN.md#测试与检查)）。

目录结构与构建方法见 [CONTRIBUTING](CONTRIBUTING.zh-CN.md#目录结构)。

## 隐私与安全

- 已保存的凭据和私钥加密存储。各平台分别使用 Android Keystore、Windows DPAPI、macOS 登录钥匙串或 Linux 桌面密钥环保护密钥。
- 连接 SSH 或 mosh 主机时，默认提示确认未知主机的指纹；指纹与已保存的记录不符时，拒绝连接并提示。
- 无需注册账号，不收集使用数据。崩溃报告仅保存在本机。
- 安装包提供构建来源证明与校验和，适用版本与验证方法见[安全策略](SECURITY.md#中文)。

## 文档

- [Android 使用文档](docs/android.zh-CN.md)
- [桌面版使用文档](docs/desktop.zh-CN.md)
- [Windows 使用文档](docs/windows.zh-CN.md)
- [macOS 使用文档](docs/macos.zh-CN.md)
- [Linux 使用文档](docs/linux.zh-CN.md)
- [更新日志](CHANGELOG.zh-CN.md)
- [参与贡献](CONTRIBUTING.zh-CN.md)

## 反馈

问题反馈与功能建议请提交 [Issue](https://github.com/mokelabs/moke-terminal/issues)，安全漏洞请按[安全策略](SECURITY.md#中文)私下报告。本项目不接受外部 Pull Request，说明见 [CONTRIBUTING](CONTRIBUTING.zh-CN.md#反馈)。

## 社区

[学 AI，上 Linux DO](https://linux.do/)

## 许可证

Moke Terminal 以 **GPL-3.0-or-later** 发布，见 [LICENSE](LICENSE)。`terminal-view/` 模块采用 Apache-2.0。各目录的许可见 [COPYRIGHT](COPYRIGHT.md)，第三方组件见 [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES.zh-CN.md)。

[stable]: https://github.com/mokelabs/moke-terminal/releases/latest
[pre]: https://github.com/mokelabs/moke-terminal/releases?q=prerelease%3Atrue
