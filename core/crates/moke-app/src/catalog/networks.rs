// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Only editable, non-secret fields are projected. Mutations start from the
//! selected record so undisplayed fields and unchanged credentials survive.
use super::*;
use moke_domain::{
    RouteNetwork, count_network_users,
    network::{login, url},
};
use moke_kernel::{
    network::{LoginDraft, Network, bridge::Secret},
    store::{NetworkCleanupResult, StoreResult},
};

pub(crate) const DEFAULT_CONTROL: &str = "https://controlplane.tailscale.com";
type Entry = Stored<RestoreNetwork>;

fn summary(n: &RestoreNetwork) -> Value {
    let mut fields = json!({"id":n.id,"name":n.name,"kind":n.kind.code(),"revision":n.revision});
    if n.kind == RestoreNetworkKind::Tailscale {
        let invalid = moke_domain::control_url_has_private_parts(&n.control_url);
        fields["invalidControl"] = invalid.into();
        fields["controlUrl"] = if invalid {
            Value::Null
        } else {
            n.control_url.clone().into()
        };
        fields["deviceName"] = n.device_name.clone().into();
    } else {
        fields["proxyType"] = n.proxy_type.code().into();
        fields["proxyHost"] = n.proxy_host.clone().into();
        fields["proxyPort"] = n.proxy_port.into();
        fields["username"] = n.username.clone().into();
        fields["hasPassword"] = (!n.password.is_empty()).into();
        fields["extraCaPem"] = n.extra_ca_pem.clone().into();
    }
    fields["stamp"] = format!("{:x}", Sha256::digest(fields.to_string())).into();
    fields
}

fn selected_network<'a>(rows: &'a [Entry], args: &Value) -> Result<&'a Entry> {
    let mut matches = rows.iter().filter(|row| args["id"] == row.record.id);
    let row = matches.next().ok_or("missing")?;
    if matches.next().is_some() || args["stamp"] != summary(&row.record)["stamp"] {
        return Err("conflict");
    }
    Ok(row)
}

fn draft_network(
    args: &Value,
    base: Option<&Entry>,
    mut secret: InputText,
) -> Result<(Entry, Secret)> {
    let text = |k: &str| args[k].as_str().ok_or("invalid");
    let name = text("name")?.trim();
    if name.is_empty() {
        return Err("nameRequired");
    }
    let kind = match text("kind")? {
        "PROXY" => RestoreNetworkKind::Proxy,
        "TAILSCALE" => RestoreNetworkKind::Tailscale,
        _ => return Err("invalid"),
    };
    let mut row = if let Some(old) = base {
        if old.record.kind != kind {
            return Err("conflict");
        }
        old.clone()
    } else {
        Stored::<RestoreNetwork>::decode(
            json!({"id":crate::new_id().map_err(|_|"write")?,"kind":kind.code()}),
            storage_id,
            invalid_id,
        )
        .map_err(|_| "invalid")?
    };
    let n = &mut row.record;
    n.name = name.into();
    if kind == RestoreNetworkKind::Tailscale {
        n.control_url = text("controlUrl")?.trim().into();
        if !url::valid(&n.control_url) {
            return Err("control");
        }
        n.device_name = text("deviceName")?.trim().into();
        if !login::startable(&n.device_name, "") {
            return Err("device");
        }
        let key = login::auth_key(&secret);
        if !login::startable(&n.device_name, key) || (args["useKey"] == true && key.is_empty()) {
            return Err("authKey");
        }
        return Ok((row, Secret::new(key)));
    }
    n.proxy_type = match text("proxyType")? {
        "SOCKS5" => RestoreProxyType::Socks5,
        "SOCKS4" => RestoreProxyType::Socks4,
        "HTTP" => RestoreProxyType::Http,
        "HTTPS" => RestoreProxyType::Https,
        _ => return Err("invalid"),
    };
    n.proxy_host = text("proxyHost")?.trim().into();
    if !moke_domain::form_host(&n.proxy_host) {
        return Err("address");
    }
    n.proxy_port = args["proxyPort"]
        .as_u64()
        .filter(|n| (1..=65535).contains(n))
        .ok_or("port")? as i32;
    n.username = text("username")?.into();
    let valid = |s: &str| s.len() <= 255 && !s.contains(['\0', '\r', '\n']);
    if !valid(&n.username)
        || matches!(
            n.proxy_type,
            RestoreProxyType::Http | RestoreProxyType::Https
        ) && n.username.contains(':')
    {
        return Err("proxyUser");
    }
    n.extra_ca_pem = if n.proxy_type == RestoreProxyType::Https {
        text("extraCaPem")?.trim().into()
    } else {
        String::new()
    };
    if !n.extra_ca_pem.is_empty()
        && (!n.extra_ca_pem.starts_with("-----BEGIN CERTIFICATE-----")
            || !n.extra_ca_pem.ends_with("-----END CERTIFICATE-----")
            || n.extra_ca_pem.len() > 32768)
    {
        return Err("ca");
    }
    if n.proxy_type == RestoreProxyType::Socks4 {
        n.password.clear();
    } else if args["keepPassword"] != true {
        if !valid(&secret) {
            return Err("proxyPassword");
        }
        n.password = std::mem::take(&mut *secret);
    } else if base.is_some_and(|b| {
        b.record.proxy_host != n.proxy_host
            || b.record.proxy_port != n.proxy_port
            || b.record.proxy_type != n.proxy_type
            || b.record.username != n.username
            || b.record.extra_ca_pem != n.extra_ca_pem
    }) {
        // A saved credential is scoped to its original endpoint and trust settings.
        return Err("proxyCredentials");
    }
    Ok((row, Secret::default()))
}

