// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! One desktop backup session per storage binding. The shell owns the
//! dialogs and the HTTP client. Only the kernel opens the encrypted bundle.
use crate::{
    network::Networks,
    preferences::backup::Change,
    remote::{Catalog, CommandSecrets, Result},
};
use moke_domain::store::{BACKUP_DIRECTORY, RestoreOptions};
use moke_kernel::{
    platform::HostAnswer,
    store::{
        BackupCommand as Cmd, ReadState, StoreBytes, StoreResult, StoreStatus, SyncCall, SyncReply,
    },
};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};
use zeroize::{Zeroize, Zeroizing};
mod date;
mod device;
mod http;
mod presentation;
pub use http::Http;
use presentation::Text;
const LIMIT: usize = 32 * 1024 * 1024;
pub(crate) const KEYS: [&str; 5] = ["hosts", "keys", "networks", "fingerprints", "settings"];
fn number() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Settings {
    url: String,
    username: String,
    directory: String,
    password: String,
    #[serde(default)]
    sync_password: String,
    #[serde(default)]
    last_backup_millis: i64,
}
impl Drop for Settings {
    fn drop(&mut self) {
        self.password.zeroize();
        self.sync_password.zeroize();
    }
}
impl Settings {
    fn parse(data: &StoreBytes) -> Option<Self> {
        serde_json::from_slice(data.as_ref()).ok()
    }
}

#[derive(Default)]
pub struct Backups {
    pub http: Http,
    state: tokio::sync::Mutex<State>,
}
#[derive(Default)]
struct State {
    active: Option<Document>,
    items: Vec<Value>,
}
struct Document {
    token: u64,
    bytes: StoreBytes,
    export: bool,
    remote: Option<Value>,
    file: Option<u64>,
    preview: Option<u64>,
    networks: bool,
}
impl Document {
    fn new(bytes: StoreBytes, export: bool, remote: Option<Value>) -> Self {
        Self {
            token: number(),
            bytes,
            export,
            remote,
            file: None,
            preview: None,
            networks: false,
        }
    }
}

impl crate::control::Desktop {
    pub(crate) fn install_backups(
        &self,
        service: Arc<Backups>,
        prefs: impl Fn(Change) -> Result<SyncReply> + Send + Sync + 'static,
        notify: impl Fn(&'static str, Value) + Send + Sync + 'static,
    ) {
        let prefs = Arc::new(prefs);
        let notify = Arc::new(notify);
        self.control.sync_host(move |call| {
            let prefs = prefs.clone();
            let service = service.clone();
            let notify = notify.clone();
            async move {
                let reply = match call {
                    SyncCall::Dav { config, op } => {
                        service.http.exchange(config, op, &*notify).await
                    }
                    SyncCall::DeviceInfo => device::info(),
                    // The desktop's eviction fence is released in the kernel.
                    // NetCall::Evicted has already notified all open windows.
                    SyncCall::NetworkRemovalsFinished { .. } => SyncReply::Done,
                    other => {
                        let change = match other {
                            SyncCall::PrefsExport => Change::Export,
                            SyncCall::PrefsImport {
                                expected, values, ..
                            } => Change::Import { expected, values },
                            _ => unreachable!(),
                        };
                        let Ok(Ok(reply)) =
                            tokio::task::spawn_blocking(move || prefs(change)).await
                        else {
                            return HostAnswer::Failed;
                        };
                        reply
                    }
                };
                HostAnswer::Sync { reply }
            }
        });
    }

    #[cfg(windows)]
    pub fn windows_backups(
        &self,
        service: Arc<Backups>,
        home: Option<std::path::PathBuf>,
        notify: impl Fn(&'static str, Value) + Send + Sync + 'static,
    ) {
        use crate::windows::storage::Storage;
        self.install_backups(
            service,
            move |change| {
                match &home {
                    Some(home) => Storage::open_profile(home),
                    None => Storage::open(),
                }
                .map_err(|_| "read")?
                .backup(change)
            },
            notify,
        );
    }
}

pub struct Command {
    pub id: u64,
    pub args: Value,
    pub secrets: CommandSecrets,
    pub cancel: Arc<AtomicBool>,
}
struct Run<'a> {
    catalog: &'a Catalog,
    cancel: &'a Arc<AtomicBool>,
    text: Text,
}
impl Run<'_> {
    async fn request(&self, cmd: Cmd) -> Result<StoreResult> {
        let r = self.catalog.backup(cmd, self.cancel).await?;
        if r.status == StoreStatus::Cancelled {
            return Err("cancelled");
        }
        Ok(r)
    }

