// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Shells report a reply, a user decision, or expiry of the outstanding
//! request. The host still owns transfer admission and the close ticket.
use super::*;
use serde::{Deserialize, Serialize};

const ANSWER_MS: u64 = 2_000;
const DRAIN_MS: u64 = 6_000;
const POLL_MS: u64 = 100;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum Phase {
    #[default]
    Idle,
    Prepare,
    Prompt,
    Fallback,
    Confirm,
    Poll,
    Unsaved,
    Override,
    ForceQuit,
    Finished,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Closing {
    pub views: Vec<u64>,
    pub tab: bool,
    pub exit: bool,
    pub guarded: bool,
    pub note: String,
    pub button: String,
    pub zh: bool,
    #[serde(default)]
    phase: Phase,
    #[serde(default)]
    request: Option<u64>,
    #[serde(default)]
    deadline: u64,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "event", rename_all = "camelCase")]
pub enum Input {
    Start,
    Accept,
    Reject,
    Timeout,
    Failure { code: String },
    Prepared { request: u64, note: String },
    Waiting,
    Unsaved { note: String, button: String },
    Ready,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(
    tag = "effect",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Effect {
    Send {
        action: &'static str,
        request: Option<u64>,
        after_ms: u64,
        timeout_ms: u64,
        exit_anyway: bool,
    },
    Ask {
        detail: String,
        button: String,
    },
    Close {
        guarded: bool,
        request: Option<u64>,
    },
    Cancel {
        request: Option<u64>,
        code: String,
    },
}

impl Closing {
    pub fn new(
        views: Vec<u64>,
        tab: bool,
        exit: bool,
        guarded: bool,
        note: String,
        button: String,
        zh: bool,
    ) -> Self {
        Self {
            views,
            tab,
            exit,
            guarded,
            note,
            button,
            zh,
            phase: Phase::Idle,
            request: None,
            deadline: 0,
        }
    }

    fn send(&mut self, phase: Phase) -> Effect {
        self.phase = phase;
        Effect::Send {
            action: match phase {
                Phase::Prepare => "prepareClose",
                Phase::Confirm => "confirmClose",
                _ => "closeState",
            },
            request: self.request,
            after_ms: if phase == Phase::Poll { POLL_MS } else { 0 },
            timeout_ms: ANSWER_MS,
            exit_anyway: phase == Phase::Override,
        }
    }
    fn ask(&mut self, phase: Phase, extra: &str, button: String) -> Effect {
        self.phase = phase;
        let detail = [self.note.as_str(), extra]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        Effect::Ask { detail, button }
    }
    fn close(&mut self) -> Effect {
        let guarded = self.guarded && self.note.is_empty();
        self.phase = Phase::Finished;
        Effect::Close {
            guarded,
            request: self.request,
        }
    }
    fn cancel(&mut self, code: String) -> Effect {
        self.phase = Phase::Finished;
        Effect::Cancel {
            request: self.request,
            code,
        }
    }
    fn failure(&mut self, code: String) -> Effect {
        if !self.tab {
            return self.ask(
                Phase::ForceQuit,
                label("quitUnverified", self.zh),
                label("quitAnyway", self.zh).into(),
            );
        }
        if self.request.is_some() {
            return self.cancel(code);
        }
        if self.note.is_empty() {
            self.close()
        } else {
            self.ask(Phase::Fallback, "", self.button.clone())
        }
    }
    pub fn advance(&mut self, input: Input, now_ms: u64) -> Option<Effect> {
        use Phase::*;
        if self.phase == Finished {
            return None;
        }
        Some(match (self.phase, input) {
            (_, Input::Reject) => self.cancel(String::new()),
            (Idle, Input::Start) => self.send(Prepare),
            (Prepare, Input::Prepared { request, note }) if request != 0 => {
                self.request = Some(request);
                if self.note.is_empty() && note.is_empty() {
                    self.deadline = now_ms.saturating_add(DRAIN_MS);
                    self.send(Confirm)
                } else {
                    self.ask(Prompt, &note, self.button.clone())
                }
            }
            (Prompt, Input::Accept) => {
                self.deadline = now_ms.saturating_add(DRAIN_MS);
                self.send(Confirm)
            }
            (Fallback, Input::Accept) => self.close(),
            (ForceQuit, Input::Accept) => {
                self.request = None;
                self.close()
            }
            (Unsaved, Input::Accept) => self.send(Override),
            (Confirm | Poll | Override, Input::Waiting) if now_ms < self.deadline => {
                self.send(Poll)
            }
            (Confirm | Poll | Override, Input::Waiting) => self.failure("files.stopping".into()),
            (Confirm | Poll, Input::Unsaved { note, button }) => {
                self.phase = Unsaved;
                Effect::Ask {
                    detail: note,
                    button,
                }
            }
            (Confirm | Poll | Override, Input::Ready) => self.close(),
            (Prepare | Confirm | Poll | Override, Input::Failure { code }) => self.failure(code),
            (Prepare | Confirm | Poll | Override, Input::Timeout) => self.failure("busy".into()),
            _ => return None,
        })
    }
}

pub(super) fn query(q: &Value) -> Option<Value> {
    let mut state: Closing = serde_json::from_value(q.get("state")?.clone()).ok()?;
    let event = if q["event"] == "reply" {
        let reply = &q["reply"];
        let data = &reply["data"];
        if reply["status"] != "ok" {
            Input::Failure {
                code: reply["code"].as_str().unwrap_or("busy").to_owned(),
            }
        } else if state.phase == Phase::Prepare {
            match data["request"].as_u64().filter(|&id| id != 0) {
                Some(request) => Input::Prepared {
                    request,
                    note: data["note"].as_str().unwrap_or_default().to_owned(),
                },
                None => Input::Failure { code: STALE.into() },
            }
        } else if data["waiting"] == true {
            Input::Waiting
        } else if data["unsaved"] == true {
            Input::Unsaved {
                note: data["note"].as_str()?.into(),
                button: data["button"].as_str()?.into(),
            }
        } else if data["ready"] == true {
            Input::Ready
        } else {
            Input::Failure { code: STALE.into() }
        }
    } else {
        serde_json::from_value(q.clone()).ok()?
    };
    let effect = state.advance(event, q["now"].as_u64()?)?;
    let mut result = serde_json::to_value(&effect).ok()?;
    if let Effect::Send {
        action,
        request,
        exit_anyway,
        ..
    } = effect
    {
        result["command"] = match request {
            None => json!({"action":action,"views":state.views,"exit":state.exit}),
            Some(request) => json!({"action":action,"request":request,"exitAnyway":exit_anyway}),
        };
    }
    result["state"] = serde_json::to_value(state).ok()?;
    Some(result)
}
