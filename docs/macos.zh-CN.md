# macOS 使用文档

[English](macos.md) · **简体中文**

连接主机、远端会话、上传和快捷键见[桌面版使用文档](desktop.zh-CN.md)。

## 安装

需要搭载 Apple 芯片、运行 macOS 15 及以上版本的 Mac。从最新的[预览版](https://github.com/briqt/moke-terminal/releases?q=prerelease%3Atrue)下载 `moke-terminal-<tag>-macos-arm64.dmg`。

[验证安装包](../SECURITY.md#中文)后打开磁盘映像，将 Moke Terminal 拖入「应用程序」。

## 首次打开

预览版尚未公证。从「应用程序」打开时，若 macOS 提示无法验证应用，请先确认来源可信。在尝试打开后的 1 小时内，前往「系统设置 → 隐私与安全」，在 Moke Terminal 旁选择「仍要打开」。在确认框中再次选择「仍要打开」，然后输入管理员的用户名和密码。

若系统提示应用已损坏或含恶意软件，请丢弃安装包。详见[苹果官方说明](https://support.apple.com/zh-cn/guide/mac-help/mh40616/mac)。

首次连接局域网内的主机或代理时，macOS 可能询问是否允许访问。可在「系统设置 → 隐私与安全 → 本地网络」中更改授权。

## 更新

在「设置 → 关于」中检查更新。下载新版磁盘映像后，退出 Moke Terminal，替换「应用程序」中的旧版。退出应用会结束本机 Shell 中的程序。

打开新版时，macOS 会再次提示无法验证应用。请重复[首次打开](#首次打开)中的步骤。

## 数据与卸载

应用数据位于 `~/Library/Application Support/com.mokelabs.terminal/`。用于加密的主密钥保存在登录钥匙串中，升级后 macOS 可能再次询问是否允许访问。删除主密钥后，已保存的主机和私钥无法读取。

退出应用，将「应用程序」中的 Moke Terminal 移到废纸篓。卸载后，数据目录和钥匙串条目仍会保留。
