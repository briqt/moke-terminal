// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Public key summaries and the private, per-authentication read.
use super::{
    config::{READS, reading},
    *,
};
use moke_ssh::keys::{self as ssh, KeyAlgorithm, KeyError};
use std::{fs::File, path::Path};
use zeroize::{Zeroize, Zeroizing};

const LIMIT: usize = 256 * 1024;

pub(super) fn problem(error: KeyError) -> &'static str {
    match error {
        KeyError::WrongPassphrase => "wrongPassphrase",
        KeyError::PassphraseRequired => "passphraseRequired",
        KeyError::Invalid | KeyError::Empty => "invalidKey",
    }
}

fn summary(key: &RestoreKey) -> Value {
    json!({"id":key.id, "name":key.name, "algorithm":key.algorithm_label,
        "fingerprint":key.fingerprint, "publicKey":key.public_key})
}

/// Opens an ordinary file and nothing else. To open a pipe or a device can take forever.
pub(super) fn open_file(path: &Path) -> Option<File> {
    std::fs::metadata(path).ok()?.is_file().then_some(())?;
    let file = File::open(path).ok()?;
    file.metadata().ok()?.is_file().then_some(file)
}

fn read_file(path: &str) -> Result<Zeroizing<String>> {
    use std::io::Read;
    let mut text = Zeroizing::new(String::new());
    open_file(Path::new(path))
        .ok_or("keyFile")?
        .take((LIMIT + 1) as u64)
        .read_to_string(&mut text)
        .map_err(|_| "keyFile")?;
    Ok(text)
}

/// Take ownership before admission. Queuing, cancellation and a busy
/// generation worker must all drop the same wiping buffers.
pub struct KeyInput {
    options: Value,
    passphrase: Zeroizing<String>,
    pem: Zeroizing<String>,
}

impl KeyInput {
    pub fn from_command(
        options: Value,
        passphrase: Option<InputText>,
        pem: Option<InputText>,
    ) -> Self {
        Self {
            options,
            passphrase: passphrase.unwrap_or_default(),
            pem: pem.unwrap_or_default(),
        }
    }

    pub fn take(input: &mut Value) -> Result<Self> {
        let take = |field: &mut Value| match field.take() {
            Value::String(s) => Ok(Zeroizing::new(s)),
            Value::Null => Ok(Default::default()),
            _ => Err("invalidKey"),
        };
        let pass = take(&mut input["passphrase"]);
        let pem = take(&mut input["pem"]);
        Ok(Self::from_command(input.take(), Some(pass?), Some(pem?)))
    }
}

fn create(input: KeyInput) -> Result<RestoreKey> {
    let KeyInput {
        options: input,
        passphrase: mut pass,
        pem: private,
    } = input;
    let name = input["name"].as_str().unwrap_or_default().trim();
    if name.is_empty() || name.chars().any(char::is_control) {
        return Err("keyName");
    }
    let info = match input["method"].as_str() {
        Some("import" | "file") => {
            if private.len() > LIMIT {
                return Err("keySize");
            }
            ssh::inspect(&private, &pass, None).map_err(problem)?
        }
        Some(method @ ("ed25519" | "rsa4096")) if private.is_empty() => {
            let algo = if method == "rsa4096" {
                KeyAlgorithm::Rsa4096
            } else {
                KeyAlgorithm::Ed25519
            };
            ssh::generate(algo, &pass, name).map_err(|_| "generate")?
        }
        _ => return Err("invalidKey"),
    };
    Ok(RestoreKey {
        id: crate::new_id().map_err(|_| "write")?,
        name: name.to_owned(),
        public_key: ssh::with_comment_if_blank(&info.public_key, &info.comment, name),
        fingerprint: info.fingerprint,
        algorithm_label: info.algorithm_label,
        private_key_pem: info.private_key_pem,
        passphrase: if input["remember"] == true {
            std::mem::take(&mut *pass)
        } else {
            String::new()
        },
        created_at: now(),
    })
}

impl Catalog {
    pub(super) async fn stored_keys(
        &self,
        _guard: &MutexGuard<'_, u64>,
    ) -> Result<Vec<Stored<RestoreKey>>> {
        let (raw, _) = self.read(Block::Keys).await.map_err(|_| "keyRead")?;
        moke_domain::store::keys(raw.as_ref(), storage_id, invalid_id).map_err(|_| "keyRead")
    }
    pub async fn list_keys(&self) -> Result<Value> {
        let guard = self.writes.lock().await;
        let rows = self.stored_keys(&guard).await?;
        Ok(json!({"keys":rows.iter().map(|row| summary(&row.record)).collect::<Vec<_>>()}))
    }
    async fn selected_key(&self, guard: &MutexGuard<'_, u64>, args: &Value) -> Result<RestoreKey> {
        let id = args["id"].as_str().ok_or("invalid")?;
        let key = self
            .stored_keys(guard)
            .await?
            .into_iter()
            .find(|row| row.record.id == id)
            .ok_or("keyMissing")?
            .record;
        if args["fingerprint"] != key.fingerprint || args["name"] != key.name {
            return Err("keyChanged");
        }
        Ok(key)
    }