    async fn status(&self) -> Result<Value> {
        let b = self.catalog.backup_settings().await.ok_or("UNAVAILABLE")?;
        let mut data = json!({"connected":false,"hasPassword":false,"hasPassphrase":false,"unreadable":false,"damaged":false,
            "url":"","username":"","directory":BACKUP_DIRECTORY,"lastBackupMillis":0,"lastBackup":"","labels":self.text.labels(),"message":""});
        if b.state == ReadState::Missing {
            return Ok(data);
        }
        if b.state == ReadState::Values
            && let Some(cfg) = b.bytes.as_ref().and_then(Settings::parse)
        {
            data["connected"] = true.into();
            data["url"] = json!(cfg.url);
            data["username"] = json!(cfg.username);
            data["directory"] = json!(cfg.directory);
            data["hasPassword"] = (!cfg.password.is_empty()).into();
            data["hasPassphrase"] = (!cfg.sync_password.is_empty()).into();
            data["lastBackup"] = date::short(cfg.last_backup_millis).into();
            data["lastBackupMillis"] = cfg.last_backup_millis.into();
        } else {
            data["unreadable"] = true.into();
            data["damaged"] = (b.state == ReadState::Unreadable).into();
            data["message"] = self.text.error("CONFIG_READ", 0)["message"].take();
        }
        Ok(data)
    }
}
fn read_file(path: &Path, stop: &AtomicBool) -> Result<StoreBytes> {
    use std::io::Read;
    // A picker may return the link itself. Resolve only for reading, then
    // use the same regular-file checks on the target, including at open.
    let target;
    let path = if path.is_symlink() {
        target = path.canonicalize().map_err(|_| "READ")?;
        target.as_path()
    } else {
        path
    };
    let mut file = crate::disk::grant::open_backup(path).map_err(|_| "READ")?;
    let size = file.metadata().map_err(|_| "READ")?.len();
    if size > LIMIT as u64 {
        return Err("TOO_LARGE");
    }
    let mut bytes = Zeroizing::new(vec![0; size as usize]);
    for chunk in bytes.chunks_mut(64 * 1024) {
        if stop.load(Ordering::Acquire) {
            return Err("cancelled");
        }
        file.read_exact(chunk).map_err(|_| "READ")?;
    }
    if file.read(&mut [0]).map_err(|_| "READ")? != 0 {
        return Err(if size == LIMIT as u64 {
            "TOO_LARGE"
        } else {
            "READ"
        });
    }
    Ok(std::mem::take(&mut *bytes).into())
}

// A system provider can suspend open or read. Cancellation releases the
// command slot immediately. Only the file and its wiping buffer can remain.
async fn selected_file(
    stop: &Arc<AtomicBool>,
    read: impl FnOnce(&AtomicBool) -> Result<StoreBytes> + Send + 'static,
) -> Result<StoreBytes> {
    let worker = stop.clone();
    let mut task = tokio::task::spawn_blocking(move || read(&worker));
    loop {
        tokio::select! {
            done=&mut task=>return done.map_err(|_|"READ")?,
            _=tokio::time::sleep(std::time::Duration::from_millis(40))=>{
                if stop.load(Ordering::Acquire){task.abort();return Err("cancelled");}
            }
        }
    }
}
fn decode(r: &StoreResult) -> Result<Value> {
    serde_json::from_slice(r.value.as_ref().ok_or("STORAGE")?.as_ref()).map_err(|_| "STORAGE")
}
fn success(r: &StoreResult) -> bool {
    matches!(r.status, StoreStatus::Saved | StoreStatus::Unchanged)
}

