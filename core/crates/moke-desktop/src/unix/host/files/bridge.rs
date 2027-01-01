// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::{disk::grant::Grant, unix::host::Host};
use files::{Content, Key};
use panel::{Input, Native, NativeResult, Reply, Source};
use serde_json::{Value, json};
#[cfg(any(target_os = "macos", test))]
use std::os::unix::ffi::OsStrExt;
use std::{ffi::OsString, os::unix::ffi::OsStringExt};

fn name(value: &Value) -> Result<OsString> {
    if let Some(text) = value.as_str() {
        return Ok(text.into());
    }
    let bytes: Vec<u8> = serde_json::from_value(value.clone()).map_err(|_| "invalid")?;
    if bytes.contains(&0) {
        return Err("invalid");
    }
    Ok(OsString::from_vec(bytes))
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
        None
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

fn skip_notice<W: Wake>(shared: &Shared<W>, pane: u64, zh: bool) {
    let code = "files.skippedSources";
    shared.events.notify(
        pane,
        "files",
        json!({"kind":"notice","reason":{"code":code,"text":crate::message::text(code,zh)}}),
    );
}

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    pub(super) fn native_file_action(&mut self, job: Job) {
        let (pane, insert) = match &job.work {
            Task::Trash { pane, .. } => (*pane, false),
            Task::Native { pane, action, .. } => (*pane, matches!(action, Native::Insert(_))),
            _ => return,
        };
        let valid_input = !insert
            || self.current.view == pane
                && self
                    .input_target(self.current)
                    .is_ok_and(|p| !p.composing && p.stage == Stage::Ready);
        let Some(f) = self.files.as_mut() else { return };
        let valid = match &job.work {
            Task::Native {
                binding, action, ..
            } => {
                f.seen.get(&pane).is_some_and(|s| s.binding == *binding)
                    && (matches!(action, Native::Launch(_)) || f.showing == Some(pane))
            }
            Task::Trash { .. } => f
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
                        action: Native::SaveAs(_),
                        ..
                    } => Reply::Destination(Err("files.stale")),
                    Task::Native {
                        action: Native::ChooseSources,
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
                action: Native::Open(item),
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
                let _ = tx
                    .send(Work::Files(Box::new(Message::Checked(id, result))))
                    .await;
            });
        } else {
            request.publish(&self.shared.events);
        }
        f.native.insert(id, (pane, request, trash));
    }

    pub(in crate::unix::host) fn file_command(&mut self, c: Command) -> Result<CommandReply> {
        let f = self
            .files
            .as_mut()
            .filter(|f| !f.unavailable)
            .ok_or("unsupported")?;
        let pane = c.view;
        let action = c.args["action"].as_str().ok_or("invalid")?;
        match action {
            "visible" => {
                let shown = c.args["visible"].as_bool().ok_or("invalid")?;
                if shown && self.current.view != pane {
                    return Err("files.stale");
                }
                f.visible = shown;
            }
            "nativeReply" => {
                let id = c.args["request"].as_u64().ok_or("invalid")?;
                let (_, pending, _) = f.native.get(&id).ok_or("files.stale")?;
                let reply = pending.decode(c.args)?;
                let (_, pending, _) = f.native.remove(&id).ok_or("files.stale")?;
                let remote = f.provider.ready.lock().unwrap().contains_key(&pane);
                match reply {
                    NativeResult::Reply(reply) => pending.complete(reply)?,
                    NativeResult::Sources(paths) => {
                        let shared = self.shared.clone();
                        let zh = f.zh;
                        tokio::task::spawn_blocking(move || {
                            let _ =
                                pending.complete(Reply::Sources(sources(paths, remote, || {
                                    skip_notice(&shared, pane, zh)
                                })));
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
                return f.file_close_command(&c, action);
            }
            "retryStorage" => self.desktop.files.command(
                f.queue.run,
                moke_kernel::files::queue::Command::RetryStorage,
            ),
            "clearRecords" => {
                let shared = self.shared.clone();
                let queue = f.queue.clone();
                let files = f.provider.registry.clone();
                let app = f.app.clone();
                tokio::spawn(async move {
                    if let Some(snapshot) = files.snapshot(queue.run) {
                        for (id, kind) in snapshot.leftovers {
                            if kind == moke_kernel::files::queue::Leftover::Owned {
                                queue.discard(id).await;
                            }
                        }
                        files.clear_records(queue.run);
                        if let Some(after) = files.snapshot(queue.run) {
                            for row in snapshot.rows {
                                if !after.rows.iter().any(|r| r.id == row.id) {
                                    app.downloads.release(&row);
                                }
                            }
                        }
                        shared.events.finish(c.id, Ok(()));
                    } else {
                        shared.events.finish(c.id, Err("files.stale"))
                    }
                });
                return Ok(CommandReply::Later);
            }
            "drop" => {
                if f.showing != Some(pane) {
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
                let remote = f.provider.ready.lock().unwrap().contains_key(&pane);
                let panel = f.panel.clone();
                let zh = f.zh;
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
                    shared.events.finish(c.id, result);
                });
                return Ok(CommandReply::Later);
            }
            _ => {
                let ending = action == "interaction" && c.args["active"] == false;
                if !ending && !matches!(action, "answer" | "stop") && f.showing != Some(pane) {
                    return Err("files.stale");
                }
                f.panel.submit(Input::Command {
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

impl<W: Wake + Send + Sync + 'static> Host<W> {
    /// Text and image bytes remain in Rust until retrieved. A stored image
    /// or a launch token instead identifies a private read-only path.
    pub fn file_content(&self, view: u64, id: u64) -> Option<Content> {
        self.shared.files.get()?.app.content(view, id)
    }
    pub fn file_copy(&self, view: u64, token: u64) -> Option<PathBuf> {
        self.shared.files.get()?.copies.path(view, token)
    }
    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn file_bytes(&self, view: u64, id: u64, copy: bool) -> Option<(Arc<[u8]>, bool)> {
        let path = |token| {
            Some((
                Arc::from(self.file_copy(view, token)?.as_os_str().as_bytes()),
                true,
            ))
        };
        if copy {
            return path(id);
        }
        match self.file_content(view, id)? {
            Content::Text { bytes, .. } | Content::Image(bytes) => Some((bytes, false)),
            Content::Info => None,
            Content::Stored(token) => path(token),
        }
    }
}
