// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Saved SSH destinations. A card, edit and reconnect all refer to the
//! record the user saw, never a fresh lookup by display name.
use moke_domain::{EffectiveTarget, form_host, form_username, store::*};
use moke_kernel::{
    Kernel,
    control::{Admission, OperationId},
    store::{Block, ReadState, Storage, StoreEdit, StoreStatus},
};
use moke_ssh::keys::storage_id;
use sha2::{Digest, Sha256};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::Mutex;

mod login;
pub use login::{Login, Prompt};

pub type Result<T> = std::result::Result<T, &'static str>;

pub struct Catalog {
    store: Storage,
    root: OperationId,
    // Keep the last read, original record check and submit together. The
    // block adapter also checks for a concurrent write by another process.
    writes: Mutex<u64>,
}

#[derive(Clone)]
pub struct Host {
    pub card: Value,
    pub target: EffectiveTarget,
    pub lineage: u64,
}

fn invalid_id() -> std::result::Result<String, Error> {
    Err(Error::Unreadable)
}

fn encoded(record: &Stored<RestoreHost>) -> moke_kernel::store::StoreBytes {
    record.value().to_string().into_bytes().into()
}

fn supported(h: &RestoreHost) -> bool {
    h.host_protocol == RestoreHostProtocol::Ssh
        && h.auth_type == RestoreAuthType::Password
        && !h.use_mosh
        && h.persistence == RestoreSessionPersistence::None
        && [
            &h.network_id,
            &h.jump_host_id,
            &h.key_id,
            &h.password,
            &h.private_key_pem,
            &h.passphrase,
            &h.startup_command,
            &h.login_command,
            &h.forward_ports,
        ]
        .iter()
        .all(|s| s.is_empty())
        && h.ssh_config.is_none()
}

fn card(h: &RestoreHost) -> Value {
    // Timestamps change on connection and do not invalidate an open form.
    // Neither secrets nor a digest derived from them belong in a card.
    let mut fields = json!({"source":"saved","id":h.id,"name":h.label,"group":h.group,
        "user":h.username,"address":h.host,"port":h.port,
        "auth":if supported(h) {"password"}else{"unsupported"}});
    fields["revision"] = format!("{:x}", Sha256::digest(fields.to_string())).into();
    fields["last"] = h.last_connected_at.into();
    fields
}

fn selected(mut rows: Vec<Stored<RestoreHost>>, reference: &Value) -> Result<Stored<RestoreHost>> {
    if reference["source"] != "saved" {
        return Err("unsupported");
    }
    let id = reference["id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("invalid")?;
    let i = rows
        .iter()
        .position(|h| h.record.id == id)
        .ok_or("missing")?;
    let chosen = rows.swap_remove(i);
    if rows.iter().any(|h| h.record.id == id)
        || card(&chosen.record)["revision"] != reference["revision"]
    {
        return Err("conflict");
    }
    if !supported(&chosen.record) {
        return Err("unsupported");
    }
    Ok(chosen)
}

fn draft(args: &Value, id: String) -> Result<Stored<RestoreHost>> {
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
        )
    }) || args.get("auth").is_some_and(|v| v != "password")
    {
        return Err("unsupported");
    }
    Stored::decode(
        json!({"id":id,"label":text("name"),"group":text("group"),"host":text("address"),
        "username":text("user"),"port":port}),
        storage_id,
        invalid_id,
    )
    .map_err(|_| "invalid")
}

