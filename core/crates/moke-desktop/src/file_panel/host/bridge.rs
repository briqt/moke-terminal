// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::disk::grant::Grant;
use files::Key;
use moke_kernel::files::queue::{Discarded, Leftover};
use panel::{Input, Native, NativeResult, Reply, Source};
use serde_json::{Value, json};

fn name(value: &Value) -> Result<std::ffi::OsString> {
    let name: panel::command::Name =
        serde_json::from_value(value.clone()).map_err(|_| "invalid")?;
    let key = name.key();
    if key.as_encoded_bytes().contains(&0) {
        return Err("invalid");
    }
    Ok(key.to_os_string())
}

fn source(path: PathBuf, remote: bool) -> Result<Source> {
    let meta = path
        .symlink_metadata()
        .map_err(|e| disk::Error::from(e).message(Context::Read))?;
    let directory = meta.is_dir();
    if !directory && !meta.is_file() {
        return Err("files.unsupportedItem");
    }
    let grant = if directory {
        if remote {
            Some(
                disk::grant::Folder::capture(&path)
                    .and_then(|g| g.encode())
                    .map_err(|e| e.message(Context::Read))?,
            )
        } else {
            None
        }
    } else {
        let file = Grant::capture(&path, false).map_err(|e| e.message(Context::Read))?;
        file.open(true, false)
            .map_err(|e| e.message(Context::Read))?;
        if remote {
            Some(file.encode().map_err(|e| e.message(Context::Read))?)
        } else {
            None
        }
    };
    Ok(Source {
        path,
        grant,
        directory,
    })
}
fn sources(paths: Vec<PathBuf>, remote: bool, skipped: impl FnOnce()) -> Result<Vec<Source>> {
    if paths.iter().any(|p| !p.is_absolute()) {
        return Err("invalid");
    }
    let mut files = Vec::new();
    let mut error = None;
    for path in paths {
        match source(path, remote) {
            Ok(file) => files.push(file),
            Err(code) => error = Some(code),
        }
    }
    if let Some(code) = error {
        if files.is_empty() {
            return Err(code);
        }
        skipped();
    }
    Ok(files)
}

fn skip_notice<S: Sink>(shared: &Arc<S>, pane: u64, zh: bool) {
    let code = "files.skippedSources";
    shared.events().notify(
        pane,
        "files",
        json!({"kind":"notice","reason":{"code":code,"text":crate::message::text(code,zh)}}),
    );
}

impl<S: Sink> Bridge<S> {
    pub(super) fn native_file_action(&mut self, job: Job, can_insert: &impl Fn(u64) -> bool) {
        let (pane, insert) = match &job.work {
            Task::Trash { pane, .. } => (*pane, false),
            Task::Native { pane, action, .. } => (*pane, matches!(action, Native::Insert(_))),
            _ => return,
        };
        let valid_input = !insert || self.current == Some(pane) && can_insert(pane);
        let valid = match &job.work {
            Task::Native {
                binding, action, ..
            } => {
                self.seen.get(&pane).is_some_and(|s| s.binding == *binding)
                    && (matches!(action, Native::Launch(..)) || self.showing == Some(pane))
            }
            Task::Trash { .. } => self
                .seen
                .get(&pane)
                .is_some_and(|s| matches!(s.binding, Binding::Local(_))),
            _ => false,
        };
        if !valid || !valid_input {
            if let Some(receipt) = job.receipt {
                let reply = match job.work {
                    Task::Trash { .. } => Reply::Trash(panel::Trash::Cancelled),
                    Task::Native {
                        action: Native::SaveAs(_) | Native::ChooseDirectory,
                        ..
                    } => Reply::Destination(Err("files.stale")),
                    Task::Native {
                        action: Native::ChooseSources | Native::ChooseFolders,
                        ..
                    } => Reply::Sources(Err("files.stale")),
                    _ => Reply::Native(Err(if insert {
                        "files.inputUnavailable"
                    } else {
                        "files.stale"
                    })),
                };
                let _ = receipt.reply(reply);
            }
            return;
        }
        let trash = matches!(job.work, Task::Trash { .. });
        let check = match &job.work {
            Task::Native {
                action: Native::Open(item, _),
                ..
            } => Some(item.clone()),
            _ => None,
        };
        let Ok(mut request) = job.native() else {
            return;
        };
        let id = request.id();
        if let Some(item) = check {
            let tx = self.tx.clone();
            tokio::spawn(async move {
                let mut check = disk::Disk::default().start(disk::Operation::Check(item));
                let result = match check.next().await {
                    Some(disk::Update::Finished { result, .. }) => result,
                    _ => Err(disk::Error::Cancelled),
                };
                let _ = tx.send(Message(Event::Checked(id, result))).await;
            });
        } else {
            request.publish(self.shared.events());
        }
        self.native.insert(id, (pane, request, trash));
    }