fn outcome(result: StoreResult, id: &str) -> Result<Value> {
    use StoreStatus::*;
    if matches!(
        result.cleanup,
        Some(NetworkCleanupResult::Failed | NetworkCleanupResult::Unfinished)
    ) {
        return Err("unconfirmed");
    }
    match result.status {
        Saved | Unchanged | AlreadyDone => Ok(
            json!({"id":id,"offline":matches!(result.cleanup,Some(NetworkCleanupResult::Cleared{logged_out:false}))}),
        ),
        Missing => Err("missing"),
        Conflict => Err("conflict"),
        DuplicateName => Err("duplicateNetwork"),
        TailnetLimit => Err("limit"),
        Invalid => Err("invalid"),
        Busy => Err("busy"),
        Unreadable => Err("read"),
        Unknown => Err("unconfirmed"),
        Cancelled => Err("cancelled"),
        _ => Err("write"),
    }
}

impl Catalog {
    pub(super) async fn networks(
        &self,
    ) -> Result<(Vec<Entry>, std::collections::HashMap<String, u64>)> {
        let view = self
            .store
            .view(self.root, vec![Block::Networks], false, true)
            .await
            .ok_or("read")?;
        let block = view.blocks.first().ok_or("read")?;
        let entries = match block.state {
            ReadState::Missing => vec![],
            ReadState::Values => network_rows(
                block.bytes.as_ref().ok_or("read")?.as_ref(),
                storage_id,
                invalid_id,
                DEFAULT_CONTROL,
            )
            .map_err(|_| "read")?,
            _ => return Err("read"),
        };
        let routes = entries
            .iter()
            .map(|n| route_network(&n.record))
            .collect::<Vec<_>>();
        self.directory.send_if_modified(|d| {
            if d.networks.as_ref() == Some(&routes) && d.epochs == view.epochs {
                return false;
            }
            d.networks = Some(routes);
            d.epochs.clone_from(&view.epochs);
            true
        });
        Ok((entries, view.epochs))
    }
    /// The networks as they lead somewhere. Without them, a password saved for
    /// a host in a network fits nowhere.
    pub(super) async fn routes(&self) -> Vec<RouteNetwork> {
        let entries = self.networks().await.map(|(entries, _)| entries);
        let entries = entries.unwrap_or_default();
        entries.iter().map(|n| route_network(&n.record)).collect()
    }
    pub(super) async fn route_for(
        &self,
        id: &str,
    ) -> Result<(Vec<RouteNetwork>, u64, Option<String>)> {
        if id.trim().is_empty() {
            return Ok((vec![], 0, None));
        }
        let (entries, epochs) = self.networks().await.map_err(|_| "networkRead")?;
        let mut matches = entries.iter().filter(|n| n.record.id == id);
        let entry = matches.next().ok_or("networkMissing")?;
        if matches.next().is_some() {
            return Err("conflict");
        }
        Ok((
            vec![route_network(&entry.record)],
            epochs.get(id).copied().unwrap_or_default(),
            Some(entry.record.name.clone()),
        ))
    }
    pub async fn network_list(&self) -> Result<Value> {
        let guard = self.writes.lock().await;
        let (entries, _) = self.networks().await?;
        let hosts = self.hosts(&guard).await.ok().map(|(rows, _)| {
            rows.iter()
                .map(|row| route_host(&row.record))
                .collect::<Vec<_>>()
        });
        let routes = entries
            .iter()
            .map(|n| route_network(&n.record))
            .collect::<Vec<_>>();
        let rows = entries
            .iter()
            .map(|row| {
                let mut v = summary(&row.record);
                v["hosts"] = hosts
                    .as_ref()
                    .map(|h| count_network_users(&row.record.id, h, &routes))
                    .into();
                v
            })
            .collect::<Vec<_>>();
        Ok(json!({"items":rows,"defaultControl":DEFAULT_CONTROL}))
    }

