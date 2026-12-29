// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Text.Json;

namespace MokeTerminal;

internal static partial class Strings
{
    internal static string Import => Zh ? "导入" : "Import";
    internal static string ImportTitle => Zh ? "导入 SSH 配置" : "Import SSH configuration";
    internal static string ImportFile => Zh ? "从文件导入 SSH 配置" : "Import SSH configuration from a file";
    internal static string ImportHint => Zh ? "导入后可编辑、备份和同步，之后与配置文件互不影响。" :
        "Imported hosts can be edited, backed up and synced. The configuration file and the imported hosts don't affect each other.";
    internal static string ImportNone => Zh ? "未找到可导入的主机。" : "No hosts to import were found.";
    internal static string ImportCount(int count) => Zh ? $"导入 {count} 台" : count == 1 ? "Import 1 host" : $"Import {count} hosts";
    internal static string ImportOutdated => Zh ? "主机或 SSH 配置已变更，清单已更新。请确认后再导入。" :
        "Saved hosts or the SSH configuration changed. The list was updated. Check it before importing.";
    internal static string ImportError(string code) => HostError("import." + code);
    internal static string ImportHidden(int count) => Zh ? $"已隐藏 {count} 台代码托管主机。" :
        count == 1 ? "1 code hosting entry hidden." : $"{count} code hosting entries hidden.";
    internal static string ImportMissing(int count) => Zh ? $"另有 {count} 处引用的文件未读取。" :
        count == 1 ? "1 reference to other files wasn't read." : $"{count} references to other files weren't read.";
    internal static string ImportUnused(string names) => Zh ? $"未采用的设置：{names}。" : $"Settings not used: {names}.";
    internal static string ImportSkipped(string file, string lines) => Zh ? $"{file}：第 {lines} 行无法识别，已跳过。" :
        $"{file}: skipped unrecognized content ({(lines.Contains(',') ? "lines" : "line")} {lines}).";
    internal static string Separator => Zh ? "、" : ", ";
    internal static string ImportAction(string action) => action == "add" ? (Zh ? "另存为新主机" : "Save as new host") : (Zh ? "更新" : "Update");

    internal static string ImportKeys(string[] names)
    {
        string all = string.Join(Separator, names);
        return Zh ? $"同时导入私钥（{all}）" : $"Also import the private {(names.Length == 1 ? "key" : "keys")} ({all})";
    }
    internal static string ImportKeysNote => Zh ? "私钥将包含在加密备份中。" : "Private keys are included in encrypted backups.";
    internal static string KeysTitle => Zh ? "选择私钥" : "Select private keys";
    internal static string KeysHint(int hosts, int keys) => Zh ? $"已导入 {hosts} 台主机。以下私钥需要导入，或选择已保存的密钥。" :
        (hosts == 1 ? "1 host imported. " : $"{hosts} hosts imported. ") +
        (keys == 1 ? "Import this private key, or select a saved one." : "Import these private keys, or select saved ones.");
    internal static string NotSelected => Zh ? "未选择" : "Not selected";
    internal static string Done => Zh ? "完成" : "Done";
    internal static string NeedsKey => Zh ? "需选择私钥" : "Select a private key";

    private static string ImportField(string field) => field switch
    {
        "address" => Zh ? "地址" : "address",
        "port" => Zh ? "端口" : "port",
        "username" => Zh ? "用户名" : "username",
        _ => Zh ? "网络与跳板机" : "route"
    };

    private static string ImportFields(ImportRow row) => string.Join(Separator, row.Changes.Select(c => ImportField(c.Field)));

    private static string ImportChanges(ImportRow row)
    {
        string Side(ImportChange change, string value) => change.Field != "route" ? value :
            value == "" ? (Zh ? "直连" : "direct") : value == "?" ? JumpMissing : value;
        return string.Join(Separator, row.Changes.Select(c => $"{ImportField(c.Field)} {Side(c, c.From)} → {Side(c, c.To)}"));
    }