    pub fn command(
        &mut self,
        id: u64,
        view: u64,
        args: Value,
        cancel: Arc<AtomicBool>,
    ) -> Result<CommandReply> {
        if self.unavailable {
            return Err("unsupported");
        }
        let c = Command {
            id,
            view,
            args,
            cancel,
        };
        let pane = c.view;
        let action = c.args["action"].as_str().ok_or("invalid")?;
        match action {
            "visible" => {
                let shown = c.args["visible"].as_bool().ok_or("invalid")?;
                if shown && self.current != Some(pane) {
                    return Err("files.stale");
                }
                self.visible = shown;
            }
            "nativeReply" => {
                let id = c.args["request"].as_u64().ok_or("invalid")?;
                let (_, pending, _) = self.native.get(&id).ok_or("files.stale")?;
                let reply = pending.decode(c.args)?;
                let (_, pending, _) = self.native.remove(&id).ok_or("files.stale")?;
                let remote = self.provider.ready.lock().unwrap().contains_key(&pane);
                match reply {
                    NativeResult::Reply(reply) => pending.complete(reply)?,
                    NativeResult::Sources(paths) => {
                        let shared = self.shared.clone();
                        let zh = self.zh;
                        tokio::task::spawn_blocking(move || {
                            let _ =
                                pending.complete(Reply::Sources(sources(paths, remote, || {
                                    skip_notice(&shared, pane, zh)
                                })));
                        });
                    }
                    NativeResult::Parent(path) => {
                        tokio::task::spawn_blocking(move || {
                            let dir = disk::grant::Folder::capture(&path)
                                .and_then(|g| g.encode())
                                .map_err(|e| e.message(Context::Download));
                            let _ = pending.complete(Reply::Destination(dir));
                        });
                    }
                    NativeResult::Destination(path) => {
                        tokio::task::spawn_blocking(move || {
                            let grant = Grant::capture(&path, true)
                                .and_then(|g| g.encode())
                                .map_err(|e| e.message(Context::Download));
                            let _ = pending.complete(Reply::Destination(grant));
                        });
                    }
                }
            }
            "prepareClose" | "confirmClose" | "closeState" | "reopen" => {
                return self.file_close_command(&c, action);
            }
            "retryStorage" => self.provider.registry.command(
                self.queue.run,
                moke_kernel::files::queue::Command::RetryStorage,
            ),
            "clearRecords" => {
                let inactive = self.app.jobs.lock().unwrap().clearable_folders();
                let records = self.records.clone();
                let shared = self.shared.clone();
                let queue = self.queue.clone();
                let files = self.provider.registry.clone();
                let (app, provider) = (self.app.clone(), self.provider.clone());
                tokio::spawn(async move {
                    // What ended only just now still lets go of its file.
                    let mut changes = files.changes();
                    let quiet = changes.wait_for(|_| {
                        files.transfer_status(queue.run).is_none_or(|s| {
                            let rows = &s.snapshot.rows;
                            !rows
                                .iter()
                                .any(|r| !r.active() && s.draining.contains(&r.id))
                        })
                    });
                    let _ = tokio::time::timeout(Duration::from_secs(5), quiet).await;
                    if let Some(snapshot) = files.snapshot(queue.run) {
                        let mut kept = vec![];
                        for row in &snapshot.rows {
                            let stays = match snapshot.leftovers.get(&row.id) {
                                Some(Leftover::Owned) => matches!(
                                    queue.discard(row.id.clone()).await,
                                    Discarded::Kept | Discarded::Failed
                                ),
                                other => other.is_some(),
                            };
                            if stays {
                                kept.push(row.uri.as_str());
                            }
                        }
                        files.clear_records(queue.run);
                        for id in inactive {
                            super::trees::forget(&app, &provider, &records, id).await;
                        }
                        provider.kept(kept.into_iter());
                        if let Some(after) = files.snapshot(queue.run) {
                            for row in snapshot.rows {
                                if !after.rows.iter().any(|r| r.id == row.id) {
                                    app.downloads.release(&row);
                                }
                            }
                        }
                        shared.events().finish(c.id, Ok(()));
                    } else {
                        shared.events().finish(c.id, Err("files.stale"))
                    }
                });
                return Ok(CommandReply::Later);
            }
            "drop" => {
                if self.showing != Some(pane) {
                    return Err("files.stale");
                }
                let scope = Scope {
                    pane,
                    revision: c.args["revision"].as_u64().ok_or("invalid")?,
                };
                let into = c
                    .args
                    .get("into")
                    .filter(|v| !v.is_null())
                    .map(name)
                    .transpose()?
                    .map(Key::from);
                let remote = self.provider.ready.lock().unwrap().contains_key(&pane);
                let panel = self.panel.clone();
                let zh = self.zh;
                let shared = self.shared.clone();
                tokio::task::spawn_blocking(move || {
                    let result = (|| {
                        let paths = c.args["paths"]
                            .as_array()
                            .filter(|paths| !paths.is_empty())
                            .ok_or("invalid")?
                            .iter()
                            .map(|v| name(v).map(PathBuf::from))
                            .collect::<Result<Vec<_>>>()?;
                        let sources = sources(paths, remote, || skip_notice(&shared, pane, zh))?;
                        if c.cancel.load(Ordering::Acquire) {
                            return Err("cancelled");
                        }
                        panel.submit(Input::Drop {
                            scope,
                            into,
                            sources,
                        })
                    })();
                    let _ = panel.submit(Input::Command {
                        id: 0,
                        view: pane,
                        args: json!({"op":"files","action":"interaction","reason":"drag",
                            "active":false,"view":pane,"revision":scope.revision}),
                    });
                    shared.events().finish(c.id, result);
                });
                return Ok(CommandReply::Later);
            }
            _ => {
                let ending = action == "interaction" && c.args["active"] == false;
                if !ending && !matches!(action, "answer" | "stop") && self.showing != Some(pane) {
                    return Err("files.stale");
                }
                self.panel.submit(Input::Command {
                    id: c.id,
                    view: pane,
                    args: c.args,
                })?;
                return Ok(CommandReply::Later);
            }
        }
        Ok(CommandReply::Now(None))
    }
}
