// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::local_shell::Target;

pub fn remote_default(value: &Value) -> Option<Target> {
    let target = serde_json::from_value(value.clone()).ok()?;
    match &target {
        Target::Host(id) | Target::SshConfig(id)
            if !id.trim().is_empty() && !id.chars().any(char::is_control) =>
        {
            Some(target)
        }
        _ => None,
    }
}

fn default_card<'a>(list: &'a Value, target: &Target) -> Result<&'a Value> {
    let named = |item: &Value, alias: &str| {
        let aliases = item["aliases"].as_array();
        aliases.is_some_and(|names| names.iter().any(|name| name == alias))
    };
    let key = match target {
        Target::Host(_) => "hosts",
        Target::SshConfig(_) if list["configError"].is_string() => return Err("read"),
        Target::SshConfig(_) => "config",
        _ => return Err("invalid"),
    };
    let mut found = list[key]
        .as_array()
        .ok_or("read")?
        .iter()
        .filter(|item| match target {
            Target::Host(id) => item["id"] == *id,
            Target::SshConfig(alias) => item["name"] == *alias || named(item, alias),
            _ => false,
        });
    let Some(card) = found.next() else {
        // A saved host that leads to the same place is listed instead of the alias.
        let mut saved = list["hosts"].as_array().into_iter().flatten();
        return match target {
            Target::SshConfig(alias) => saved.find(|h| named(h, alias)).ok_or("missing"),
            _ => Err("missing"),
        };
    };
    if found.next().is_some() {
        return Err("conflict");
    }
    if key == "config" && card["mode"] != "native" {
        return Err("unsupported");
    }
    Ok(card)
}

/// The card a default host is listed as, if it can be opened. An alias may be another name of its
/// entry, or stand for a saved host.
pub(crate) fn listed_default(list: &Value, target: &Target) -> Option<Target> {
    let card = default_card(list, target).ok()?;
    let saved = list["hosts"].as_array()?;
    if let Some(host) = saved.iter().find(|h| h["id"] == card["id"]) {
        return Some(Target::Host(host["id"].as_str()?.into()));
    }
    Some(Target::SshConfig(card["name"].as_str()?.into()))
}

impl Catalog {
    /// Only a new default pane follows an alias. A reconnect to an
    /// established session continues to require its original route.
    pub async fn resolve_default(&self, value: &Value) -> Result<Host> {
        let target = remote_default(value).ok_or("invalid")?;
        let list = self
            .list_sources(matches!(target, Target::SshConfig(_)))
            .await?;
        self.resolve(default_card(&list, &target)?).await
    }
}

#[test]
fn remote_default_uses_only_its_own_source_and_fails_closed() {
    let mut list = json!({"hosts":[{"id":"saved","name":"build"}],
        "config":[{"id":"new","name":"renamed","aliases":["build"],"mode":"native"}]});
    let target = Target::SshConfig("build".into());
    assert_eq!(default_card(&list, &target).unwrap()["id"], "new");
    assert_eq!(
        default_card(&list, &Target::Host("saved".into())).unwrap()["name"],
        "build"
    );
    assert_eq!(
        default_card(&list, &Target::Host("build".into())),
        Err("missing")
    );
    list["config"][0]["aliases"] = json!([]);
    assert_eq!(default_card(&list, &target), Err("missing"));
    list["hosts"][0]["aliases"] = json!(["build"]);
    assert_eq!(default_card(&list, &target).unwrap()["id"], "saved");
    list["hosts"][0]["aliases"] = json!([]);
    list["config"][0]["name"] = "build".into();
    list["config"][0]["mode"] = "local".into();
    assert_eq!(default_card(&list, &target), Err("unsupported"));
    list["configError"] = "read".into();
    assert_eq!(default_card(&list, &target), Err("read"));
    for invalid in [
        json!({}),
        json!({"host":""}),
        json!({"sshConfig":"bad\nalias"}),
        json!({"host":"x","sshConfig":"x"}),
    ] {
        assert!(remote_default(&invalid).is_none());
    }
    for v in [json!({"host":"id"}), json!({"sshConfig":"build"})] {
        assert_eq!(json!(remote_default(&v).unwrap()), v);
    }
}
