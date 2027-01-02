# 更新日志

`release-notes.json` 由 `scripts/release-metadata.py` 从本文件和英文的一份生成。

## [1.2.0-rc.2] - 2027-01-10

### Android

- 会话按标题或所在目录命名。
- 新增多套`**终端配色**`。

#### 新增

- 「**对比度**」设置，可选“标准”与“高”。
- 「设置 → 外观」中的[配色方案](https://example.org/schemes)。

#### 变更

- 通知使用会话标题。

#### 弃用

- 仍可恢复旧格式的备份，但不再写入。

#### 移除

- 移除单独的同步页，改在设置中管理。

#### 修复

- 修复部分输入法按回车时，正在输入的文字丢失的问题。

#### 安全

- 网络变化后重新核实主机密钥。

#### 已知问题

- 无法通过 Telnet 预览图片。

### Windows

- 新增 arm64 版本。

#### 新增

- arm64 安装程序。

### macOS

- 首个预览版。

#### 新增

- 本机 Shell 与 SSH。

## [1.2.0-rc.1] - 2027-01-02

### Android

- 更早的版本。

[1.2.0-rc.2]: https://github.com/mokelabs/moke-terminal/releases/tag/v1.2.0-rc.2
[1.2.0-rc.1]: https://github.com/mokelabs/moke-terminal/releases/tag/v1.2.0-rc.1
