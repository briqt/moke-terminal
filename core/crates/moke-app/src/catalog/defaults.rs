// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_domain::local_shell::Target;

pub fn default_card<'a>(list: &'a Value, target: &Target) -> Result<&'a Value> {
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

impl Catalog {
    pub async fn resolve_default(&self, target: Target) -> Result<Host> {
        let list = self
            .list_sources(matches!(target, Target::SshConfig(_)))
            .await?;
        self.resolve(default_card(&list, &target)?).await
    }
}
