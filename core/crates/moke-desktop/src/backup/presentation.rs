// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_kernel::store::{
    RestoreOverall, RestoreStep, backup_name::parse_backup_name, summarize_restore,
};

#[derive(Clone, Copy)]
pub(super) struct Text(pub bool);
impl Text {
    fn t(self, en: &'static str, zh: &'static str) -> &'static str {
        if self.0 { zh } else { en }
    }
    pub(super) fn error(self, code: &str, status: i64) -> Value {
        let msg=match code {
            "INVALID_URL"=>self.t("Invalid address. It must start with https://.","地址无效，需要以 https:// 开头。"),
            "AUTH"=>self.t("Wrong username or password.","用户名或密码错误。"),
            "FORBIDDEN"=>self.t("No permission to use this folder.","没有访问此目录的权限。"),
            "NOT_FOUND"=>self.t("Folder not found, or the address is wrong.","目录不存在，或地址有误。"),
            "QUOTA"=>self.t("WebDAV storage is full.","WebDAV 空间已满。"),
            "CERTIFICATE"=>self.t("The server certificate isn't trusted.","服务器证书不受信任。"),
            "NETWORK"=>self.t("Couldn't reach the server. Check your network.","无法连接服务器，请检查网络。"),
            "PROTOCOL"=>self.t("The server returned an unexpected response.","服务器返回的内容无法识别。"),
            "TOO_LARGE"=>self.t("The file is too large.","文件过大。"),
            "CHANGED"=>self.t("Couldn't check this backup, so it wasn't deleted. Go back and refresh the list.","无法检查此备份，未删除。请返回列表并刷新。"),
            "LOCAL_UNREADABLE"=>self.t("Couldn't read this device's configuration. Try again.","暂时无法读取本机配置，请重试。"),
            "UNAVAILABLE"=>self.t("This device's storage isn't responding. Try again in a moment.","本机存储暂时没有响应，请稍后重试。"),
            "NOT_CONFIGURED"=>self.t("WebDAV isn't set up.","尚未设置 WebDAV。"),
            "STORAGE"=>self.t("Couldn't save the settings.","无法保存设置。"),
            "UNCONFIRMED"=>self.t("Couldn't confirm that the settings were saved. Save them again.","无法确认设置是否已保存，请再次保存。"),
            "NOT_BACKUP"=>self.t("This is not a Moke Terminal backup.","此文件不是 Moke Terminal 备份。"),
            "READ"=>self.t("Couldn't read this file. Check that it is available and try again.","无法读取此文件，请检查文件后重试。"),
            "SAVE"=>self.t("Couldn't save the backup. Try another folder.","无法保存备份文件。请选择其他目录后重试。"),
            "WRONG_PASSWORD"=>self.t("Wrong password, or the file is damaged.","密码错误，或文件已损坏。"),
            "PASSWORD_REQUIRED"=>self.t("Enter the backup password","输入备份密码"),
            "NEWER_FORMAT"=>self.t("This backup was made by a newer version. Update the app first.","此备份由更高版本的应用创建，请先更新应用。"),
            "CORRUPT"=>self.t("The file is damaged and can't be read.","文件已损坏，无法读取。"),
            "SHORT"=>self.t("At least 8 characters","至少 8 个字符"),
            "CONFIG_READ"=>self.t("The WebDAV settings can't be read right now. Try again. If it keeps failing, connect again with the same backup password. Backups on WebDAV are not affected.","暂时无法读取 WebDAV 设置，请重试。如果仍然无法读取，请重新连接，并使用原来的备份密码。WebDAV 上的备份不受影响。"),
            "DELETE_UNKNOWN"=>self.t("The server didn't confirm the deletion, so the backup may already be gone. Refresh the list before deleting it again.","服务器未返回删除结果，备份可能已删除。请刷新列表后再决定是否重新删除。"),
            "STALE"=>self.t("the configuration of this device changed after the preview","预览后本机配置已变化"),
            "REQUIRED"=>self.t("Required","必填"),
            "SERVER"=>return json!({"error":code,"message":if self.0 {format!("服务器错误（{status}）。")}else{format!("Server error ({status}).")}}),
            _=>self.t("Couldn't save the settings.","无法保存设置。"),
        };
        json!({"error":code,"message":msg})
    }
    pub(super) fn labels(self) -> Value {
        json!({
            "username":self.t("Username","用户名"),
            "confirmPassphrase":self.t("Confirm backup password","确认备份密码"),
            "backups":self.t("Backups on WebDAV","WebDAV 上的备份"),
            "login":self.login(),
            "mergeHint":self.mode(false),
            "replaceHint":self.mode(true),
        })
    }
    fn login(self) -> &'static str {
        self.t(
            "Networks that need to log in on this device",
            "需要在本机登录的网络",
        )
    }
    pub(super) fn mode(self, replace: bool) -> &'static str {
        if replace {
            self.t("Replace the selected categories. Items only on this device will be removed. See the preview for preferences.","替换所选类别，移除仅存在于本机的项目。偏好设置按预览恢复。")
        } else {
            self.t("Adds or updates what is in the backup and keeps items that exist only on this device. Preferences are the exception: they are restored as in the backup.","新增或更新备份中的内容，保留仅存在于本机的内容。偏好设置除外，会按备份恢复。")
        }
    }
    fn category(self, k: &str) -> &'static str {
        match k {
            "hosts" => self.t("Hosts", "主机"),
            "keys" => self.t("SSH keys", "密钥"),
            "networks" => self.t("Networks", "网络"),
            "fingerprints" => self.t("Host fingerprints", "主机指纹"),
            "settings" => self.t("Preferences", "偏好设置"),
            _ => unreachable!(),
        }
    }
    fn reason(self, k: &str) -> &'static str {
        match k {
            "Stale"=>self.t("the configuration of this device changed after the preview","预览后本机配置已变化"),
            "Dependency"=>self.t("a jump host, network or key it relies on is not available, or differs from the one in the backup","所用的跳板机、网络或密钥不可用，或与备份中的不同"),
            "Capacity"=>self.t("the Tailscale network limit was reached","已达 Tailscale 网络数量上限"),
            "Cleanup"=>self.t("some networks couldn't be removed from this device, so their changes were not applied","部分网络无法从本机移除，相关更改未生效"),
            "Layout"=>self.t("group order and collapsed groups weren't saved","分组顺序和折叠状态未保存"),
            "Busy"=>self.t("this device's storage was busy, so the restore stopped","本机存储正忙，恢复已中止"),
            _=>self.t("couldn’t save the changes","无法保存更改"),
        }
    }
    pub(super) fn failure(self, r: &StoreResult, action: &str) -> Value {
        use StoreStatus::*;
        let err = decode(r).unwrap_or_default();
        let code = match r.status {
            Unknown if action == "configure" => "UNCONFIRMED",
            Unknown if action == "delete" => "DELETE_UNKNOWN",
            Busy | Unknown | Unavailable => "UNAVAILABLE",
            Missing => "NOT_CONFIGURED",
            Unreadable => "LOCAL_UNREADABLE",
            Conflict if action == "delete" => "CHANGED",
            Conflict => "STALE",
            _ => err["error"].as_str().unwrap_or("STORAGE"),
        };
        let code = if code == "NETWORK" && action == "delete" {
            "DELETE_UNKNOWN"
        } else {
            code
        };
        self.error(code, err["status"].as_i64().unwrap_or_default())
    }
    pub(super) fn deletion(self, result: &mut Value, item: &Value) {
        let name = item["name"].as_str().unwrap_or_default();
        let mut message = if self.0 {
            format!("将从 WebDAV 永久删除 {name}。此操作无法撤销，本机配置不受影响。")
        } else {
            format!(
                "{name} will be permanently deleted from WebDAV. This can't be undone. Settings on this device are not affected."
            )
        };
        if item["etag"].is_null() {
            message.push('\n');
            message.push_str(self.t("The file's version couldn't be checked, so it will be deleted by name. If another device has just uploaded a backup with the same name, the new one is deleted.","无法检查文件版本，将按文件名删除。如果其他设备刚上传了同名备份，删除的会是新备份。"));
        }
        result["item"] = item.clone();
        result["deleteTitle"] = self.t("Delete this backup?", "删除此备份？").into();
        result["deleteMessage"] = message.into();
    }
    fn names(self, v: &Value) -> String {
        let list = v.as_array().map(Vec::as_slice).unwrap_or_default();
        let names = list
            .iter()
            .filter_map(Value::as_str)
            .take(5)
            .collect::<Vec<_>>()
            .join(self.t(", ", "、"));
        match (list.len().saturating_sub(5), self.0) {
            (0, _) => names,
            (n, true) => format!("{names}，另有 {n} 个"),
            (n, false) => format!("{names} and {n} more"),
        }
    }
    pub(super) fn preview(self, v: &Value, selected: [bool; 5], auto: [bool; 2]) -> Value {
        let mut lines: Vec<String> = Vec::new();
        let mut removals = Vec::new();
        let mut apply = false;
        let mut categories = Vec::new();
        if auto[0] {
            lines.push(
                self.t(
                    "“SSH keys” was selected too, because some hosts use keys from this backup.",
                    "已同时选中「密钥」，部分主机使用备份中的密钥。",
                )
                .into(),
            );
        }
        if auto[1] {
            lines.push(self.t("“Networks” was selected too, because some hosts use networks from this backup.","已同时选中「网络」，部分主机使用备份中的网络。").into());
        }
        for (k, on) in KEYS.into_iter().zip(selected) {
            if !on {
                continue;
            }
            categories.push(k);
            let d = &v[k];
            if k == "settings" {
                apply = true;
                lines.push(if v["keepMissingPrefs"]==true{
                    self.t("Preferences missing from this backup will stay unchanged.","偏好设置仅恢复备份中的项目，其他设置保持不变。")
                }else{
                    self.t("Preferences: restored from the backup. Items not set there return to their defaults.","偏好设置：按备份恢复，备份中没有的项恢复默认。")
                }.into());
                continue;
            }
            let label = self.category(k);
            let [a, u, r] = ["added", "updated", "removed"].map(|key| count(&d[key]));
            if a + u + r != 0 {
                apply = true;
                lines.push(if self.0 {
                    format!("{label}：新增 {a} · 更新 {u} · 移除 {r}")
                } else {
                    format!("{label}: {a} added · {u} updated · {r} removed")
                });
            } else if d["layoutChanged"] != true {
                lines.push(format!("{label}{}", self.t(": no changes", "：无变更")));
            }
            if d["layoutChanged"] == true {
                apply = true;
                lines.push(
                    self.t(
                        "Host or group order will change.",
                        "将更新主机或分组的排列顺序。",
                    )
                    .into(),
                );
            }
            if k == "fingerprints" {
                if r != 0 {
                    removals.push(if self.0 {
                        format!("{r} 个指纹")
                    } else if r == 1 {
                        "1 fingerprint".into()
                    } else {
                        format!("{r} fingerprints")
                    });
                }
                let n = count(&d["skipped"]);
                if n != 0 {
                    lines.push(if self.0{format!("不会恢复 {n} 个指纹：所属网络不在本机，或与备份中的不同。")}else if n==1{
                    "1 fingerprint won't be restored: its network is not on this device, or differs from the one in the backup.".into()
                }else{format!("{n} fingerprints won't be restored: their networks are not on this device, or differ from the ones in the backup.")});
                }
                continue;
            }
            if a != 0 {
                lines.push(format!(
                    "{}{}",
                    self.t("Will add: ", "将新增："),
                    self.names(&d["added"])
                ));
            }
            if r != 0 {
                let names = self.names(&d["removed"]);
                lines.push(format!("{}{names}", self.t("Will remove: ", "将移除：")));
                removals.push(names);
            }
            if count(&d["reset"]) > 0 {
                lines.push(format!("{}{}",self.names(&d["reset"]),self.t(" will use a different control server and must log in again on this device."," 将更换控制服务器，需要在本机重新登录。")));
            }
            if count(&d["skipped"]) > 0 {
                let names = self.names(&d["skipped"]);
                lines.push(match (k,self.0){
                    ("hosts",true)=>format!("不会恢复的主机：{names}。请检查它们的跳板机、网络或密钥是否可用。"),
                    ("hosts",false)=>format!("Hosts not restored: {names}. Check that their jump host, network, and key are available."),
                    (_,true)=>format!("超出 Tailscale 网络数量上限，不会恢复：{names}"),
                    (_,false)=>format!("Over the Tailscale network limit, not restored: {names}"),
                });
            }
        }
        if v["selectable"] == true {
            lines.push(
                self.t(
                    "Select “Networks” and “SSH keys” as well to restore some of what is left out.",
                    "同时选中「网络」和「密钥」，可恢复其中一部分。",
                )
                .into(),
            );
        }
        let dangerous = !removals.is_empty();
        let list = removals.join(self.t(", ", "、"));
        let mut confirm = match (dangerous, self.0) {
            (false, _) => self
                .t(
                    "The backup will be written to this device as selected.",
                    "将按所选方式把备份写入本机。",
                )
                .to_owned(),
            (true, true) => format!("以下内容将从本机移除：{list}。此操作无法撤销。"),
            (true, false) => {
                format!("These will be removed from this device: {list}. This can't be undone.")
            }
        };
        for (key, en, zh) in [
            ("danglingKeys", "key", "密钥"),
            ("danglingNetworks", "network", "网络"),
        ] {
            let n = count(&v[key]);
            if n == 0 {
                continue;
            }
            let message = if self.0 {
                format!("{n} 台主机使用的{zh}不在本机，恢复后需重新选择。")
            } else if n == 1 {
                format!(
                    "1 host uses a {en} that is not on this device. Choose a {en} for it after restoring."
                )
            } else {
                format!(
                    "{n} hosts use {en}s that are not on this device. Choose {en}s for them after restoring."
                )
            };
            if dangerous {
                confirm.push('\n');
                confirm.push_str(&message);
            }
            lines.push(message);
        }
        if count(&v["networks"]["ended"]) != 0 {
            confirm.push('\n');
            confirm.push_str(self.t(
                "Sessions and transfers using the affected networks will stop.",
                "使用这些网络的会话和文件传输将停止。",
            ));
        }
        if !apply {
            lines.push(self.t("Nothing to change", "无需更改").into());
        }
        json!({"preview":v["preview"],"categories":categories,"lines":lines,"canApply":apply,"dangerous":dangerous,
            "confirmTitle":self.t("Restore to this device?","恢复到本机？"),"confirmMessage":confirm})
    }
    pub(super) fn result(self, data: &Value, names: &Value) -> Value {
        let mut lines = Vec::new();
        let mut retry = false;
        let mut steps = Vec::new();
        for k in KEYS {
            let v = &data["steps"][k];
            let label = self.category(k);
            let step = match v["step"].as_str() {
                Some("Committed") => RestoreStep::Committed,
                Some("Unchanged") => RestoreStep::Unchanged,
                Some("Partial") => RestoreStep::Partial,
                Some("Skipped") => RestoreStep::Skipped,
                Some(_) => RestoreStep::Failed,
                None => continue,
            };
            steps.push(step);
            if matches!(step, RestoreStep::Committed | RestoreStep::Unchanged) {
                continue;
            }
            retry |= v["reason"] == "Stale";
            let reason = self.reason(v["reason"].as_str().unwrap_or_default());
            lines.push(match (step, self.0) {
                (RestoreStep::Partial, true) => format!("{label}：部分完成，{reason}"),
                (RestoreStep::Partial, false) => format!("{label}: partly done, {reason}"),
                (RestoreStep::Skipped, true) => format!("{label}：未写入，{reason}"),
                (RestoreStep::Skipped, false) => format!("{label}: not written, {reason}"),
                (_, true) => format!("{label}：未能完整恢复"),
                (_, false) => format!("{label}: not fully restored"),
            });
            if v["listCommitConfirmed"] == false {
                let who = self.names(&v["clearedNames"]);
                lines.push(if self.0{format!("已清除 {who} 在本机的登录信息，但无法确认网络列表是否已更新")}else{format!("Cleared the login of {who} on this device, but couldn't confirm that the network list was updated.")});
            }
        }
        if data["abortedAt"].is_string() {
            steps.push(RestoreStep::Skipped);
            retry = true;
            lines.push(self.reason("Busy").into());
        }
        let (outcome, title) = match summarize_restore(&steps) {
            RestoreOverall::AllSucceeded => ("full", self.t("Restored", "已恢复")),
            RestoreOverall::PartlyRestored => {
                ("partial", self.t("Partly restored", "部分内容已恢复"))
            }
            RestoreOverall::Failed => ("failed", self.t("Restore failed", "恢复失败")),
        };
        let networks = names["items"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let login = data["needsLogin"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|id| {
                networks
                    .iter()
                    .find(|n| n["id"] == *id)
                    .map(|n| &n["name"])
                    .unwrap_or(id)
            })
            .collect::<Vec<_>>();
        json!({"title":title,"outcome":outcome,"lines":lines,"needsLogin":login,"retry":retry,"loginTitle":self.login()})
    }
}

