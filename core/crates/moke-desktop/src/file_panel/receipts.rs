// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use changes::MutationKind;
use transfers::Admission;

pub(super) enum Pending {
    Change(MutationKind),
    Question,
    Trash(Item, Duration),
    Verify(u64, Key, bool),
    Native,
    /// The file of the row that is to go.
    Discard(String),
    Preview,
    ConfirmImage,
    Export(Option<u64>),
    Launch(u64),
    Transfer(Box<Admission>),
}

impl Pending {
    pub(super) fn question(&self) -> bool {
        matches!(self, Self::Question | Self::ConfirmImage)
            || matches!(self,Self::Transfer(a) if a.question().is_some())
    }
    pub(super) fn deadline(&self) -> Option<Duration> {
        match self {
            Self::Trash(_, at) => Some(*at),
            _ => None,
        }
    }
    pub(super) fn changing(&self) -> bool {
        matches!(
            self,
            Self::Change(_) | Self::Question | Self::Trash(..) | Self::Verify(..)
        )
    }
}

fn uncertain() -> Answer {
    Answer::Uncertain {
        removed: 0,
        cause: "files.unknownPending",
    }
}

impl Window {
    pub(super) fn answer(&mut self, pane: PaneId, id: u64, choice: &str) -> Result<()> {
        let (owner, kind) = self.pending.get(&id).ok_or(STALE)?;
        if *owner != pane {
            return Err(STALE);
        }
        match kind {
            Pending::Question => {
                let decision = command::decision(choice)?;
                let Some(Step::Ask { question, .. }) =
                    self.batches.get(&pane).and_then(|a| a.batch.question())
                else {
                    return Err(STALE);
                };
                if !text::prompt(&question, "", self.zh)
                    .choices
                    .iter()
                    .any(|(d, _)| *d == decision)
                {
                    return Err(INVALID);
                }
                self.pending.remove(&id);
                self.change_reply(pane, id, Answer::Decision(decision));
            }
            Pending::ConfirmImage => {
                let accept = match choice {
                    "preview" => true,
                    "cancel" => false,
                    _ => return Err(INVALID),
                };
                let effect = self.viewers.get_mut(&pane).ok_or(STALE)?.confirm(
                    &mut self.browser,
                    id,
                    accept,
                );
                self.pending.remove(&id);
                if let Some(effect) = effect {
                    self.preview_effect(pane, effect);
                }
            }
            Pending::Transfer(_) => self.transfer_answer(pane, id, command::decision(choice)?)?,
            _ => return Err(INVALID),
        }
        Ok(())
    }

    fn late(&mut self, reply: Option<Reply>) {
        match reply {
            Some(Reply::Stored { token, .. } | Reply::Export(Ok(token)))
                if !self.app.owns_content(token) && !self.copies.owns(token) =>
            {
                self.work(Work::Release(token))
            }
            _ => (),
        }
    }

