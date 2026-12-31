// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! One turn of the About page. The host holds the returned model and cancels a superseded
//! request before starting its replacement. Only the current request can send "finished".
use super::*;

pub(super) fn action(q: &Value, target: PackageTarget) -> Option<Value> {
    let current = q["current"].as_str()?;
    let now = q["now"].as_u64()?;
    let event = q["event"].as_str()?;
    let zh = q["language"] == "zh";
    let mut model = q["model"].clone();
    let mut patch = json!({});
    let mut show = false;
    let mut cancel = false;
    let mut run = false;
    match event {
        "load" => {
            let settings = &q["settings"];
            model = json!({"auto":settings["checkUpdates"] != false, "previews":settings["previewUpdates"],
                "record":settings["updateCheck"]});
        }
        "auto" => {
            model["auto"] = q["value"].as_bool()?.into();
            patch["checkUpdates"] = model["auto"].clone();
            if model["task"] == "automatic" && model["auto"] == false {
                cancel = true;
                model["task"] = Value::Null;
            }
        }
        "previews" => {
            model["previews"] = q["value"].as_bool()?.into();
            model["record"] = json!({"tag":"","at":0});
            patch = json!({"previewUpdates":model["previews"],"updateCheck":model["record"]});
            cancel = true;
            run = model["auto"] == true;
            model["task"] = if run { "manual".into() } else { Value::Null };
            model["error"] = Value::Null;
        }
        "finished" => {
            let result = &q["result"];
            let view = model["task"] == "view";
            if result["state"] == "newer" || result["state"] == "current" {
                model["record"] = json!({"tag":result["tag"].as_str().unwrap_or(""),"at":now});
                patch["updateCheck"] = model["record"].clone();
                model["error"] = Value::Null;
                show = view && result["state"] == "newer";
            } else if view {
                show = true;
            } else if model["task"] == "manual" {
                model["error"] = result["reason"].as_str().unwrap_or("unreadable").into();
            }
            model["task"] = Value::Null;
        }
        "tick" | "press" => (),
        _ => return None,
    }
    let tag = model["record"]["tag"].as_str().unwrap_or("").to_owned();
    let at = model["record"]["at"].as_u64().unwrap_or(0);
    let known = answer(
        &json!({"ask":"remembered","current":current,"previews":model["previews"],
        "now":now,"tag":tag,"at":at}),
        target,
    )?;
    let newer = known["state"] == "newer";
    let due = at == 0 || known["due"] == true;
    let auto = model["auto"] == true;
    if event == "press" {
        if newer && !due {
            show = true;
        } else {
            cancel = true;
            run = true;
            model["task"] = if newer { "view" } else { "manual" }.into();
        }
    } else if matches!(event, "tick" | "auto") && auto && due && model["task"].is_null() {
        model["task"] = "automatic".into();
        run = true;
    }
    let busy = matches!(model["task"].as_str(), Some("manual" | "view"));
    let tr = |en, cn| if zh { cn } else { en };
    let version = tag.trim_start_matches('v');
    let (button, status) = if busy {
        (
            tr("Check for updates", "检查更新"),
            tr("Checking…", "正在检查…").to_owned(),
        )
    } else if newer {
        (
            tr("View update", "查看更新"),
            if zh {
                format!("发现新版本 {version}")
            } else {
                format!("New version {version} available")
            },
        )
    } else if let Some(code) = model["error"].as_str() {
        (
            tr("Retry", "重试"),
            crate::message::text(&format!("update.{code}"), zh)?.to_owned(),
        )
    } else {
        (
            tr("Check for updates", "检查更新"),
            if at > 0 {
                tr("Up to date. Last checked: ", "已是最新版本。上次检查：")
            } else {
                ""
            }
            .to_owned(),
        )
    };
    let kind = match target.kind {
        PackageKind::Deb => "deb",
        PackageKind::Rpm => "rpm",
        PackageKind::Dmg => "dmg",
        PackageKind::Exe => "exe",
        PackageKind::Apk => "apk",
    };
    let arch = match target.arch {
        Arch::X64 => "x64",
        Arch::Arm64 => "arm64",
    };
    let package = format!("{arch} · {kind}");
    Some(json!({
        "model":model,"patch":patch,"cancel":cancel,"run":run,"show":show && newer,
        "fallback":if model["error"]=="tlsUnavailable" {Some(format!("{REPOSITORY}/releases"))} else {None},
        "auto":auto,"previews":known["previews"],"mark":auto && newer,"busy":busy,
        "tag":tag,"page":known["page"],"status":status,"button":button,"package":package,
        "date":if !busy && !newer && model["error"].is_null() {at} else {0},
        "title":if zh {format!("新版 {version}")}else{format!("Update to {version}")},
        "line":format!("{current} → {version}"),
        "automatic":tr("Check for updates automatically","自动检查更新"),
        "include":tr("Include pre-releases","包含预览版"),
        "loading":tr("Loading release notes…","正在读取更新说明…"),
        "missing":if zh {format!("此版本没有适用于 {package} 的安装程序。")}else{format!("This release has no installer for {package}.")},
        "notes":tr("View release notes","查看更新说明"),"log":tr("Changelog","更新日志"),
        "download":tr("Download from GitHub","前往 GitHub 下载")
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manual_checks_supersede_automatic_ones_and_stale_details_survive_a_failed_refresh() {
        let mut q = json!({"ask":"action","current":"1.0.0","now":77777,"settings":{}});
        let mut turn = |event: &str, value: Value| {
            q["event"] = event.into();
            q["value"] = value.clone();
            q["result"] = value;
            let out = answer(&q, super::super::tests::X64).unwrap();
            q["model"] = out["model"].clone();
            out
        };
        assert_eq!(turn("load", Value::Null)["previews"], false);
        assert_eq!(turn("tick", Value::Null)["run"], true);
        assert_eq!(turn("press", Value::Null)["cancel"], true);
        assert_eq!(turn("auto", false.into())["cancel"], false);
        let found = turn("finished", json!({"state":"newer","tag":"v1.1.0"}));
        assert_eq!(found["mark"], false);
        assert_eq!(turn("press", Value::Null)["show"], true);

        q["now"] = 100000.into();
        let view = answer(&q, super::super::tests::X64).unwrap();
        assert_eq!(view["run"], true);
        q["model"] = view["model"].clone();
        q["event"] = "finished".into();
        assert_eq!(answer(&q, super::super::tests::X64).unwrap()["show"], true);
    }
}