impl Backups {
    pub async fn run(
        &self,
        catalog: Arc<Catalog>,
        networks: Arc<Networks>,
        cmd: Command,
        setup: impl FnOnce() -> std::io::Result<crate::network::Options> + Send + 'static,
        refresh: impl Fn(Value),
    ) -> Result<Option<Value>> {
        let run = Run {
            catalog: &catalog,
            cancel: &cmd.cancel,
            text: Text(cmd.args["zh"] == true),
        };
        let action = cmd.args["action"].as_str().ok_or("invalid")?;
        let Ok(mut state) = self.state.try_lock() else {
            return Ok(Some(run.text.error("UNAVAILABLE", 0)));
        };
        if cmd.cancel.load(Ordering::Acquire) {
            return Err("cancelled");
        }
        let restoring = action == "apply" && cmd.args["confirmed"] == true;
        if restoring {
            refresh(json!({"command":cmd.id,"phase":"before"}));
        }
        let result = state
            .execute(&run, action, &cmd.args, cmd.secrets, &networks, setup)
            .await;
        if restoring {
            refresh(json!({"command":cmd.id,"phase":"after"}));
        }
        match result {
            Ok(v) => Ok(Some(v)),
            Err(code @ ("cancelled" | "closed" | "invalid")) => Err(code),
            Err(code) => Ok(Some(run.text.error(code, 0))),
        }
    }
}