    /// <summary>What will become of a host, or why nothing will.</summary>
    internal static string ImportStatus(ImportRow row, ImportChoices choices)
    {
        string via = row.Via == "" ? "" : Via(row.Via);
        string changed = Zh ? $"更新「{row.SavedName}」：{ImportChanges(row)}" : $"Update “{row.SavedName}”: {ImportChanges(row)}";
        switch (row.Status)
        {
            case "new" when row.WaitsFor is { } id && !choices.Open(row):
                var jump = choices.Row(id);
                return Zh ? $"跳板机与「{jump.SavedName}」同名，{ImportFields(jump)}不同" :
                    $"The jump host has the same name as “{jump.SavedName}”, but differs in {ImportFields(jump)}";
            case "imported": return Zh ? "已导入" : "Already imported";
            case "sameAsSaved": return Zh ? $"与已保存的「{row.SavedName}」相同" : $"Same as saved host “{row.SavedName}”";
            case "changed": return changed;
            case "changedBoth" when choices.Action(row) == "update":
                return changed + (Zh ? "。此主机已在应用中修改。" : ". This host was also changed in the app.");
            case "sameName":
                return Zh ? $"与「{row.SavedName}」同名，{ImportFields(row)}不同" : $"Same name as “{row.SavedName}”, different {ImportFields(row)}";
            case "needsUsername": return HostError("user");
            case "unsupported": return ImportProblem(row.Problem);
            default: return via;
        }
    }

    /// <summary>What would run or listen by itself once the host is saved. An update leaves the settings alone.</summary>
    internal static IEnumerable<string> ImportExtras(ImportRow row, ImportChoices choices)
    {
        foreach (var extras in row.Extras.Where(e => e.Jump != "" || choices.Action(row) == "add"))
        {
            string Line(string name, string value) => extras.Jump == "" ? Zh ? $"{name}：{value}" : $"{name}: {value}" :
                Zh ? $"跳板机 {extras.Jump} 的{name}：{value}" : $"{name} of jump host {extras.Jump}: {value}";
            if (extras.Command != "") yield return Line(Startup, Plain(extras.Command));
            if (extras.Ports != "") yield return Line(ForwardPorts, extras.Ports);
        }
    }

    // A file from elsewhere could turn the text around or hide a part of it.
    private static string Plain(string text) => string.Concat(text.Select(c =>
        c != '\t' && char.GetUnicodeCategory(c) is System.Globalization.UnicodeCategory.Control or System.Globalization.UnicodeCategory.Format
            ? $"\\u{(int)c:X4}" : c.ToString()));

    private static string ImportProblem(JsonElement problem)
    {
        string name = problem.Str("name");
        if (problem.Str("jump") is { Length: > 0 } jump) return Zh ? $"跳板机 {jump} 无法导入" : $"Jump host {jump} can't be imported";
        return problem.Str("reason") switch
        {
            // These two are no settings, and there is nothing in the file by their names.
            "line" when name == "Unknown" => Zh ? $"{problem.Str("file")} 第 {problem.Int("line")} 行无法识别，无法导入" :
                $"Line {problem.Int("line")} of {problem.Str("file")} isn't recognized, can't be imported",
            "line" when name == "Encoding" => Zh ? $"{problem.Str("file")} 不是 UTF-8 编码，无法导入" :
                $"{problem.Str("file")} isn't UTF-8 text, can't be imported",
            "line" => Zh ? $"{problem.Str("file")} 第 {problem.Int("line")} 行的 {name} 无效，无法导入" :
                $"{name} on line {problem.Int("line")} of {problem.Str("file")} is invalid, can't be imported",
            "jumpChain" => Zh ? $"经过 {problem.Int("count")} 台跳板机，无法导入" : $"Goes through {problem.Int("count")} jump hosts, can't be imported",
            "jumpLoop" => Zh ? "跳板机相互引用，无法导入" : "Its jump hosts lead back to each other, can't be imported",
            "refused" => Zh ? $"配置拒绝此连接（{problem.Str("message")}），无法导入" : $"The configuration refuses this connection ({problem.Str("message")}), can't be imported",
            _ => Zh ? $"使用 {name}，无法导入" : $"Uses {name}, can't be imported"
        };
    }
}
