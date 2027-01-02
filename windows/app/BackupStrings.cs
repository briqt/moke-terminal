// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

namespace MokeTerminal;

internal static partial class Strings
{
    internal static string Backups => Zh ? "配置备份" : "Config backup";
    internal static string BackupFiles => Zh ? "备份文件" : "Backup files";
    internal static string BackupIntro => Zh ? "备份和恢复主机、密钥、网络、指纹与偏好设置。" :
        "Back up and restore hosts, keys, networks, fingerprints and preferences.";
    internal static string BackupExport => Zh ? "导出到文件" : "Export to file";
    internal static string BackupImport => Zh ? "从文件恢复" : "Restore from file";
    internal static string BackupExportHint => Zh ? "保存加密备份" : "Save an encrypted backup";
    internal static string BackupImportHint => Zh ? "可选择恢复内容" : "Choose what to restore";
    internal static string BackupConnectAction => Zh ? "连接" : "Connect";
    internal static string BackupConnect => Zh ? "连接 WebDAV" : "Connect to WebDAV";
    internal static string BackupUpload => Zh ? "上传本机配置" : "Upload this device’s configuration";
    internal static string BackupList => Zh ? "WebDAV 上的备份" : "Backups on WebDAV";
    internal static string BackupLast(string when) => Zh ? $"上次备份 {when}" : $"Last backup {when}";
    internal static string BackupEmpty => Zh ? "暂无备份。" : "No backups.";
    internal static string BackupFailure => Zh ? "操作未完成，请重试。" : "Couldn’t finish the operation. Try again.";
    internal static string BackupPickerError => Zh ? "无法打开文件选择器，请重试。" : "Couldn’t open the file picker. Try again.";
    internal static string BackupSaved => Zh ? "备份文件已保存" : "Backup file saved";
    internal static string BackupSent(string name) => Zh ? $"已上传：{name}" : $"Uploaded: {name}";
    internal static string BackupAddress => Zh ? "服务器地址" : "Server URL";
    internal static string BackupAddressHint => Zh ? "以 https:// 开头，例如 https://dav.example.com/remote.php/dav/files/me/" :
        "Starts with https://, for example https://dav.example.com/remote.php/dav/files/me/";
    internal static string BackupBadAddress => Zh ? "请填写以 https:// 开头的有效地址。" : "Enter a valid address starting with https://.";
    internal static string BackupUser => Zh ? "用户名" : "Username";
    internal static string BackupServerHint => Zh ? "如果服务商提供应用专用密码，请填写此密码。" :
        "If your provider offers app passwords, use one here.";
    internal static string BackupFolder => Zh ? "目录" : "Folder";
    internal static string BackupFolderHint => Zh ? "备份保存在此目录，目录不存在时会自动创建。" : "Backups are stored in this folder. It is created if missing.";
    internal static string BackupEncryption => Zh ? "备份加密" : "Backup encryption";
    internal static string BackupPassword => Zh ? "备份密码" : "Backup password";
    internal static string BackupConfirm => Zh ? "确认备份密码" : "Confirm backup password";
    internal static string BackupKeep => Zh ? "留空则不修改" : "Leave blank to keep the current one";
    internal static string BackupShort => Zh ? "至少 8 个字符" : "At least 8 characters";
    internal static string BackupMismatch => Zh ? "两次输入的密码不一致。" : "The passwords don’t match.";
    internal static string BackupRequired => Zh ? "必填" : "Required";
    internal static string BackupWarning => Zh ? "至少 8 个字符。忘记备份密码将无法恢复备份。" :
        "At least 8 characters. Without this password, backups can’t be restored.";
    internal static string BackupEditingWarning => BackupWarning + (Zh ? "修改密码仅对之后的备份生效。" :
        " Changes only apply to future backups.");
    internal static string BackupReuse => Zh ? "当前备份密码" : "Current backup password";
    internal static string BackupReuseHint => Zh ? "此文件将使用 WebDAV 的备份密码加密。" : "This file will use the backup password for WebDAV.";
    internal static string BackupOverwrite => Zh ? "替换此文件？" : "Replace this file?";
    internal static string BackupEncrypt => Zh ? "加密并保存" : "Encrypt and save";
    internal static string BackupRemove => Zh ? "移除 WebDAV 设置" : "Remove WebDAV settings";
    internal static string BackupRemoveTitle => Zh ? "移除 WebDAV 设置？" : "Remove WebDAV settings?";
    internal static string BackupRemoveHint => Zh ? "仅移除本机保存的服务器信息和备份密码，WebDAV 上的备份不受影响。" :
        "Only the server settings and backup password on this device will be removed. Backups on WebDAV are not affected.";
    internal static string BackupDiscard => Zh ? "放弃更改？" : "Discard changes?";
    internal static string BackupUnlock => Zh ? "解锁" : "Unlock";
    internal static string BackupUnlockHint => Zh ? "如忘记密码，请在原设备上重新导出。" : "If you forgot the password, export again from the original device.";
    internal static string BackupWhat => Zh ? "恢复内容" : "What to restore";
    internal static string BackupCategory(string key) => key switch
    {
        "hosts" => Hosts, "keys" => Zh ? "密钥" : "SSH keys", "networks" => Zh ? "网络" : "Networks",
        "fingerprints" => Zh ? "主机指纹" : "Host fingerprints", _ => Zh ? "偏好设置" : "Preferences"
    };
    internal static string BackupCount(int n) => Zh ? $"{n} 项" : n == 1 ? "1 item" : $"{n} items";
    internal static string BackupMode => Zh ? "方式" : "Mode";
    internal static string BackupMerge => Zh ? "合并" : "Merge";
    internal static string BackupReplace => Zh ? "替换" : "Replace";
    internal static string BackupModeHint(bool replace) => replace
        ? Zh ? "替换所选类别，移除仅存在于本机的项目。偏好设置按预览恢复。" :
            "Replace the selected categories. Items only on this device will be removed. See the preview for preferences."
        : Zh ? "新增或更新备份中的内容，保留仅存在于本机的内容。偏好设置除外，会按备份恢复。" :
            "Add or update items from the backup and keep items only on this device. Preferences are restored from the backup.";
    internal static string BackupChanges => Zh ? "变更预览" : "Changes";
    internal static string BackupApply => Zh ? "恢复到本机" : "Restore to this device";
    internal static string BackupDelete => Zh ? "删除此备份" : "Delete this backup";
    internal static string BackupAgain => Zh ? "重新预览" : "Preview again";
    internal static string BackupLogins => Zh ? "需要在本机登录的网络" : "Networks to sign in to on this device";
    internal static string BackupLoginHint => Zh ? "Tailscale 需要在每台设备上单独登录。" : "Sign in to Tailscale separately on each device.";
    internal static string BackupProgress(string action) => action switch
    {
        "configure" => Zh ? "正在连接…" : "Connecting…",
        "upload" => Zh ? "正在加密并上传…" : "Encrypting and uploading…",
        "apply" => Zh ? "正在恢复…" : "Restoring…",
        "delete" => Zh ? "正在删除…" : "Deleting…",
        "download" => Zh ? "正在下载并解密…" : "Downloading and decrypting…",
        "export" or "save" => Zh ? "正在保存…" : "Saving…",
        _ => Zh ? "正在读取…" : "Loading…"
    };
}