impl State {
    async fn execute(
        &mut self,
        run: &Run<'_>,
        action: &str,
        args: &Value,
        secrets: CommandSecrets,
        networks: &Networks,
        setup: impl FnOnce() -> std::io::Result<crate::network::Options> + Send + 'static,
    ) -> Result<Value> {
        let string = |key: &str| args[key].as_str().ok_or("invalid");
        let path = || {
            string("path")
                .map(Path::new)
                .ok()
                .filter(|p| p.is_absolute())
                .map(Path::to_owned)
                .ok_or("invalid")
        };
        let token = || args["token"].as_u64().filter(|n| *n != 0).ok_or("invalid");
        let secret = secrets.passphrase.as_deref().map(String::as_str);
        if matches!(action, "configure" | "export") && secret.is_some_and(|s| s.chars().count() < 8)
        {
            return Err("SHORT");
        }
        if matches!(action, "apply" | "clear" | "delete") && args["confirmed"] != true {
            return Err("invalid");
        }
        if self.active.is_some()
            && matches!(
                action,
                "open" | "download" | "export" | "configure" | "clear"
            )
        {
            return Err("UNAVAILABLE");
        }
        let command = match action {
            "status" => return run.status().await,
            "configure" => {
                #[derive(serde::Serialize)]
                #[serde(rename_all = "camelCase")]
                struct Draft<'a> {
                    url: &'a str,
                    username: &'a str,
                    password: &'a str,
                    directory: &'a str,
                    sync_password: &'a str,
                }
                let draft = Draft {
                    url: string("url")?.trim(),
                    username: string("username")?.trim(),
                    password: secrets.password.as_deref().ok_or("invalid")?,
                    directory: string("directory")?.trim(),
                    sync_password: secret.unwrap_or_default(),
                };
                if draft.url.is_empty() || draft.username.is_empty() || draft.password.is_empty() {
                    return Err("REQUIRED");
                }
                let mut bytes = Zeroizing::new(Vec::with_capacity(
                    128 + 6
                        * (draft.url.len()
                            + draft.username.len()
                            + draft.password.len()
                            + draft.directory.len()
                            + draft.sync_password.len()),
                ));
                serde_json::to_writer(&mut *bytes, &draft).map_err(|_| "invalid")?;
                Cmd::Configure {
                    settings: std::mem::take(&mut *bytes).into(),
                    reuse_password: secret.is_none(),
                }
            }
            "clear" => Cmd::Clear,
            "list" => Cmd::List,
            "upload" => Cmd::Upload,
            "export" => Cmd::Export {
                password: secret.map(|p| p.as_bytes().to_vec().into()),
            },
            "save" => {
                let token = token()?;
                let doc = self
                    .active
                    .as_ref()
                    .filter(|d| d.token == token && d.export)
                    .ok_or("STALE")?;
                let out = path()?;
                let data = doc.bytes.clone();
                let replace = args["replace"] == true;
                tokio::task::spawn_blocking(move || {
                    crate::disk::grant::save_backup(&out, data.as_ref(), replace)
                })
                .await
                .map_err(|_| "SAVE")?
                .map_err(|_| "SAVE")?;
                return Ok(json!({}));
            }
            "open" => {
                let path = path()?;
                let data = selected_file(run.cancel, move |stop| read_file(&path, stop)).await?;
                return self.open(run, Document::new(data, false, None), None).await;
            }
            "unlock" => {
                let token = token()?;
                let pass = secret.ok_or("invalid")?;
                let doc = self
                    .active
                    .take_if(|d| d.token == token && !d.export && d.file.is_none())
                    .ok_or("STALE")?;
                return self.open(run, doc, Some(pass)).await;
            }
            "download" | "delete" => {
                let item = &args["item"];
                let name = item["name"].as_str().ok_or("invalid")?.to_owned();
                let etag = item["etag"].as_str().map(String::from);
                if action == "download" {
                    if !self.items.contains(item) {
                        return Err("STALE");
                    }
                    Cmd::Download { name, etag }
                } else {
                    if self.active.as_ref().and_then(|d| d.remote.as_ref()) != Some(item) {
                        return Err("STALE");
                    }
                    self.items.clear();
                    self.active.as_mut().unwrap().remote = None;
                    Cmd::Delete { name, etag }
                }
            }
            "close" => {
                let token = token()?;
                let Some(doc) = self.active.as_ref().filter(|d| d.token == token) else {
                    return Ok(json!({}));
                };
                if let Some(file) = doc.file {
                    let result = run.request(Cmd::Close { file }).await?;
                    if !success(&result) {
                        return Ok(run.text.failure(&result, action));
                    }
                }
                self.active = None;
                return Ok(json!({}));
            }
            "preview" => return self.preview(run, args).await,
            "apply" => {
                let doc = self
                    .active
                    .as_mut()
                    .filter(|d| d.preview.is_some() && d.preview == args["preview"].as_u64())
                    .ok_or("STALE")?;
                // Install retirement barriers before a restore that can revoke
                // a live network. No network connection is needed to restore.
                if doc.networks {
                    networks.ensure(setup).await.map_err(|_| "UNAVAILABLE")?;
                }
                Cmd::Apply {
                    preview: doc.preview.take().unwrap(),
                }
            }
            _ => return Err("invalid"),
        };
        drop(secrets);
        let r = run.request(command).await?;
        if action == "apply"
            && let Ok(data) = decode(&r)
            && data["steps"].is_object()
        {
            let names = if data["needsLogin"].as_array().is_some_and(|a| !a.is_empty()) {
                run.catalog.network_list().await.unwrap_or_default()
            } else {
                Value::Null
            };
            return Ok(run.text.result(&data, &names));
        }
        if action == "download" && (success(&r) || r.status == StoreStatus::Conflict) {
            let mut row = args["item"].clone();
            if r.status == StoreStatus::Conflict {
                row["etag"] = Value::Null;
            }
            let doc = Document::new(r.value.ok_or("READ")?, false, Some(row));
            return self.open(run, doc, None).await;
        }
        if !success(&r) {
            let mut error = run.text.failure(&r, action);
            if action == "delete"
                && let Ok(data) = decode(&r)
                && data["current"].is_object()
            {
                error = run.text.error("CHANGED", 0);
                error["current"] = presentation::item(&data["current"]);
            }
            return Ok(error);
        }
        match action {
            "export" => {
                let doc = Document::new(r.value.ok_or("STORAGE")?, true, None);
                let result = json!({"name":r.backup_name.ok_or("STORAGE")?,"token":doc.token});
                self.active = Some(doc);
                Ok(result)
            }
            "list" => {
                self.items = presentation::items(&decode(&r)?)?;
                Ok(json!({"items":self.items}))
            }
            "upload" => decode(&r),
            "clear" | "configure" => {
                self.items.clear();
                Ok(json!({}))
            }
            "apply" => Err("STORAGE"),
            _ => Ok(json!({})),
        }
    }

    async fn open(
        &mut self,
        run: &Run<'_>,
        mut doc: Document,
        pass: Option<&str>,
    ) -> Result<Value> {
        let r = run
            .request(Cmd::Open {
                bytes: doc.bytes.clone(),
                password: pass.map(|s| s.as_bytes().to_vec().into()),
            })
            .await?;
        let mut result = if success(&r) {
            let data = decode(&r)?;
            doc.file = Some(data["file"].as_u64().ok_or("STORAGE")?);
            doc.bytes = Vec::new().into();
            presentation::details(&data)
        } else {
            let e = run.text.failure(&r, "open");
            if pass.is_none() && e["error"] == "WRONG_PASSWORD" {
                run.text.error("PASSWORD_REQUIRED", 0)
            } else {
                e
            }
        };
        result["token"] = doc.token.into();
        if let Some(item) = &doc.remote {
            run.text.deletion(&mut result, item);
        }
        self.active = Some(doc);
        Ok(result)
    }
    async fn preview(&mut self, run: &Run<'_>, args: &Value) -> Result<Value> {
        let file = args["file"].as_u64().ok_or("invalid")?;
        let doc = self
            .active
            .as_mut()
            .filter(|d| d.file == Some(file))
            .ok_or("STALE")?;
        doc.preview = None;
        let mut selected = [false; 5];
        for v in args["categories"].as_array().ok_or("invalid")? {
            let i = KEYS.iter().position(|k| v == *k).ok_or("invalid")?;
            selected[i] = true;
        }
        let mut added = [false; 2];
        let data = loop {
            let [hosts, keys, networks, fingerprints, settings] = selected;
            let options = RestoreOptions {
                hosts,
                keys,
                networks,
                fingerprints,
                replace: args["replace"] == true,
                default_device_name: device::default_name(),
            };
            let r = run
                .request(Cmd::Preview {
                    file,
                    options,
                    settings,
                })
                .await?;
            if !success(&r) {
                return Ok(run.text.failure(&r, "preview"));
            }
            let data = decode(&r)?;
            if args["auto"] == true && hosts && added == [false; 2] {
                added = [
                    !keys && data["keysRequired"] == true,
                    !networks && data["networksRequired"] == true,
                ];
                if added[0] || added[1] {
                    selected[1] |= added[0];
                    selected[2] |= added[1];
                    continue;
                }
            }
            break data;
        };
        let mut out = run.text.preview(&data, selected, added);
        out["modeHint"] = run.text.mode(args["replace"] == true).into();
        // An added tailnet also needs to clear any identity left by an older installation.
        doc.networks = ["ended", "added"].iter().any(|k| {
            data["networks"][*k]
                .as_array()
                .is_some_and(|v| !v.is_empty())
        });
        if out["canApply"] == true {
            doc.preview = data["preview"].as_u64();
        }
        Ok(out)
    }
}