impl Catalog {
    pub fn open(kernel: &Kernel) -> Arc<Self> {
        let root = OperationId {
            instance: kernel.port.instance(),
            serial: 1 << 62,
        };
        assert_eq!(kernel.store.open(&kernel.port, root), Admission::Accepted);
        Arc::new(Self {
            store: kernel.store.clone(),
            root,
            writes: Mutex::new(root.serial),
        })
    }
    pub async fn finish(&self) {
        self.store.finish(self.root).await;
    }
    async fn read(&self, name: Block) -> Result<(moke_kernel::store::StoreBytes, u64)> {
        let mut view = self
            .store
            .view(self.root, vec![name], false, true)
            .await
            .ok_or("read")?;
        let b = view.blocks.pop().ok_or("read")?;
        let bytes = match b.state {
            ReadState::Values => b.bytes.ok_or("read")?,
            ReadState::Missing => if name == Block::Trust {
                b"{}".to_vec()
            } else {
                b"[]".to_vec()
            }
            .into(),
            _ => return Err("read"),
        };
        Ok((bytes, view.lineage))
    }
    async fn hosts(&self) -> Result<(Vec<Stored<RestoreHost>>, u64)> {
        let (bytes, lineage) = self.read(Block::Hosts).await?;
        Ok((
            rows(bytes.as_ref(), storage_id, invalid_id).map_err(|_| "read")?,
            lineage,
        ))
    }
    async fn submit(&self, next: &mut u64, edit: StoreEdit, cancel: &AtomicBool) -> Result<()> {
        if cancel.load(Ordering::Acquire) {
            return Err("cancelled");
        }
        *next += 1;
        let id = OperationId {
            serial: *next,
            ..self.root
        };
        if self.store.submit(self.root, id, edit) != Admission::Accepted {
            return Err("busy");
        }
        let result = self.store.result(self.root, id).await.ok_or("write")?;
        use StoreStatus::*;
        match result.status {
            Saved | Unchanged | AlreadyDone => Ok(()),
            Missing => Err("missing"),
            Conflict => Err("conflict"),
            Invalid => Err("invalid"),
            Unreadable => Err("read"),
            _ => Err("write"),
        }
    }
    pub async fn list(&self) -> Result<Value> {
        let (hosts, _) = self.hosts().await?;
        Ok(json!({"hosts":hosts.iter().map(|h|card(&h.record)).collect::<Vec<_>>() }))
    }
    pub async fn resolve(&self, reference: &Value) -> Result<Host> {
        let (hosts, lineage) = self.hosts().await?;
        let h = selected(hosts, reference)?.record;
        if !form_host(&h.host) || !form_username(&h.username) || !(1..=65535).contains(&h.port) {
            return Err("invalid");
        }
        Ok(Host {
            card: card(&h),
            target: EffectiveTarget {
                host: route_host(&h),
                jump: None,
                network: None,
            },
            lineage,
        })
    }
    pub async fn save(&self, args: &Value, cancel: &AtomicBool) -> Result<Value> {
        let mut next = self.writes.lock().await;
        let (id, base) = if args.get("id").is_some() {
            let existing = selected(self.hosts().await?.0, args)?;
            (existing.record.id.clone(), Some(encoded(&existing)))
        } else {
            if args.get("revision").is_some() || args.get("source").is_some_and(|v| v != "saved") {
                return Err("invalid");
            }
            (
                crate::windows::storage::new_id().map_err(|_| "write")?,
                None,
            )
        };
        let entry = draft(args, id)?;
        let edit = StoreEdit::HostPut {
            entry: encoded(&entry),
            editing: base.is_some(),
            base,
        };
        self.submit(&mut next, edit, cancel).await?;
        Ok(card(&entry.record))
    }
    pub async fn delete(&self, reference: &Value, cancel: &AtomicBool) -> Result<()> {
        let mut next = self.writes.lock().await;
        let row = selected(self.hosts().await?.0, reference)?;
        self.submit(
            &mut next,
            StoreEdit::HostDelete { id: row.record.id },
            cancel,
        )
        .await
    }
    pub async fn touch(&self, reference: &Value) -> Result<()> {
        let mut next = self.writes.lock().await;
        let host = self.resolve(reference).await?;
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| "write")?
            .as_millis() as i64;
        self.submit(
            &mut next,
            StoreEdit::HostTouch {
                id: host.target.host.id,
                at,
            },
            &AtomicBool::new(false),
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_card_cannot_be_reused_after_an_edit() {
        let fields = json!({"name":"a","user":"person","address":"first"});
        let mut row = draft(&fields, "id".into()).unwrap();
        let saved = card(&row.record);
        row.record.last_connected_at = 123;
        assert!(selected(vec![row.clone()], &saved).is_ok());
        row.record.host = "second".into();
        assert!(matches!(
            selected(vec![row.clone()], &saved),
            Err("conflict")
        ));
        row.record.network_id = "other".into();
        assert!(matches!(
            selected(vec![row.clone()], &card(&row.record)),
            Err("unsupported")
        ));
    }
}
