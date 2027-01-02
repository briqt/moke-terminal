// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

namespace MokeTerminal;

internal static partial class Strings
{
    internal static string Import => Zh ? "导入" : "Import";
    internal static string ImportTitle => Zh ? "导入 SSH 配置" : "Import SSH configuration";
    internal static string ImportFile => Zh ? "从文件导入 SSH 配置" : "Import SSH configuration from a file";
    internal static string ImportHint => Zh ? "导入后可编辑主机，之后与配置文件互不影响。" :
        "You can edit imported hosts independently of the configuration file.";
    internal static string ImportNone => Zh ? "未找到可导入的主机。" : "No hosts to import were found.";
    internal static string ImportCount(int count) => Zh ? $"导入 {count} 台" : count == 1 ? "Import 1 host" : $"Import {count} hosts";
    internal static string ImportOutdated => Zh ? "主机或 SSH 配置已变更，清单已更新。请确认后再导入。" :
        "Saved hosts or the SSH configuration changed. The list was updated. Check it before importing.";
    internal static string ImportError(string code) => HostError("import." + code);
    internal static string Separator => Zh ? "、" : ", ";
    internal static string ImportAction(string action) => action == "add" ? (Zh ? "另存为新主机" : "Save as new host") : (Zh ? "更新" : "Update");

    internal static string ImportKeys(string[] names)
    {
        string all = string.Join(Separator, names);
        return Zh ? $"同时导入私钥（{all}）" : $"Also import the private {(names.Length == 1 ? "key" : "keys")} ({all})";
    }
    internal static string ReadingKeys(int current, int count) => Zh ? $"正在读取私钥 {current}/{count}…" :
        $"Reading private keys {current}/{count}…";
    internal static string ImportKeysNote => Zh ? "私钥将加密保存在本机。" : "Private keys are stored encrypted on this device.";
    internal static string KeysTitle => Zh ? "选择私钥" : "Select private keys";
    internal static string KeysHint(int hosts, int keys) => Zh ? $"已导入 {hosts} 台主机。以下私钥需要导入，或选择已保存的密钥。" :
        (hosts == 1 ? "1 host imported. " : $"{hosts} hosts imported. ") +
        (keys == 1 ? "Import this private key, or select a saved one." : "Import these private keys, or select saved ones.");
    internal static string NotSelected => Zh ? "未选择" : "Not selected";
    internal static string Done => Zh ? "完成" : "Done";
    internal static string NeedsKey => Zh ? "需选择私钥" : "Select a private key";
}
