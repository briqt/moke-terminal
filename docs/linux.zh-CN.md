# Linux 使用文档

[English](linux.md) · **简体中文**

连接主机、远端会话、上传和快捷键见[桌面版使用文档](desktop.zh-CN.md)。

## 安装

需要 GTK 4.14 及以上版本和 libadwaita 1.5 及以上版本。运行 `uname -m` 查看架构。`x86_64` 选 `x64`，`aarch64` 选 `arm64`。安装包名为 `moke-terminal-<tag>-linux-<arch>.deb` 或 `.rpm`。

从最新的[预览版](https://github.com/briqt/moke-terminal/releases?q=prerelease%3Atrue)下载并[验证安装包](../SECURITY.md#中文)。在下载目录中运行对应命令，将示例文件名替换为实际文件名。

| 操作 | Ubuntu 24.04、Debian 13（deb） | Fedora 44（rpm） |
|---|---|---|
| 安装 | `sudo apt install ./moke-terminal.deb` | `sudo dnf install ./moke-terminal.rpm` |
| 升级 | `sudo apt install ./moke-terminal.deb` | `sudo dnf upgrade ./moke-terminal.rpm` |
| 卸载 | `sudo apt remove moke-terminal` | `sudo dnf remove moke-terminal` |

升级或卸载前请退出 Moke Terminal。退出应用会结束本机 Shell 中的程序。卸载后，应用数据和密钥环条目仍会保留。

## 首次打开

从应用菜单打开 Moke Terminal，或以普通用户身份运行 `moke-terminal`。

保存主机、指纹和私钥需要支持 Secret Service 的桌面密钥环。若缺少此服务且尚无已保存的资料，只能临时连接，退出应用后主机和指纹不会保留。若密钥环已锁定，请解锁后重试。

## SSH 加密策略

内置 SSH 客户端不遵循系统的加密策略和 SSH 配置文件中的算法限制，仍可连接只支持旧算法的设备。必须遵守系统策略时，请在本机 Shell 中使用系统自带的 `ssh`。

## 更新

在「设置 → 关于」中检查更新。检查更新需要 `glib-networking`，deb 和 rpm 均将其列为推荐依赖。若缺少此组件，运行 `sudo apt install glib-networking` 或 `sudo dnf install glib-networking`。

下载新版安装包后，按[安装](#安装)一节中的命令升级。

## 数据存放位置

用于加密的主密钥保存在桌面密钥环中。删除主密钥后，已保存的主机和私钥无法读取。

| 内容 | 默认目录 |
|---|---|
| 主机、指纹、私钥和网络 | `~/.local/share/com.mokelabs.terminal/` |
| 设置和窗口布局 | `~/.config/com.mokelabs.terminal/` |
| 崩溃记录 | `~/.local/state/com.mokelabs.terminal/` |

若 `XDG_DATA_HOME`、`XDG_CONFIG_HOME` 或 `XDG_STATE_HOME` 设为绝对路径，应用会在相应路径下使用同名子目录。
