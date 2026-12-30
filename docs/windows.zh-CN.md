# Windows 使用文档

[English](windows.md) · **简体中文**

连接主机、远端会话、上传和快捷键见[桌面版使用文档](desktop.zh-CN.md)。

## 安装与更新

需要 **Windows 10 2004 及以上版本**。从最新的[预览版](https://github.com/briqt/moke-terminal/releases?q=prerelease%3Atrue)下载与系统架构对应的安装程序。

| 系统 | 安装程序 |
|---|---|
| Windows x64 | `moke-terminal-<tag>-windows-x64-setup.exe` |
| Windows arm64 | `moke-terminal-<tag>-windows-arm64-setup.exe` |

安装程序尚未签名。若 Windows 提示未知发布者，请先[验证安装包](../SECURITY.md#中文)，再选择「更多信息 → 仍要运行」。开启「智能应用控制」的电脑会拦截安装程序。

安装程序仅为当前用户安装终端和 Windows App Runtime，无需管理员权限。

在「设置 → 关于」中可检查更新并查看更新说明。自动检查每 6 小时最多一次。安装预览版时，「包含预览版」默认开启。检查时只向 GitHub 查询版本信息。检查和下载均不发送用户信息。

在不按流量计费的网络上，应用会在后台下载并验证安装程序。选择「重启并更新」即可安装。使用按流量计费的网络或关闭「自动检查更新」时，先选择「下载」。应用不会自动重启。重启会结束本机 Shell 中运行的程序。

以管理员身份运行或无法在应用内安装时，选择「前往 GitHub 下载」。运行安装程序前请关闭终端。

## 本机会话

安装新的 Shell 或 WSL 发行版后，重新打开「+」旁的菜单即可刷新列表。在「设置 → 终端与输入」中将「默认打开」设为「自动」时，应用依次查找 PowerShell 7 正式版、Windows PowerShell 和命令提示符。

以管理员身份运行时，应用单独打开窗口，布局与普通窗口分开保存。

## 透明效果与对比度

「设置 → 外观 → 透明效果」控制窗口背景。仅当 Windows 支持并开启透明效果时生效。

文字与背景难以区分时，可开启「高对比度」。Windows 开启对比度主题时，终端使用系统颜色。

## 数据与卸载

退出应用后，可在 Windows 设置的「应用」中卸载 Moke Terminal。应用数据保留在 `%USERPROFILE%\.moke`。

`crashes` 子目录最多保留五份崩溃记录。可在「设置 → 关于」中查看或删除。