    async fn network_edit(&self, next: &mut u64, edit: StoreEdit) -> Result<StoreResult> {
        *next += 1;
        let op = OperationId {
            serial: *next,
            ..self.root
        };
        if self.store.submit(self.root, op, edit) != Admission::Accepted {
            return Err("busy");
        }
        self.store.result(self.root, op).await.ok_or("unconfirmed")
    }

    pub async fn save_network(
        &self,
        network: &Network,
        args: &Value,
        secret: InputText,
        cancel: &AtomicBool,
    ) -> Result<Value> {
        let mut guard = self.writes.lock().await;
        let (rows, _) = self.networks().await?;
        let base = if args.get("id").is_some() {
            Some(selected_network(&rows, args)?)
        } else {
            None
        };
        let (draft, auth_key) = draft_network(args, base, secret)?;
        let editing = base.is_some();
        let entry = encoded(&draft);
        if cancel.load(Ordering::Acquire) {
            return Err("cancelled");
        }
        let result = if args["login"] == true {
            if draft.record.kind != RestoreNetworkKind::Tailscale {
                return Err("invalid");
            }
            network
                .login(
                    self.store.login_steps().ok_or("closed")?,
                    LoginDraft {
                        entry,
                        editing,
                        auth_key,
                    },
                )
                .await
        } else {
            self.network_edit(&mut guard, StoreEdit::NetworkPut { entry, editing })
                .await?
        };
        let _ = self.networks().await;
        outcome(result, &draft.record.id)
    }
    pub async fn retire_network(
        &self,
        args: &Value,
        logout: bool,
        cancel: &AtomicBool,
    ) -> Result<Value> {
        let mut guard = self.writes.lock().await;
        let (rows, _) = self.networks().await?;
        let row = selected_network(&rows, args)?;
        let expected = route_network(&row.record);
        let edit = if logout {
            if row.record.kind != RestoreNetworkKind::Tailscale {
                return Err("invalid");
            }
            StoreEdit::NetworkLogout {
                expected,
                preview: Some(encoded(row)),
            }
        } else {
            StoreEdit::NetworkDelete { expected }
        };
        if cancel.load(Ordering::Acquire) {
            return Err("cancelled");
        }
        // Only the still-current record can interrupt a transfer. The SFTP
        // channel needs its session until it has finished rolling back.
        let uploads = self.uploads.pause(&row.record.id).await?;
        if cancel.load(Ordering::Acquire) {
            return Err("cancelled");
        }
        let result = self.network_edit(&mut guard, edit).await?;
        let _ = self.networks().await;
        let mut result = outcome(result, &row.record.id)?;
        if uploads.interrupted {
            result["uploadStopped"] = true.into();
        }
        Ok(result)
    }
}

#[test]
fn https_password_is_bound_to_the_trusted_roots() {
    let mut args = json!({
        "kind":"PROXY", "name":"relay", "proxyType":"HTTPS", "proxyHost":"relay.invalid",
        "proxyPort":443, "username":"guest", "extraCaPem":""
    });
    let input = |value: &str| InputText::new(value.to_owned());
    let (original, _) = draft_network(&args, None, input("old")).unwrap();
    args["keepPassword"] = true.into();
    args["extraCaPem"] = "-----BEGIN CERTIFICATE-----\nAQ==\n-----END CERTIFICATE-----".into();
    assert!(matches!(
        draft_network(&args, Some(&original), input("")),
        Err("proxyCredentials")
    ));
    args["keepPassword"] = false.into();
    let (updated, _) = draft_network(&args, Some(&original), input("new")).unwrap();
    args["keepPassword"] = true.into();
    let (same, _) = draft_network(&args, Some(&updated), input("")).unwrap();
    assert!(same.record.password == "new");
    args["extraCaPem"] = "".into();
    assert!(matches!(
        draft_network(&args, Some(&updated), input("")),
        Err("proxyCredentials")
    ));
}
