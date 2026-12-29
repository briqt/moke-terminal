// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_domain::{
    CatalogState::Ready, MissingReference, RouteDecision, RouteKey, resolve_host_route,
};
use std::collections::HashSet;

pub(super) type Row = Stored<RestoreHost>;

pub(super) fn supported(h: &RestoreHost) -> bool {
    h.host_protocol == RestoreHostProtocol::Ssh
        && matches!(
            h.auth_type,
            RestoreAuthType::Password | RestoreAuthType::Key
        )
        && !h.use_mosh
        && [
            &h.network_id,
            &h.private_key_pem,
            &h.passphrase,
            &h.login_command,
            &h.forward_ports,
        ]
        .iter()
        .all(|s| s.is_empty())
        && h.ssh_config.is_none()
}

pub(super) fn auth(row: &Row) -> &'static str {
    if !supported(&row.record) {
        return "unsupported";
    }
    match (row.record.auth_type, row.extra.get(USE_SSH_AGENT)) {
        (RestoreAuthType::Key, _) => "key",
        (_, Some(Value::Bool(true))) if row.record.password.is_empty() => "agent",
        (_, None | Some(Value::Bool(_))) => "password",
        _ => "unsupported",
    }
}

fn find<'a>(rows: &'a [Row], id: &str) -> Result<&'a Row> {
    let mut matches = rows.iter().filter(|r| r.record.id == id);
    let row = matches.next().ok_or("missing")?;
    if matches.next().is_some() {
        return Err("conflict");
    }
    Ok(row)
}

pub(super) fn hop(row: &Row) -> Value {
    let h = &row.record;
    json!({"id":h.id,"user":h.username,"address":h.host,"port":h.port,
        "auth":auth(row),"keyId":h.key_id,"jumpHostId":h.jump_host_id})
}

pub(super) fn card(row: &Row, rows: &[Row]) -> Value {
    // Only public fields affect the revision. A jump edit must invalidate
    // the frozen reference even when the destination has not changed.
    let h = &row.record;
    let mut fields = hop(row);
    if !h.jump_host_id.is_empty() {
        if let Ok(via) = find(rows, &h.jump_host_id) {
            fields["jump"] = hop(via);
        }
        fields["route"] = format!("{:x}", Sha256::digest(fields.to_string())).into();
    }
    fields["source"] = "saved".into();
    fields["name"] = h.label.clone().into();
    fields["group"] = h.group.clone().into();
    fields["startupCommand"] = h.startup_command.clone().into();
    fields["tmux"] = (h.persistence == RestoreSessionPersistence::Tmux).into();
    fields["revision"] = format!("{:x}", Sha256::digest(fields.to_string())).into();
    fields["last"] = h.last_connected_at.into();
    fields
}

pub(super) fn selected<'a>(rows: &'a [Row], reference: &Value) -> Result<&'a Row> {
    if reference["source"] != "saved" {
        return Err("unsupported");
    }
    let id = reference["id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("invalid")?;
    let row = find(rows, id)?;
    if card(row, rows)["revision"] != reference["revision"] {
        return Err("conflict");
    }
    if auth(row) == "unsupported" {
        return Err("unsupported");
    }
    Ok(row)
}

