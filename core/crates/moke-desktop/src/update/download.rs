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
}
