# Security policy · 安全策略

**English** · [中文](#中文)

## Supported versions

Security fixes go into the next release. The latest stable release and the latest pre-release are the supported versions, on every platform that has been released.

## Reporting a vulnerability

Do not open a public issue for a security problem. Report it privately on GitHub: open the [Security tab](https://github.com/mokelabs/moke-terminal/security) of this repository and choose **Report a vulnerability**.

Say which version and platform you used, how to reproduce the problem and what it exposes. Use test credentials: do not send real passwords, private keys or tokens.

Of most concern are problems that expose saved credentials, private keys or session content, connect to a host other than the one that was confirmed, or run code that the user did not ask for. For a flaw in a third-party component, report it to that project as well, and tell us which release ships the affected version.

## Verifying a download

Installers from v0.2.6-rc.6 on have build provenance (SLSA). Check one with the GitHub CLI:

```bash
gh attestation verify <file> --repo mokelabs/moke-terminal
```

Installers up to v0.3.1 were built before the repository moved to this organization: use `--owner briqt` instead of `--repo` for them. From v0.3.1-rc.4 on, each release also has `SHA256SUMS.txt` with the checksums of its installers and release notes.

## 中文

**支持的版本**：安全修复随下一个版本发布。已发布的各平台上，只支持最新的正式版与最新的预览版。

**报告漏洞**：安全问题请勿提交公开 Issue。请在 GitHub 上私下报告：打开本仓库的 [Security 页](https://github.com/mokelabs/moke-terminal/security)，选择「Report a vulnerability」。

请写明版本与平台、复现步骤和影响。请使用测试凭据，不要发送真实的密码、私钥或令牌。

最需要关注的是这几类：泄露已保存的凭据、私钥或会话内容，连接到未经确认的主机，执行用户没有要求的代码。第三方组件的缺陷请同时报告给上游，并告知哪个版本带有受影响的组件。

**验证安装包**：自 v0.2.6-rc.6 起，安装包附有构建来源证明（SLSA），可用 GitHub CLI 验证：

```bash
gh attestation verify <文件> --repo mokelabs/moke-terminal
```

v0.3.1 及更早的安装包在仓库迁入本组织前构建，验证时将 `--repo` 一项换成 `--owner briqt`。自 v0.3.1-rc.4 起，每个版本另附 `SHA256SUMS.txt`，列出安装包与发布说明文件的校验和。