pub(super) fn draft(args: &Value, id: String, base: Option<&Row>) -> Result<Row> {
    let text = |key: &str| args[key].as_str().unwrap_or("").trim();
    let port = args
        .get("port")
        .map_or(Some(22), Value::as_u64)
        .filter(|p| (1..=65535).contains(p))
        .ok_or("invalid")?;
    if !form_host(text("address"))
        || !form_username(text("user"))
        || ["address", "name", "group", "user"]
            .iter()
            .any(|k| text(k).chars().any(char::is_control))
        || [
            "name",
            "group",
            "auth",
            "jumpHostId",
            "keyId",
            "startupCommand",
            "jumpRevision",
        ]
        .iter()
        .any(|k| args.get(*k).is_some_and(|v| !v.is_string()))
    {
        return Err("invalid");
    }
    if args.as_object().ok_or("invalid")?.keys().any(|k| {
        !matches!(
            k.as_str(),
            "op" | "source"
                | "id"
                | "revision"
                | "address"
                | "port"
                | "name"
                | "user"
                | "group"
                | "auth"
                | "tmux"
                | "jumpHostId"
                | "keyId"
                | "startupCommand"
                | "jumpRevision"
        )
    }) {
        return Err("unsupported");
    }
    let mut row = match base {
        Some(row) => row.clone(),
        None => Stored::decode(json!({"id":id}), storage_id, invalid_id).map_err(|_| "invalid")?,
    };
    let mode = args
        .get("auth")
        .map_or_else(|| auth(&row), |_| text("auth"));
    let h = &mut row.record;
    h.label = text("name").into();
    h.group = text("group").into();
    h.host = text("address").into();
    h.username = text("user").into();
    h.port = port as i32;
    if let Some(enabled) = args.get("tmux") {
        h.persistence = if enabled.as_bool().ok_or("invalid")? {
            RestoreSessionPersistence::Tmux
        } else {
            RestoreSessionPersistence::None
        };
    }
    if args.get("startupCommand").is_some() {
        h.startup_command = text("startupCommand").into();
    }
    if args.get("jumpHostId").is_some() {
        h.jump_host_id = text("jumpHostId").into();
    }
    if let Some(previous) = base
        && !same_tmux_target(&route_host(&previous.record), &route_host(h))
    {
        h.password.clear();
    }
    h.auth_type = match mode {
        "password" => RestoreAuthType::Password,
        "agent" => {
            h.password.clear();
            RestoreAuthType::Password
        }
        "key" => {
            if args.get("keyId").is_some() {
                h.key_id = text("keyId").into();
            }
            if h.key_id.is_empty() {
                return Err("selectKey");
            }
            RestoreAuthType::Key
        }
        _ => return Err("unsupported"),
    };
    if mode == "agent" || row.extra.contains_key(USE_SSH_AGENT) {
        row.extra
            .insert(USE_SSH_AGENT.into(), (mode == "agent").into());
    }
    Ok(row)
}

fn check_jump(row: &Row, rows: &[Row]) -> Result<Option<&'static str>> {
    let mut seen = HashSet::new();
    let mut current = row;
    let mut mode = None;
    while !current.record.jump_host_id.is_empty() {
        seen.insert(&current.record.id);
        let id = &current.record.jump_host_id;
        if seen.contains(id) {
            return Err("jumpCycle");
        }
        match find(rows, id) {
            Ok(next) => current = next,
            Err("missing") if mode.is_some() => return Err("jumpChain"),
            Err("missing") => return Err("jumpMissing"),
            Err(e) => return Err(e),
        }
        mode = Some(auth(current));
    }
    if seen.len() > 1 {
        return Err("jumpChain");
    }
    if mode == Some("unsupported") {
        return Err("jumpUnsupported");
    }
    Ok(mode)
}

impl Host {
    pub fn same_route(&self, other: &Self) -> bool {
        self.target == other.target
            && self.card["auth"] == other.card["auth"]
            && self.card["jump"] == other.card["jump"]
    }
}

impl Catalog {
    pub(super) async fn saved(
        &self,
        guard: &MutexGuard<'_, u64>,
        reference: &Value,
        previous: Option<&Host>,
    ) -> Result<Host> {
        let (rows, lineage) = self.hosts(guard).await?;
        let row = find(&rows, reference["id"].as_str().ok_or("invalid")?)?;
        let target = self.validate_refs(guard, row, &rows, reference).await?;
        let fields = card(row, &rows);
        if previous.is_none() {
            selected(&rows, reference)?;
        }
        if auth(row) == "unsupported" {
            return Err("unsupported");
        }
        let h = &row.record;
        let remembered = (fields["tmux"] == true
            && !h.tmux_session_name.is_empty()
            && h.tmux_target_stamp
                == moke_domain::tmux_target_stamp(&target.host, target.jump.as_ref(), None))
        .then(|| h.tmux_session_name.clone());
        let host = Host {
            restoring: previous.is_some_and(|h| h.restoring),
            card: fields,
            target,
            lineage,
            remembered,
            config: None,
        };
        if let Some(old) = previous
            && (!old.same_route(&host)
                || host.card["tmux"] != old.card["tmux"]
                || (host.card["tmux"] != true
                    && host.card["startupCommand"] != old.card["startupCommand"]))
        {
            return Err("conflict");
        }
        Ok(host)
    }

