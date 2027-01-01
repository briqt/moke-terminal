// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use command::Command;

/// Construct the operation from the captured directory and original item,
/// never a display label or the currently selected path.
pub fn local_change(request: &Mutation) -> Option<disk::Operation> {
    let files::Directory::Local { directory, .. } = &request.directory else {
        return None;
    };
    let local = |id: &Identity<Item>| match id {
        Identity::Local(item) if item.directory() == directory => Some(item.clone()),
        _ => None,
    };
    Some(match &request.action {
        Action::Check(item) => disk::Operation::Check(local(&item.identity)?),
        Action::CheckAlias { item, requested } => disk::Operation::CheckAlias {
            item: local(&item.identity)?,
            requested: requested.to_os_string(),
        },
        Action::Create { name, folder } => disk::Operation::Create {
            directory: directory.clone(),
            name: name.into(),
            folder: *folder,
        },
        Action::Rename { from, name } => disk::Operation::Rename {
            item: local(&from.identity)?,
            name: name.into(),
        },
        Action::Remove(item) => disk::Operation::Remove(local(&item.identity)?),
        Action::Copy {
            source,
            name,
            replace,
        } => disk::Operation::Copy {
            source: source.clone(),
            directory: directory.clone(),
            name: name.to_os_string(),
            replace: match replace {
                Some(old) => Some(local(old)?),
                None => None,
            },
        },
        Action::Trash(_) => return None,
    })
}

/// Run on the page for the original ready session. Recover its retained
/// receipt without repeating a mutation, even if the page closed meanwhile.
pub async fn remote_change(
    request: &Mutation,
    session: moke_kernel::control::OperationId,
    page: &page::Page,
) -> Answer {
    let Some(job) = request.remote_change().filter(|r| r.session == session) else {
        return Answer::Refused(STALE);
    };
    let result = match page.change(job.serial, job.server, job.change).await {
        Ok(result) => result,
        Err(error) => page
            .outcome(job.serial)
            .await
            .unwrap_or_else(|| Arc::new(Err(error))),
    };
    let answer = request.remote_answer(page, &result).await;
    page.ack(job.serial);
    answer
}

#[derive(Clone, Copy)]
pub(super) enum MutationKind {
    Check,
    Alias,
    Remove,
    Copy(bool),
    Write(bool),
}

impl MutationKind {
    pub(super) fn accepts(self, answer: &Answer) -> bool {
        matches!(
            (self, answer),
            (_, Answer::Refused(_))
                | (
                    Self::Remove | Self::Copy(_) | Self::Write(_),
                    Answer::Uncertain { .. }
                )
                | (Self::Check, Answer::Checked)
                | (Self::Alias, Answer::Alias(_))
                | (
                    Self::Remove,
                    Answer::Removed(_) | Answer::Partial { .. } | Answer::Done { .. }
                )
                | (Self::Copy(_), Answer::Copied(_))
                | (Self::Copy(_) | Self::Write(_), Answer::Done { .. })
                | (
                    Self::Copy(true) | Self::Write(true),
                    Answer::Retained { .. }
                )
        )
    }
}

pub(super) struct Active {
    pub(super) batch: Batch<Directory, Identity<Item>>,
    pub(super) serial: u64,
    pub(super) next: Duration,
}

impl Window {
    pub(super) fn begin_edit(
        &mut self,
        scope: Scope,
        name: Option<Key>,
        folder: bool,
    ) -> Result<()> {
        let pane = scope.pane;
        if self.edits.contains_key(&pane) || self.batches.contains_key(&pane) {
            return Err("files.busy");
        }
        let edit = Edit::begin(&mut self.browser, scope, name, folder, self.now)?;
        self.edits.insert(pane, edit);
        self.field(pane);
        Ok(())
    }

