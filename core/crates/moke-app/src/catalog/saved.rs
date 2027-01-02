// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_domain::{
    CatalogState::Ready, MissingReference, RouteDecision, RouteKey, RouteNetwork,
    resolve_host_route,
};
use std::collections::HashSet;

pub(super) type Row = Stored<RestoreHost>;

fn protocol(h: &RestoreHost) -> &'static str {
    if h.host_protocol == RestoreHostProtocol::Telnet {
        "telnet"
    } else if h.use_mosh {
        "mosh"
    } else {
        "ssh"
    }
}

fn exact_code<T: Code + Copy>(value: &str) -> Result<T> {
    let parsed = T::read(value);
    if parsed.code() == value {
        Ok(parsed)
    } else {
        Err("invalid")
    }
}

// An import origin records where a saved host came from. Its old route and
// key path never participate in a connection using the saved record.
pub(super) fn supported(h: &RestoreHost) -> bool {
    matches!(
        h.auth_type,
        RestoreAuthType::Password | RestoreAuthType::Key
    ) && h.private_key_pem.is_empty()
        && h.passphrase.is_empty()
        && moke_domain::parse_forward_ports(&h.forward_ports)
            .invalid
            .is_empty()
}

pub(super) fn auth(row: &Row) -> &'static str {
    if !supported(&row.record) {
        return "unsupported";
    }
    if row.record.host_protocol == RestoreHostProtocol::Telnet {
        return "none";
    }
    match (row.record.auth_type, row.extra.get(USE_SSH_AGENT)) {
        (RestoreAuthType::Key, _) => "key",
        (_, Some(Value::Bool(true))) if row.record.password.is_empty() => "agent",
        (_, None | Some(Value::Bool(_))) => "password",
        _ => "unsupported",
    }
}

/// What the password of `row` is good for: the address, port and user, and
/// the jump host on the way there with its own.
fn password_route(row: &Row, rows: &[Row], networks: &[RouteNetwork]) -> String {
    let host = route_host(&row.record);
    let via = find(rows, &row.record.jump_host_id).ok();
    let via = via.map(|via| route_host(&via.record));
    let first = via.as_ref().unwrap_or(&host);
    let network = networks.iter().find(|n| n.id == first.network_id);
    moke_domain::tmux_target_stamp(&host, via.as_ref(), network)
}

/// Whether the saved password belongs to the route as it is now. Without a
/// note of its route, nobody has entered it for this one.
fn password_fits(row: &Row, rows: &[Row], networks: &[RouteNetwork]) -> bool {
    row.extra
        .get(PASSWORD_ROUTE)
        .is_some_and(|route| *route == password_route(row, rows, networks))
}

/// The saved password of a host at one moment, for telling whether it changed
/// since. Means nothing outside this process.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Version {
    pub tag: u64,
    pub edits: u64,
}

impl Catalog {
    /// The password saved for `hop`, or an empty one if it was not saved for
    /// this route.
    pub(super) fn saved_password(
        &self,
        mut rows: Vec<Row>,
        networks: &[RouteNetwork],
        hop: &moke_domain::RouteHost,
    ) -> Result<(InputText, Version)> {
        let row = find(&rows, &hop.id)?;
        if route_host(&row.record) != *hop || auth(row) != "password" {
            return Err("conflict");
        }
        let (fits, version) = (password_fits(row, &rows, networks), self.version(row));
        let row = rows.iter_mut().find(|r| r.record.id == hop.id);
        let password = InputText::new(std::mem::take(&mut row.ok_or("missing")?.record.password));
        Ok((if fits { password } else { Default::default() }, version))
    }
}

/// Puts `password` into the record for the current route.
pub(super) fn bind_password(
    row: &mut Row,
    rows: &[Row],
    networks: &[RouteNetwork],
    password: &str,
) {
    row.record.password.zeroize();
    row.record.password = password.into();
    let route = password_route(row, rows, networks);
    row.extra.insert(PASSWORD_ROUTE.into(), route.into());
}

pub(super) fn find<'a>(rows: &'a [Row], id: &str) -> Result<&'a Row> {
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
        "protocol":protocol(h),
        "auth":auth(row),"keyId":h.key_id,"jumpHostId":h.jump_host_id,"networkId":h.network_id})
}

pub(super) fn launch_fields(fields: &mut Value, h: &RestoreHost) {
    fields["loginCommand"] = h.login_command.clone().into();
    fields["forwardPorts"] = h.forward_ports.clone().into();
    fields["startupCommand"] = h.startup_command.clone().into();
    fields["tmux"] = (h.persistence == RestoreSessionPersistence::Tmux).into();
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
    launch_fields(&mut fields, h);
    fields["telnetCharset"] = h.telnet_charset.code().into();
    fields["telnetBackspace"] = h.telnet_backspace.code().into();
    fields["revision"] = format!("{:x}", Sha256::digest(fields.to_string())).into();
    fields["last"] = h.last_connected_at.into();
    fields
}

