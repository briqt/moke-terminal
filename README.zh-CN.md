<div align="center">

# Moke Terminal

**跨平台原生终端，支持本机 Shell、SSH、mosh 与 Telnet，内置 Tailscale。**

共用 Rust 内核，各平台采用原生界面。

[![CI](https://github.com/briqt/moke-terminal/actions/workflows/ci.yml/badge.svg)](https://github.com/briqt/moke-terminal/actions/workflows/ci.yml)
[![正式版](https://img.shields.io/github/v/release/briqt/moke-terminal?sort=semver&label=%E6%AD%A3%E5%BC%8F%E7%89%88)](https://github.com/briqt/moke-terminal/releases/latest)
[![预览版](https://img.shields.io/github/v/release/briqt/moke-terminal?include_prereleases&sort=semver&label=%E9%A2%84%E8%A7%88%E7%89%88)](https://github.com/briqt/moke-terminal/releases?q=prerelease%3Atrue)
[![许可证](https://img.shields.io/badge/license-GPL--3.0--or--later-blue)](LICENSE)

[下载](#下载) · [功能](#功能) · [架构](#架构) · [文档](#文档)

[English](README.md) · **简体中文**

<img src="docs/screenshot-connections.png" alt="Android: 主机" width="18%"> <img src="docs/screenshot-terminal.png" alt="Android: 终端" width="18%"> <img src="docs/screenshot-tmux.png" alt="Android: 远端会话" width="18%"> <img src="docs/screenshot-files.png" alt="Android: 远端文件" width="18%"> <img src="docs/screenshot-appearance.png" alt="Android: 外观" width="18%">

</div>

## 下载

| 平台 | 正式版 | 预览版 | 架构 | 系统要求 |
|---|:---:|:---:|---|---|
| Android | [下载][stable] | [下载][pre] | arm64 | Android 11 及以上 |
| Windows | — | [下载][pre] | x64、arm64 | Windows 10 2004 及以上 |
| macOS | — | [下载][pre] | arm64 | macOS 15 及以上，Apple 芯片 |
| Linux | — | [下载][pre] | x64、arm64 | GTK 4.14、libadwaita 1.5 及以上 |

iOS、iPadOS 与 HarmonyOS 版计划中。

- 从 0.3.0 及更早版本升级 Android 版，请先阅读[从旧版应用迁移](docs/android.zh-CN.md#从旧版应用迁移)。
- Windows 安装程序尚未签名。请按系统架构选择 [Windows 安装包](docs/windows.zh-CN.md#安装与更新)。
- macOS 预览版尚未公证。首次打开时若系统提示无法验证应用，请按 [macOS 使用文档](docs/macos.zh-CN.md#首次打开)操作。
- Linux 提供 deb 与 rpm 安装包，见 [Linux 安装说明](docs/linux.zh-CN.md#安装)。
- 验证安装包的方法见[安全策略](SECURITY.md#中文)。

## 功能

使用 SSH、mosh 或 Telnet 连接主机。服务器安装 tmux 后，断开连接仍可保留远端会话，在另一台设备上继续使用。内置 Tailscale 和代理只供 Moke Terminal 使用。

<a id="程序等你时收到提醒"></a>

| 功能 | Android | Windows | macOS | Linux |
|---|:---:|:---:|:---:|:---:|
| 本机 Shell | — | ✓ | ✓ | ✓ |
| SSH、mosh、Telnet | ✓ | ✓ | ✓ | ✓ |
| 密码、私钥、单级跳板机 | ✓ | ✓ | ✓ | ✓ |
| 导入 SSH 配置 | ✓ | ✓ | ✓ | ✓ |
| 远端会话（tmux） | ✓ | ✓ | ✓ | ✓ |
| 内置 Tailscale、HTTP 与 SOCKS 代理 | ✓ | ✓ | ✓ | ✓ |
| 端口转发 | ✓ | 自动转发 | 自动转发 | 自动转发 |
| 上传图片或文件并插入远端路径 | ✓ | ✓ | ✓ | ✓ |
| 远端文件浏览、断点续传与编辑 | ✓ | — | — | — |
| 打开终端中的链接 | ✓ | ✓ | ✓ | ✓ |
| 滚屏历史查找 | ✓ | ✓ | ✓ | ✓ |
| [会话提醒](docs/android.zh-CN.md#会话提醒) | 列表标记与系统通知 | 列表标记 | 列表标记 | 列表标记 |
| 加密备份到本机文件或 WebDAV | ✓ | — | — | — |
| 检查更新 | ✓ | ✓ | ✓ | ✓ |
| 应用内下载并安装更新 | ✓ | ✓ | — | — |

桌面版可为已保存的 SSH 和 mosh 主机设置自动端口转发。转发端口只在本机回环接口监听。

本节功能以预览版为准，正式版包含的功能见[更新日志](CHANGELOG.zh-CN.md)。

## 隐私与安全

- 已保存的凭据和私钥加密存储。各平台分别使用 Android Keystore、Windows DPAPI、macOS 登录钥匙串或 Linux 桌面密钥环保护密钥。
- 无需注册账号，不收集使用数据。
- 崩溃报告仅保存在本机。Android 版可由用户选择是否发送。

## 架构

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/architecture.zh-dark.svg">
  <img src="docs/architecture.zh-light.svg" alt="架构：Android 直接使用共用内核；Windows、macOS、Linux 经桌面共用层使用共用内核；内核调用内置网络" width="100%">
</picture>

协议、终端仿真、文件传输与会话管理由共用内核实现，界面由各平台的原生框架实现，不使用网页套壳或跨平台 UI 框架。

SSH 与 SFTP 基于 russh，终端仿真基于 libghostty-vt，内置网络基于 Tailscale tsnet，mosh 客户端为独立实现。目录结构与构建方法见 [CONTRIBUTING](CONTRIBUTING.zh-CN.md#目录结构)。

## 文档

- [Android 使用文档](docs/android.zh-CN.md)
- [Windows 使用文档](docs/windows.zh-CN.md)
- [macOS 使用文档](docs/macos.zh-CN.md)
- [Linux 使用文档](docs/linux.zh-CN.md)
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