    pub(super) async fn validate_refs(
        &self,
        guard: &MutexGuard<'_, u64>,
        row: &Row,
        rows: &[Row],
        args: &Value,
    ) -> Result<EffectiveTarget> {
        let via = check_jump(row, rows)?;
        let mut profiles = vec![route_host(&row.record)];
        if via.is_some() {
            let next = find(rows, &row.record.jump_host_id)?;
            if let Some(revision) = args.get("jumpRevision")
                && card(next, rows)["revision"] != *revision
            {
                return Err("conflict");
            }
            profiles.push(route_host(&next.record));
        }
        for profile in &profiles {
            let e = &profile.endpoint;
            if !form_host(&e.address)
                || !form_username(&e.username)
                || !(1..=65535).contains(&e.port)
            {
                return Err(if profile.id == row.record.id {
                    "invalid"
                } else {
                    "jumpUnsupported"
                });
            }
        }
        let keys = if via == Some("key") || auth(row) == "key" {
            self.stored_keys(guard)
                .await?
                .into_iter()
                .map(|k| RouteKey {
                    id: k.record.id,
                    available: true,
                })
                .collect()
        } else {
            vec![]
        };
        let target =
            match resolve_host_route(&row.record.id, Ready, &profiles, Ready, &[], Ready, &keys) {
                RouteDecision::Ready { target } => target,
                RouteDecision::Missing {
                    kind: MissingReference::Key | MissingReference::KeyUnset,
                    ..
                } => return Err("keyMissing"),
                RouteDecision::Missing {
                    kind: MissingReference::JumpKey | MissingReference::JumpKeyUnset,
                    ..
                } => return Err("jumpKeyMissing"),
                _ => return Err("unsupported"),
            };
        Ok(target)
    }
}

#[test]
fn jump_identity_and_invalid_chains_never_fall_back_to_direct() {
    let make = |id: &str, via: &str| {
        draft(
            &json!({"user":"user","address":id,"jumpHostId":via}),
            id.into(),
            None,
        )
        .unwrap()
    };
    let host = make("target", "gateway");
    for (rows, expected) in [
        (vec![], "jumpMissing"),
        (vec![make("gateway", "target")], "jumpCycle"),
        (vec![make("gateway", "gateway")], "jumpCycle"),
        (
            vec![make("gateway", "third"), make("third", "")],
            "jumpChain",
        ),
    ] {
        assert_eq!(check_jump(&host, &rows), Err(expected));
    }
    let mut rows = vec![host.clone(), make("gateway", "")];
    let frozen = card(&host, &rows);
    assert_eq!(check_jump(&host, &rows), Ok(Some("password")));
    rows[1].record.port += 1;
    assert!(matches!(selected(&rows, &frozen), Err("conflict")));
}

#[test]
fn editing_a_password_host_retains_unexposed_fields_and_inactive_key() {
    let old = Row::decode(
        json!({"id":"saved","host":"node","username":"user","keyId":"inactive",
        "password":"hidden","group":"g","startupCommand":"exec task","other":45}),
        storage_id,
        invalid_id,
    )
    .unwrap();
    let args = json!({"address":"node","user":"user","name":"other","group":"g"});
    let edit = draft(&args, "saved".into(), Some(&old)).unwrap();
    let mut expected = old;
    expected.record.label = "other".into();
    assert!(edit == expected);
    assert!(card(&edit, &[]).get("password").is_none());
}

#[test]
fn a_saved_password_takes_precedence_over_a_stale_agent_preference() {
    let row = Row::decode(
        json!({"id":"h","host":"node","username":"user","password":"stored",
        "useSshAgent":true}),
        storage_id,
        invalid_id,
    )
    .unwrap();
    let shown = card(&row, &[]);
    assert_eq!(shown["auth"], "password");
    assert!(selected(std::slice::from_ref(&row), &shown).is_ok());
    assert!(shown.get("password").is_none());
}