    pub async fn public_key(&self, args: &Value) -> Result<String> {
        let guard = self.writes.lock().await;
        let key = self.selected_key(&guard, args).await?;
        if key.public_key.is_empty() || key.public_key.chars().any(char::is_control) {
            return Err("invalidKey");
        }
        Ok(key.public_key)
    }

    async fn removal_preview(
        &self,
        guard: &MutexGuard<'_, u64>,
        args: &Value,
    ) -> Result<(String, Value)> {
        let id = self.selected_key(guard, args).await?.id;
        let (rows, _) = self.hosts(guard).await?;
        let profiles = rows
            .iter()
            .map(|r| route_host(&r.record))
            .collect::<Vec<_>>();
        // Include host identities and both routes, not just the labels or
        // count. Last connection times and unrelated hosts do not matter.
        let mut revision = Sha256::new();
        revision.update(json!(id).to_string());
        let users = moke_domain::key_user_indices(&id, &profiles)
            .map(|index| {
                let row = &rows[index];
                let h = &row.record;
                revision.update(json!([hop(row), h.label]).to_string());
                json!({"name":h.label,"user":h.username,"address":h.host,"port":h.port})
            })
            .collect::<Vec<_>>();
        let revision = format!("{:x}", revision.finalize());
        Ok((
            id,
            json!({"deleted":false,"users":users,"usersRevision":revision}),
        ))
    }

    pub async fn delete_key(&self, args: &Value, cancel: &AtomicBool) -> Result<Value> {
        let mut guard = self.writes.lock().await;
        let (id, preview) = self.removal_preview(&guard, args).await?;
        if args["confirm"] != true || args["usersRevision"] != preview["usersRevision"] {
            return Ok(preview);
        }
        match self
            .submit(&mut guard, StoreEdit::KeyRemove { id }, cancel)
            .await
        {
            Ok(()) => Ok(json!({"deleted":true,"users":[]})),
            // Another process changed the records before the disk lock.
            // Show a fresh preview without repeating the write.
            Err("conflict") => self
                .removal_preview(&guard, args)
                .await
                .map(|(_, preview)| preview),
            Err(code) => Err(code),
        }
    }

    /// With `reuse` a key that is there already, by whatever name, is returned instead.
    pub async fn save_key(&self, mut input: KeyInput, cancel: &AtomicBool) -> Result<Value> {
        if cancel.load(Ordering::Acquire) {
            return Err("cancelled");
        }
        if input.options["method"] == "file" {
            static FILES: Semaphore = Semaphore::const_new(READS);
            let path = input.options["path"].as_str().ok_or("keyFile")?.to_owned();
            let text = reading(&FILES, move || read_file(&path)).await;
            input.pem = text.map_err(|_| "keyFile")?;
            // Reading can take seconds. Do not take the slot for nothing.
            if cancel.load(Ordering::Acquire) {
                return Err("cancelled");
            }
        }
        let reuse = input.options["reuse"] == true;
        // Bound generation separately so it cannot block logins or disk operations.
        static SLOT: Semaphore = Semaphore::const_new(1);
        let permit = SLOT.try_acquire().map_err(|_| "busy")?;
        let record = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            create(input)
        })
        .await
        .map_err(|_| "invalidKey")??;
        let result = summary(&record);
        let mut entry = Stored {
            record,
            extra: Object::new(),
        };
        let bytes = encoded(&entry);
        entry.record.private_key_pem.zeroize();
        entry.record.passphrase.zeroize();
        let mut guard = self.writes.lock().await;
        let saved = self.stored_keys(&guard).await?;
        let same = |row: &&Stored<RestoreKey>| row.record.fingerprint == entry.record.fingerprint;
        if let Some(row) = saved.iter().find(same).filter(|_| reuse) {
            return Ok(summary(&row.record));
        }
        self.submit(
            &mut guard,
            StoreEdit::KeyPut {
                entry: bytes,
                editing: false,
                base: None,
            },
            cancel,
        )
        .await?;
        Ok(result)
    }
}

#[test]
fn android_key_round_trip_only_projects_public_fields() {
    let make = |mut args| create(KeyInput::take(&mut args)?);
    let key =
        make(json!({"method":"ed25519","name":"local","passphrase":"protect","remember":true}))
            .unwrap();
    let raw = encode(&[Stored {
        record: key.clone(),
        extra: Object::new(),
    }]);
    let saved = &moke_domain::store::keys(&raw, storage_id, invalid_id).unwrap()[0].record;
    assert!(saved == &key);
    let view = summary(saved);
    assert!(view.get("privateKeyPem").is_none() && view.get("passphrase").is_none());
    assert!(
        view["publicKey"]
            .as_str()
            .unwrap()
            .starts_with("ssh-ed25519 ")
    );
    let mut input = json!({"method":"import","name":"second","pem":saved.private_key_pem,"passphrase":"incorrect"});
    assert!(matches!(make(input.clone()), Err("wrongPassphrase")));
    input["passphrase"] = key.passphrase.into();
    let imported = make(input).unwrap();
    assert!(imported.passphrase.is_empty() && imported.fingerprint == saved.fingerprint);
}