    pub(super) fn edit_command(&mut self, pane: PaneId, command: Command) -> Result<()> {
        let edit = self.edits.get_mut(&pane).ok_or(STALE)?;
        if self.batches.contains_key(&pane) {
            return match command {
                Command::Submit { text } if text == edit.draft => Ok(()),
                _ => Err("files.busy"),
            };
        }
        match command {
            Command::Draft { text } => {
                edit.select_to = text.len();
                edit.draft = text;
                return Ok(());
            }
            Command::CancelEdit => {
                let (_, events) = edit.finish(&mut self.browser, None, self.now);
                self.edits.remove(&pane);
                self.display(events);
            }
            Command::Submit { text } => {
                match edit
                    .submit(&mut self.browser, text, self.now)
                    .ok_or(STALE)?
                {
                    Ok((batch, steps)) => {
                        self.begin_batch(pane, batch);
                        self.steps(pane, steps);
                        return Ok(());
                    }
                    Err(code) => {
                        self.field(pane);
                        return Err(code);
                    }
                }
            }
            _ => return Err(INVALID),
        }
        self.field(pane);
        Ok(())
    }
    pub(super) fn change(&mut self, scope: Scope, change: Change) -> Result<()> {
        if self.edits.contains_key(&scope.pane) || self.batches.contains_key(&scope.pane) {
            return Err("files.busy");
        }
        let (batch, steps) = Batch::begin(&mut self.browser, scope, change, self.now)?;
        self.begin_batch(scope.pane, batch);
        self.steps(scope.pane, steps);
        Ok(())
    }
    fn begin_batch(&mut self, pane: PaneId, batch: Batch<Directory, Identity<Item>>) {
        let serial = self.browser.request();
        self.batches.insert(
            pane,
            Active {
                batch,
                serial,
                next: Duration::ZERO,
            },
        );
    }
    pub(super) fn stop(&mut self, pane: PaneId, id: u64) -> Result<()> {
        let active = self
            .batches
            .get_mut(&pane)
            .filter(|a| a.serial == id)
            .ok_or(STALE)?;
        let steps = active.batch.stop(&mut self.browser, self.now);
        self.steps(pane, steps);
        Ok(())
    }
    pub(super) fn change_reply(&mut self, pane: PaneId, id: u64, answer: Answer) {
        if let Some(batch) = self.batches.get_mut(&pane) {
            let steps = batch.batch.reply(&mut self.browser, id, answer, self.now);
            self.steps(pane, steps);
        }
    }
    pub(super) fn steps(&mut self, pane: PaneId, steps: Vec<BatchStep>) {
        for step in steps {
            match step {
                Step::Display(event) => self.display(vec![event]),
                Step::Ask { id, question, .. } => {
                    self.pending.insert(id, (pane, Pending::Question));
                    self.ask(pane, id, &question);
                }
                Step::Perform(request) => {
                    if let Some(step) = self.batches.get(&pane).and_then(|a| a.batch.progress()) {
                        self.steps(pane, vec![step]);
                    }
                    let id = request.id;
                    let kind = match &request.action {
                        Action::Trash(item) => {
                            let Identity::Local(item) = &item.identity else {
                                self.change_reply(pane, id, Answer::Refused(STALE));
                                continue;
                            };
                            self.pending.insert(
                                id,
                                (
                                    pane,
                                    Pending::Trash(
                                        item.clone(),
                                        self.now.saturating_add(Duration::from_secs(30)),
                                    ),
                                ),
                            );
                            self.work(Work::Trash {
                                pane,
                                id,
                                item: item.clone(),
                            });
                            continue;
                        }
                        Action::Check(_) => MutationKind::Check,
                        Action::CheckAlias { .. } => MutationKind::Alias,
                        Action::Copy { replace, .. } => MutationKind::Copy(replace.is_some()),
                        Action::Remove(_) => MutationKind::Remove,
                        Action::Create { .. } => MutationKind::Write(false),
                        Action::Rename { .. } => MutationKind::Write(matches!(
                            request.directory,
                            files::Directory::Local { .. }
                        )),
                    };
                    self.pending.insert(id, (pane, Pending::Change(kind)));
                    self.work(Work::Mutate(Box::new(request)));
                }
                Step::Cancel(id) => {
                    let current = self
                        .pending
                        .iter()
                        .find_map(|(&serial, (_, p))| {
                            matches!(p,Pending::Verify(original,..) if *original==id)
                                .then_some(serial)
                        })
                        .unwrap_or(id);
                    self.work(Work::Cancel(current));
                }
                Step::Progress {
                    id: _,
                    name,
                    completed,
                    skipped,
                    removed,
                    copied,
                    stopping,
                } => {
                    let active = self.batches.get_mut(&pane).unwrap();
                    if self.now < active.next {
                        continue;
                    }
                    active.next = self.now.saturating_add(Duration::from_millis(250));
                    let id = active.serial;
                    self.emit(pane,json!({"kind":"progress","request":id,"name":events::label(&name),
                        "completed":completed,"skipped":skipped,"removed":removed,"copied":copied,"stopping":stopping}));
                }
                Step::Item {
                    name,
                    retained,
                    result,
                } => {
                    if retained.is_none() && result.is_ok() {
                        continue;
                    }
                    let copy = retained.map(|copy| {
                        let mut info = events::message(copy.notice(), self.zh);
                        let path = copy.path.as_os_str();
                        info["path"] = events::key(path);
                        if let Some(template) = info["text"].as_str() {
                            info["text"] = template.replace("{path}", &events::label(path)).into();
                        }
                        info["persistent"] = (!copy.confirmed).into();
                        info["gone"] = json!(message::text("files.copyGone", self.zh));
                        info
                    });
                    self.emit(
                        pane,
                        json!({"kind":"item","key":events::key(&name),"name":events::label(&name),
                        "error":result.err(),"copy":copy}),
                    );
                }
                Step::End(result) => {
                    self.batches.remove(&pane);
                    self.pending
                        .retain(|_, (owner, kind)| *owner != pane || !kind.changing());
                    let mut inline = false;
                    if let Some(mut edit) = self.edits.remove(&pane) {
                        let (keep, events) = edit.finish(&mut self.browser, result.error, self.now);
                        inline = keep;
                        if inline {
                            self.edits.insert(pane, edit);
                        }
                        self.field(pane);
                        self.display(events);
                    }
                    let notice = result.notice().filter(|_| !inline).map(|code| {
                        let mut value = events::message(code, self.zh);
                        value["text"] = json!(text::outcome(&result, self.zh));
                        value
                    });
                    let moved = self
                        .recycled
                        .remove(&pane)
                        .map(|name| text::moved(&name, result.recycled, self.zh));
                    self.emit(pane,json!({"kind":"result","moved":moved,"completed":result.completed,"removed":result.removed,
                        "recycled":result.recycled,"skipped":result.skipped,"uncertain":result.uncertain,
                        "stopped":result.stopped,"notice":notice}));
                }
            }
        }
    }
}