fn count(v: &Value) -> u64 {
    v.as_array()
        .map_or_else(|| v.as_u64().unwrap_or_default(), |a| a.len() as u64)
}
fn source(device: &str, platform: &str, version: &str) -> String {
    let platform = match platform.to_ascii_lowercase().as_str() {
        "macos" => "macOS",
        "windows" => "Windows",
        "linux" => "Linux",
        "android" => "Android",
        _ => platform,
    };
    [device, platform, version]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}
pub(super) fn details(data: &Value) -> Value {
    let meta = &data["meta"];
    let s = |key: &str| meta[key].as_str().unwrap_or_default();
    let title = source(s("device"), s("platform"), s("version"));
    let counts = KEYS
        .map(|k| (k.to_owned(), data[k].clone()))
        .into_iter()
        .collect::<serde_json::Map<_, _>>();
    json!({"file":data["file"],"counts":counts,"title":title,"subtitle":date::short(moke_domain::store::timestamp(s("createdAt")).unwrap_or_default())})
}
fn row(v: &Value) -> (i64, Value) {
    let name = v["name"].as_str().unwrap_or_default();
    let modified = v["modifiedMillis"].as_i64().unwrap_or_default();
    let mut time = modified;
    let mut title = name.to_owned();
    if let Some(p) = parse_backup_name(name.rsplit('/').next().unwrap_or(name)) {
        title = source(&p.device, &p.platform, &p.version);
        time = date::stamp(&p).unwrap_or(modified);
    }
    let subtitle = date::short(time);
    (
        time,
        json!({"name":name,"size":v["size"],"modifiedMillis":modified,"etag":v["etag"],"title":title,"subtitle":subtitle}),
    )
}
pub(super) fn item(v: &Value) -> Value {
    row(v).1
}
pub(super) fn items(v: &Value) -> Result<Vec<Value>> {
    let mut items = v
        .as_array()
        .ok_or("PROTOCOL")?
        .iter()
        .map(row)
        .collect::<Vec<_>>();
    items.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1["name"].as_str().cmp(&a.1["name"].as_str()))
    });
    Ok(items.into_iter().map(|(_, v)| v).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restore_names_removals_and_reports_only_what_was_committed() {
        let preview = json!({"preview":7,"hosts":{"removed":["old"],"skipped":["not ready"]},
            "networks":{"reset":["team"],"ended":["n"]},"danglingKeys":2,"fingerprints":{"removed":2},"keepMissingPrefs":true});
        for zh in [false, true] {
            let t = Text(zh);
            let p = t.preview(&preview, [true; 5], [true, true]);
            assert_eq!(p["dangerous"], true);
            let confirm = p["confirmMessage"].as_str().unwrap();
            assert!(confirm.contains("old") && confirm.contains('2'));
            let v = json!({"steps":{"hosts":{"step":"Committed"},"settings":{"step":"Skipped","reason":"Stale"}},"needsLogin":["n"]});
            let result = t.result(&v, &json!({"items":[{"id":"n","name":"Team"}]}));
            assert_eq!(result["outcome"], "partial");
            assert_eq!(result["retry"], true);
            assert_eq!(result["needsLogin"], json!(["Team"]));
            let busy = t.result(&json!({"steps":{},"abortedAt":"preflight"}), &Value::Null);
            assert_eq!(busy["outcome"], "failed");
            assert_eq!(
                t.preview(&json!({}), [false; 5], [false; 2])["canApply"],
                false
            );
        }
    }
}
