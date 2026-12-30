// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

pub(super) fn package(q: &Value, target: PackageTarget) -> Option<Value> {
    let tag = q["tag"].as_str()?;
    let requests = manifest_requests(tag)?;
    let answers = replies(q)?;
    if answers.iter().any(|reply| body(reply).is_none()) {
        return Some(json!({}));
    }
    if let Some(request) = requests.get(answers.len()) {
        return Some(json!({"request":wire(request.clone())}));
    }
    let Some(package) = verified(q, target) else {
        return Some(json!({}));
    };
    Some(json!({"file":package.file.package, "transfer":wire(package.request())}))
}

fn verified(q: &Value, target: PackageTarget) -> Option<SignedPackage> {
    let answers = replies(q)?;
    let [manifest, signature] = answers.as_slice() else {
        return None;
    };
    signed_package(
        body(manifest)?.as_bytes(),
        body(signature)?,
        q["tag"].as_str()?,
        q["current"].as_str()?,
        target,
        moke_ssh::keys::verify_ed25519,
    )
}

/// Begin a transfer or a fresh verification of a cached file. Keep the signed evidence in
/// memory and never take a byte count or digest from mutable settings or cache metadata.
pub fn download(q: &Value, target: PackageTarget) -> Option<Download> {
    Some(Download::new(&verified(q, target)?))
}

/// The network cost is the host's observation. Manual consent never overrides a missing
/// signature, an unavailable installation method or an elevated process.
pub(super) fn install(q: &Value) -> Option<Value> {
    let zh = q["language"].as_str()?.starts_with("zh");
    let tr = |en, cn| if zh { cn } else { en };
    let automatic = q["automatic"].as_bool()?;
    let allowed = q["allowed"].as_bool()?;
    let manual = q["manual"] == true;
    let metered = q["metered"] != false;
    let state = q["state"].as_str()?;
    let fetch = allowed && (manual || (automatic && !metered));
    let mut issue = "";
    let mut action = "";
    let mut active = false;
    let mut mark = automatic;
    if allowed {
        match state {
            "idle" => {
                mark = false;
            }
            "offered" if !fetch => {
                action = tr("Download", "下载");
                active = true;
            }
            "offered" | "checking" | "downloading" => {
                mark = false;
                if manual {
                    action = tr("Downloading…", "正在下载…");
                }
            }
            "ready" => {
                action = tr("Restart and update", "重启并更新");
                active = true;
            }
            "preparing" => action = tr("Preparing update…", "正在准备更新…"),
            "installFailed" => {
                issue = tr(
                    "The update could not be installed. Download the installer from GitHub.",
                    "无法安装更新。请前往 GitHub 下载安装程序。",
                )
            }
            "cacheFailed" => {
                mark = false;
                issue = tr("The update folder is unavailable.", "无法使用更新目录。");
                action = tr("Retry", "重试");
                active = true;
            }
            "failed" => {
                mark = false;
                if manual {
                    active = true;
                    action = tr("Retry", "重试");
                    issue = tr("The download or verification failed.", "下载或验证失败。");
                }
            }
            _ => return None,
        }
    }
    Some(
        json!({"fetch":fetch,"action":action,"active":active,"issue":issue,"mark":mark,
        "release":tr("Download from GitHub","前往 GitHub 下载")}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn never_request_an_installer_without_a_valid_signature() {
        let mut q = json!({"ask":"package","tag":"v2.0.0","current":"1.0.0","replies":[]});
        let ask = |q: &Value| answer(q, super::super::tests::X64).unwrap();
        assert_eq!(ask(&q)["request"]["limit"], 32768);
        q["replies"] = json!([{"status":404,"text":""}]);
        assert_eq!(ask(&q), json!({}));
        q["replies"] = json!([{"status":200,"text":"{}"}]);
        assert_eq!(ask(&q)["request"]["limit"], 128);
        q["replies"]
            .as_array_mut()
            .unwrap()
            .push(json!({"status":200,"text":"0".repeat(128)}));
        assert_eq!(ask(&q), json!({}));
        assert!(download(&q, super::super::tests::X64).is_none());
    }

    #[test]
    fn manual_transfer_keeps_its_button_and_can_retry_after_a_failure() {
        let mut q = json!({"language":"en","state":"checking","manual":true,"allowed":true,"automatic":true});
        for state in ["checking", "downloading"] {
            q["state"] = state.into();
            let page = install(&q).unwrap();
            assert_eq!(page["action"], "Downloading…");
            assert_eq!(page["active"], false);
        }
        for state in ["failed", "cacheFailed"] {
            q["state"] = state.into();
            assert_eq!(install(&q).unwrap()["action"], "Retry");
            assert_eq!(install(&q).unwrap()["active"], true);
        }
        q["state"] = "installFailed".into();
        assert_eq!(install(&q).unwrap()["mark"], true);
    }

    #[test]
    fn consent_and_cost_do_not_override_installation_eligibility() {
        for allowed in [false, true] {
            for automatic in [false, true] {
                for metered in [false, true] {
                    for manual in [false, true] {
                        let mut q = json!({"language":"zh","state":"offered","allowed":allowed,
                            "automatic":automatic,"metered":metered,"manual":manual});
                        let plan = install(&q).unwrap();
                        assert_eq!(plan["fetch"], allowed && (manual || automatic && !metered));
                        assert_eq!(
                            plan["active"],
                            allowed && !manual && (!automatic || metered)
                        );
                        q["state"] = "ready".into();
                        assert_eq!(install(&q).unwrap()["active"], allowed);
                    }
                }
            }
        }
    }
}