#[test]
fn backup_on_removable_volume() {
    let root = std::env::var_os("MOKE_BACKUP_VOLUME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let dir = root.join(crate::new_id().unwrap());
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("portable.mokesync");
    let peer = dir.join("ordinary");
    std::fs::write(&peer, b"ordinary").unwrap();
    let save = |bytes: &[u8], replace| crate::disk::grant::save_backup(&path, bytes, replace);
    save(b"first", false).unwrap();
    assert!(save(b"second", false).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"first");
    save(b"second", true).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"second");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let permissions = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(permissions(&path), permissions(&peer));
    }
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn cancelling_a_selected_backup_does_not_wait_for_the_provider() {
    let (entered, inside) = tokio::sync::oneshot::channel();
    let (release, wait) = std::sync::mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let task = tokio::spawn({
        let stop = stop.clone();
        async move {
            selected_file(&stop, move |cancel| {
                entered.send(()).unwrap();
                let _ = wait.recv_timeout(std::time::Duration::from_secs(5));
                assert!(cancel.load(Ordering::Acquire));
                Ok(vec![1].into())
            })
            .await
        }
    });
    inside.await.unwrap();
    stop.store(true, Ordering::Release);
    let result = tokio::time::timeout(std::time::Duration::from_secs(2), task).await;
    let _ = release.send(());
    assert_eq!(result.unwrap().unwrap().err(), Some("cancelled"));
}