/// The card as the shell shows it, with what does not make it outdated.
pub(super) fn listed(row: &Row, rows: &[Row], networks: &[RouteNetwork]) -> Value {
    let mut fields = card(row, rows);
    let h = &row.record;
    if let Some(origin) = &h.ssh_config {
        fields["importedAt"] = origin.imported_at.into();
    }
    fields["connectCommand"] = moke_domain::host_connect_command(
        &h.host,
        &h.username,
        h.port,
        h.host_protocol == RestoreHostProtocol::Telnet,
        h.use_mosh,
    )
    .into();
    fields["passwordSaved"] = (auth(row) == "password"
        && !row.record.password.is_empty()
        && password_fits(row, rows, networks))
    .into();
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
    let mode = match args.get("protocol") {
        Some(v) => v.as_str().ok_or("invalid")?,
        None => base.map_or("ssh", |h| protocol(&h.record)),
    };
    let telnet = match mode {
        "telnet" => true,
        "ssh" | "mosh" => false,
        _ => return Err("unsupported"),
    };
    let control = |key: &str| text(key).chars().any(char::is_control);
    if !form_host(text("address")) || control("address") {
        return Err("address");
    }
    let port = args
        .get("port")
        .map_or(Some(if telnet { 23 } else { 22 }), Value::as_u64)
        .filter(|p| (1..=65535).contains(p))
        .ok_or("port")?;
    if !telnet && !form_username(text("user")) {
        return Err("user");
    }
    if ["name", "group", "user"].into_iter().any(control)
        || [
            "name",
            "group",
            "auth",
            "jumpHostId",
            "keyId",
            "startupCommand",
            "loginCommand",
            "forwardPorts",
            "telnetCharset",
            "telnetBackspace",
            "jumpRevision",
            "networkId",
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
                | "protocol"
                | "loginCommand"
                | "forwardPorts"
                | "telnetCharset"
                | "telnetBackspace"
                | "jumpRevision"
                | "networkId"
        )
    }) {
        return Err("unsupported");
    }
    let mut row = match base {
        Some(row) => row.clone(),
        None => Stored::decode(json!({"id":id}), storage_id, invalid_id).map_err(|_| "invalid")?,
    };
    let authentication = args
        .get("auth")
        .map_or_else(|| auth(&row), |_| text("auth"));
    let h = &mut row.record;
    h.label = text("name").into();
    h.group = text("group").into();
    h.host = text("address").into();
    h.host_protocol = if telnet {
        RestoreHostProtocol::Telnet
    } else {
        RestoreHostProtocol::Ssh
    };
    h.use_mosh = mode == "mosh";
    h.username = text("user").into();
    if let Some(value) = args.get("loginCommand") {
        h.login_command = value.as_str().ok_or("invalid")?.trim().to_owned();
    }
    if args.get("telnetCharset").is_some() {
        h.telnet_charset = exact_code(text("telnetCharset"))?;
    }
    if args.get("telnetBackspace").is_some() {
        h.telnet_backspace = exact_code(text("telnetBackspace"))?;
    }
    if !telnet && args.get("forwardPorts").is_some() {
        let parsed = moke_domain::parse_forward_ports(text("forwardPorts"));
        if !parsed.invalid.is_empty() {
            return Err("forwardPorts");
        }
        h.forward_ports = parsed
            .ports
            .iter()
            .map(i32::to_string)
            .collect::<Vec<_>>()
            .join(", ");
    }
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
    if args.get("networkId").is_some() {
        h.network_id = text("networkId").into();
    }
    if let Some(previous) = base
        && !same_tmux_target(&route_host(&previous.record), &route_host(h))
    {
        h.password.zeroize();
    }
    if telnet {
        if row.extra.contains_key(USE_SSH_AGENT) {
            row.extra.insert(USE_SSH_AGENT.into(), false.into());
        }
        // Use the portable decoder's single Telnet projection, including
        // clearing credentials, startup commands and multiplexer metadata.
        return Stored::decode(row.value(), storage_id, invalid_id).map_err(|_| "invalid");
    }
    h.auth_type = match authentication {
        "password" => RestoreAuthType::Password,
        "agent" => {
            h.password.zeroize();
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
    if authentication == "agent" || row.extra.contains_key(USE_SSH_AGENT) {
        row.extra
            .insert(USE_SSH_AGENT.into(), (authentication == "agent").into());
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
        if current.record.host_protocol == RestoreHostProtocol::Telnet {
            return Err("jumpUnsupported");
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
        self.matches_route(
            &other.target,
            other.epoch,
            other.card["auth"].as_str(),
            other.card["jump"]["auth"].as_str(),
        )
    }

    pub(super) fn matches_route(
        &self,
        target: &EffectiveTarget,
        epoch: u64,
        auth: Option<&str>,
        jump_auth: Option<&str>,
    ) -> bool {
        // The agent and a password share the portable password auth type.
        self.epoch == epoch
            && moke_domain::same_connection_target(&self.target, target)
            && self.card["auth"].as_str() == auth
            && self.card["jump"]["auth"].as_str() == jump_auth
    }

    pub(super) fn check_launch(&self, fields: &Value) -> Result<()> {
        if ["tmux", "loginCommand", "forwardPorts"]
            .iter()
            .any(|key| fields[*key] != self.card[*key])
            || (fields["tmux"] != true && fields["startupCommand"] != self.card["startupCommand"])
        {
            return Err("conflict");
        }
        Ok(())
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
        let (target, epoch, name) = self.validate_refs(guard, row, &rows, reference).await?;
        let mut fields = card(row, &rows);
        // The displayed name belongs to the route we resolved, even if that
        // network is renamed while the user checks a fingerprint.
        if let Some(name) = name {
            fields["networkName"] = name.into();
        }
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
                == moke_domain::tmux_target_stamp(
                    &target.host,
                    target.jump.as_ref(),
                    target.network.as_ref(),
                ))
        .then(|| h.tmux_session_name.clone());
        let host = Host {
            restoring: previous.is_some_and(|h| h.restoring),
            card: fields,
            target,
            epoch,
            lineage,
            remembered,
            config: None,
        };
        if let Some(old) = previous
            && !old.same_route(&host)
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
    ) -> Result<(EffectiveTarget, u64, Option<String>)> {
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
                || (!profile.telnet && !form_username(&e.username))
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
        let effective = profiles.last().ok_or("missing")?;
        let (networks, epoch, name) = self.route_for(&effective.network_id).await?;
        let target = match resolve_host_route(
            &row.record.id,
            Ready,
            &profiles,
            Ready,
            &networks,
            Ready,
            &keys,
        ) {
            RouteDecision::Ready { target } => target,
            RouteDecision::Missing {
                kind: MissingReference::Key | MissingReference::KeyUnset,
                ..
            } => return Err("keyMissing"),
            RouteDecision::Missing {
                kind: MissingReference::JumpKey | MissingReference::JumpKeyUnset,
                ..
            } => return Err("jumpKeyMissing"),
            RouteDecision::InvalidNetwork { .. } => return Err("CONTROL_CHANGED"),
            _ => return Err("unsupported"),
        };
        Ok((target, epoch, name))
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

#[test]
fn phone_records_project_without_ssh_secrets_or_a_transport_downgrade() {
    for (protocol, mosh, expected) in [
        ("TELNET", true, "telnet"),
        ("SSH", true, "mosh"),
        ("SSH", false, "ssh"),
    ] {
        let row: Row = Stored::decode(
            json!({"id":"saved","hostProtocol":protocol,"useMosh":mosh,
            "host":"example.invalid","username":"u","password":"secret","loginCommand":"sample",
            "telnetCharset":"GB18030","telnetBackspace":"CTRL_H","persistence":"TMUX"}),
            storage_id,
            invalid_id,
        )
        .unwrap();
        let fields = card(&row, &[]);
        assert_eq!(fields["protocol"], expected);
        assert!(!fields.to_string().contains("secret"));
        assert_eq!(fields["tmux"], protocol == "SSH");
        assert_eq!(fields["telnetCharset"], "GB18030");
        if protocol == "TELNET" {
            assert!(row.record.password.is_empty() && row.record.username.is_empty());
            assert_eq!(fields["port"], 23);
        }
    }
}

#[test]
fn restored_hosts_use_saved_routes_without_following_import_paths() {
    for (protocol, mosh, mode) in [("TELNET", false, "none"), ("SSH", true, "password")] {
        let mut row = Row::decode(
            json!({
                "id":"entry","hostProtocol":protocol,"host":"current.invalid","username":"user",
                "useMosh":mosh,"sshConfig":{
                    "names":["alias"],"host":"old.invalid","port":22,"username":"before",
                    "via":[],"keyPath":"old-key-path","importedAt":1
                }
            }),
            storage_id,
            invalid_id,
        )
        .unwrap();
        assert!(row.record.ssh_config.is_some());
        let fields = listed(&row, &[], &[]);
        assert_eq!(fields["importedAt"], 1);
        assert_eq!(fields["revision"], card(&row, &[])["revision"]);
        assert_eq!(fields["auth"], mode);
        assert!(!fields.to_string().contains("old-key-path"));
        let entry = selected(std::slice::from_ref(&row), &fields).unwrap();
        assert_eq!(
            route_host(&entry.record).endpoint.address,
            "current.invalid"
        );
        row.record.network_id = "unavailable".into();
        let routed = card(&row, &[]);
        assert_eq!(routed["auth"], mode);
        assert_eq!(routed["protocol"], fields["protocol"]);
        assert_eq!(routed["networkId"], "unavailable");
        assert!(matches!(
            selected(std::slice::from_ref(&row), &fields),
            Err("conflict")
        ));
    }
}