    pub(super) fn receive(&mut self, id: u64, reply: Option<Reply>) {
        let Some((pane, kind)) = self.pending.remove(&id) else {
            if let Some(pane) = self.expired_trash.remove(&id)
                && matches!(&reply, Some(Reply::Trash(Trash::Reported)))
            {
                self.refresh(pane);
            }
            self.late(reply);
            return;
        };
        match (kind, reply) {
            (Pending::Change(kind), Some(Reply::Change(answer))) if kind.accepts(&answer) => {
                if matches!(answer, Answer::Removed(_) | Answer::Copied(_)) {
                    self.pending.insert(id, (pane, Pending::Change(kind)));
                }
                self.change_reply(pane, id, answer);
            }
            (Pending::Change(kind), None) => {
                let answer = match kind {
                    MutationKind::Check | MutationKind::Alias => {
                        Answer::Refused("files.requestEnded")
                    }
                    _ => uncertain(),
                };
                self.change_reply(pane, id, answer);
            }
            // A late shell callback cannot answer the disk check, even if
            // it arrives between dispatching the check and its completion.
            (Pending::Trash(item, _), receipt @ (Some(Reply::Trash(Trash::Reported)) | None)) => {
                if receipt.is_none() {
                    self.expired_trash.insert(id, pane);
                }
                let check = self.register(
                    pane,
                    Pending::Verify(id, item.name().into(), receipt.is_some()),
                );
                self.work(Work::VerifyTrash { id: check, item });
            }
            (Pending::Trash(..), Some(Reply::Trash(status))) => {
                let answer = match status {
                    Trash::Unavailable => Answer::NoTrash,
                    Trash::Cancelled => Answer::Refused("files.cancelled"),
                    Trash::Refused(error) => Answer::Refused(error.message(Context::Remove)),
                    Trash::Reported => unreachable!(),
                };
                self.change_reply(pane, id, answer);
            }
            (Pending::Verify(original, name, reported), Some(Reply::Verified(found))) => {
                let answer = match found {
                    Ok(disk::Presence::Replaced) if !reported => uncertain(),
                    Ok(disk::Presence::Gone | disk::Presence::Replaced) => {
                        self.recycled
                            .insert(pane, name.to_string_lossy().into_owned());
                        Answer::Done { removed: 1 }
                    }
                    Ok(disk::Presence::Here) => Answer::Refused("files.trashUnchanged"),
                    Err(_) => uncertain(),
                };
                self.change_reply(pane, original, answer);
            }
            (Pending::Verify(original, ..), None) => self.change_reply(pane, original, uncertain()),
            (Pending::Question, None) => {
                self.change_reply(pane, id, Answer::Decision(Decision::Cancel))
            }
            (Pending::ConfirmImage, None) => {
                if let Some(v) = self.viewers.get_mut(&pane)
                    && let Some(effect) = v.confirm(&mut self.browser, id, false)
                {
                    self.preview_effect(pane, effect);
                }
            }
            (Pending::Preview, Some(Reply::Stored { token, changed })) => {
                if let Some(v) = self.viewers.get_mut(&pane) {
                    v.changed |= changed;
                    let actions = v.stored(&self.browser, id, token);
                    for effect in actions {
                        self.preview_effect(pane, effect);
                    }
                } else {
                    self.work(Work::Release(token));
                }
            }
            (Pending::Preview, reply @ (Some(Reply::Preview(_)) | None)) => {
                let data = match reply {
                    Some(Reply::Preview(result)) => result,
                    _ => Err("files.requestEnded"),
                };
                if let Some(v) = self.viewers.get_mut(&pane)
                    && let Some(effect) = v.receive(&self.browser, id, data)
                {
                    self.preview_effect(pane, effect);
                }
            }
            (Pending::Export(handler), reply @ (Some(Reply::Export(_)) | None)) => {
                let result = match reply {
                    Some(Reply::Export(result)) => result,
                    _ => Err("files.requestEnded"),
                };
                if let Some(effect) = self.copies.received(&self.browser, id, result) {
                    self.copy_effect(pane, effect, handler);
                }
            }
            (Pending::Launch(original), reply @ (Some(Reply::Native(_)) | None)) => {
                for effect in self
                    .copies
                    .launched(original, matches!(reply, Some(Reply::Native(Ok(())))))
                {
                    self.copy_effect(pane, effect, None);
                }
            }
            (Pending::Discard(uri), Some(Reply::Discarded(result))) => {
                self.discarded(pane, &uri, result)
            }
            (Pending::Discard(_), None) => self.notice(pane, "files.requestEnded"),
            (Pending::Native, Some(Reply::Native(result))) => {
                if let Err(code) = result {
                    self.notice(pane, code);
                }
            }
            (Pending::Native, None) => self.notice(pane, "files.requestEnded"),
            (Pending::Transfer(state), reply) if state.accepts(&reply) => {
                if let Err(code) = self.admit(pane, *state, reply) {
                    self.notice(pane, code);
                }
            }
            (kind, reply) => {
                self.pending.insert(id, (pane, kind));
                self.late(reply);
            }
        }
    }
}
