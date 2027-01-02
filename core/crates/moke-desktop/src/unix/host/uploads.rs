// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! A view keeps the cleanup ledger across reconnects to the same target.
//! Its session, however, authorizes only one attempt and one input location.
use super::content::Attachment;
use super::*;
use crate::{
    remote::upload::{local_batch, Goal, Report, Uploads},
    unix::images,
};
use moke_domain::{EffectiveTarget, same_connection_target};

pub(super) struct Slot {
    pub target: EffectiveTarget,
    pub uploads: Uploads,
}

impl Pane {
    async fn goal(&self) -> Result<Goal> {
        let (login, _) = self.remote.as_ref().ok_or("stale")?;
        if login.host.local_ssh() {
            return Err("paste.localSsh");
        }
        if login.host.target.host.telnet {
            return Err("paste.telnet");
        }
        if !self.session.takes_files().await {
            return Err("paste.windowsServer");
        }
        let place = if self.composing {
            None
        } else {
            self.session.place().await
        };
        Ok(Goal {
            session: self.session.clone(),
            user: login.host.target.host.endpoint.username.clone(),
            place,
        })
    }
}

impl<W: Wake + Send + Sync + 'static> Host<W> {
    pub fn composing(&self, focus: Focus, on: bool) -> i32 {
        self.post(Work::Composing(focus, on))
    }
}

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    pub(super) fn check_upload_target(&mut self, pane: &Pane) {
        if let Some(slot) = self.uploads.get(&pane.view)
            && pane
                .remote
                .as_ref()
                .is_none_or(|(login, _)| !same_connection_target(&slot.target, &login.host.target))
            && let Some(slot) = self.uploads.remove(&pane.view)
        {
            slot.uploads.stop();
        }
    }

    pub(super) async fn offer_upload(&mut self, f: Focus, item: Attachment) -> Result<()> {
        let pane = self.input_target(f)?;
        let goal = pane.goal().await?;
        self.input_target(f)?;
        let view = f.view;
        let (login, _) = pane.remote.as_ref().ok_or("stale")?;
        let target = login.host.target.clone();
        let shared = Arc::downgrade(self.shared);
        let desktop = self.desktop;
        let zh = self.locale.starts_with("zh");
        let slot = self.uploads.entry(view).or_insert_with(|| {
            let destination = crate::remote::upload::destination(&target.host.endpoint);
            let uploads = Uploads::for_target(
                desktop,
                &desktop.catalog,
                &target,
                Arc::new(move |report| {
                    let Some(shared) = shared.upgrade() else {
                        return;
                    };
                    match report {
                        Report::State(mut state) => {
                            describe(&mut state, &destination, zh);
                            shared.events.notify(view, "upload", state);
                        }
                        Report::Refused(code) => {
                            shared
                                .events
                                .notify(view, "error", json!(format!("upload.{code}")))
                        }
                    }
                }),
            );
            Slot { target, uploads }
        });
        let home = self.isolated_home.clone();
        match item {
            Attachment::Files(paths) => slot.uploads.ask(move |_| local_batch(&paths)),
            Attachment::Picture(encode) => slot.uploads.send(
                move |current| {
                    if !current() {
                        return Err("cancelled");
                    }
                    let png = encode().map_err(|e| e.strip_prefix("paste.").unwrap_or(e))?;
                    let file = images::save(home, &png, current)?;
                    let mut batch = local_batch(std::slice::from_ref(&file.path))?;
                    batch.items[0]
                        .name
                        .replace_range("paste-01234567".len().., ".png");
                    batch.keep = Some(Arc::new(file));
                    Ok(batch)
                },
                goal,
            ),
        }
        .map_err(|e| {
            if e == "uploading" {
                "paste.uploading"
            } else {
                e
            }
        })
    }

    pub(super) async fn upload_command(&self, c: &Command) -> Result<Reply> {
        let slot = self.uploads.get(&c.view).ok_or("stale")?;
        let token = c.args["token"].as_u64().ok_or("invalid")?;
        let action = c.args["action"].as_str().ok_or("invalid")?;
        if action == "close" {
            slot.uploads.close(token);
            return Ok(Reply::Now(None));
        }
        let f = Focus {
            view: c.view,
            binding: c.args["binding"].as_u64().ok_or("invalid")?,
            attempt: c.args["attempt"].as_u64().ok_or("invalid")?,
            question: 0,
        };
        let pane = self.target(f)?;
        let (login, _) = pane.remote.as_ref().ok_or("stale")?;
        if !same_connection_target(&slot.target, &login.host.target) || pane.transfer.is_some() {
            return Err("stale");
        }
        if action == "insert" {
            slot.uploads.insert(token, &pane.session).await?;
        } else {
            let goal = pane.goal().await?;
            self.target(f)?;
            slot.uploads.confirm(token, goal)?;
        }
        Ok(Reply::Now(None))
    }
}

fn describe(data: &mut Value, destination: &str, zh: bool) {
    let tr = |en, cn| if zh { cn } else { en };
    let count = data["count"].as_u64().unwrap_or_default();
    let total = data["total"].as_u64().unwrap_or_default();
    let sent = data["sent"].as_u64().unwrap_or_default();
    let progress = sent
        .saturating_mul(100)
        .checked_div(total)
        .unwrap_or(0)
        .min(100);
    let (title, action, button) = match data["state"].as_str() {
        Some("asking") => {
            let shown = data["files"].as_array().map_or(0, Vec::len);
            let more = count.saturating_sub(shown as u64);
            if more > 0 {
                data["more"] = if zh {
                    format!("还有 {more} 个文件")
                } else if more == 1 {
                    "1 more file".to_owned()
                } else {
                    format!("{more} more files")
                }
                .into();
            }
            let title = if zh {
                format!("上传到 {destination}？")
            } else {
                format!("Upload to {destination}?")
            };
            (title, "confirm", tr("Upload", "上传"))
        }
        Some("reading") => (tr("Preparing the upload", "正在准备上传").into(), "", ""),
        Some("sending") => {
            let name = if count == 1 {
                data["files"][0]["name"].as_str().unwrap_or("").to_owned()
            } else if zh {
                format!("{count} 个文件")
            } else {
                format!("{count} files")
            };
            let title = if zh {
                format!("正在上传 {name} · {progress}%")
            } else {
                format!("Uploading {name} · {progress}%")
            };
            (title, "", "")
        }
        Some("failed") => {
            let code = data["code"].as_str().unwrap_or("failed");
            let message = crate::message::text(&format!("upload.{code}"), zh)
                .unwrap_or(tr("Upload failed.", "上传失败。"));
            (message.into(), "confirm", tr("Retry", "重试"))
        }
        Some("sent") => (
            tr(
                if count == 1 {
                    "Uploaded. The path wasn't inserted."
                } else {
                    "Uploaded. The paths weren't inserted."
                },
                "已上传，未插入路径。",
            )
            .into(),
            "insert",
            tr(
                if count == 1 {
                    "Insert Path"
                } else {
                    "Insert Paths"
                },
                "插入路径",
            ),
        ),
        _ => return,
    };
    data["dismiss"] = if matches!(data["state"].as_str(), Some("sent" | "failed")) {
        tr("Close", "关闭")
    } else {
        tr("Cancel", "取消")
    }
    .into();
    data["title"] = title.into();
    data["action"] = action.into();
    data["button"] = button.into();
}
