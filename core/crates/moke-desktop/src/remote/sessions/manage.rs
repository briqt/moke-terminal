// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_domain::{TmuxSelection, tmux_same_object};
use moke_kernel::tmux::{TmuxClaimRoute, TmuxWrite};

pub enum Operation {
    Refresh,
    Select(TmuxSelection),
    Create(String),
    Rename(TmuxSelection, String),
}
impl Operation {
    pub fn selection(&self) -> Option<&TmuxSelection> {
        match self {
            Self::Select(s) | Self::Rename(s, _) => Some(s),
            _ => None,
        }
    }
    pub(super) fn action(&self) -> TmuxAction {
        match self {
            Self::Refresh => TmuxAction::Refresh,
            Self::Select(selection) => TmuxAction::Select {
                selection: selection.clone(),
                take_over: false,
            },
            Self::Create(name) => TmuxAction::Create { name: name.clone() },
            Self::Rename(selection, name) => TmuxAction::Rename {
                selection: selection.clone(),
                name: name.clone(),
            },
        }
    }
    pub(super) fn conflicts(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Create(a), Self::Create(b)) => a == b,
            _ => self
                .selection()
                .zip(other.selection())
                .is_some_and(|(a, b)| tmux_same_object(&a.session, &b.session)),
        }
    }
    pub(super) fn opens(&self, target: &moke_domain::TmuxSessionRef) -> bool {
        match self {
            Self::Select(s) => tmux_same_object(&s.session, target),
            // A create operation receives the actual object from the kernel
            // only after it checks the server's creation receipt.
            Self::Create(_) => true,
            _ => false,
        }
    }
    pub(super) fn permits(&self, mutation: &TmuxMutation) -> bool {
        match (self, mutation) {
            (Self::Create(name), TmuxMutation::Create { name: planned, .. }) => name == planned,
            (
                Self::Rename(s, name),
                TmuxMutation::Rename {
                    target,
                    name: planned,
                },
            ) => name == planned && tmux_same_object(&s.session, target),
            _ => false,
        }
    }
}

impl Link {
    pub fn management(&self, stamp: i64, name: &str, identity: Option<&str>) -> Result<Operation> {
        let v = self.state().ok_or("stale")?;
        let name = name.trim();
        if name.is_empty()
            || name.contains([':', '.'])
            || !moke_domain::tmux_safe_text(name, moke_domain::TMUX_TEXT_LIMIT)
        {
            return Err("invalid");
        }
        if !self.enabled
            || v.target_changed
            || v.busy
            || !v.can_open
            || v.restore_missing
            || v.ended()
        {
            return Err("stale");
        }
        let s = v
            .verified()
            .filter(|s| s.generation == stamp)
            .ok_or("stale")?;
        if s.observation.sessions.iter().any(|r| r.name == name) {
            return Err("exists");
        }
        match identity {
            Some(token) if v.can_manage => Ok(Operation::Rename(
                self.selection(stamp, token)?,
                name.into(),
            )),
            None if v.can_create => Ok(Operation::Create(name.into())),
            _ => Err("stale"),
        }
    }
}

impl Sessions {
    pub(super) async fn write(
        &self,
        task: OperationId,
        scope: &TmuxScope,
        mutation: &TmuxMutation,
        cancel: &AtomicBool,
    ) -> bool {
        let request = self
            .data
            .lock()
            .unwrap()
            .requests
            .values()
            .find(|r| r.source().scope == *scope && r.operation.permits(mutation))
            .cloned();
        let Some(r) = request else { return false };
        let guard = self.catalog.writes.lock().await;
        for _ in 0..3 {
            let Ok(host) = self
                .catalog
                .reconnect_locked(&guard, &r.source().host)
                .await
            else {
                return false;
            };
            if host.target != r.source().host.target
                || r.cancelled()
                || cancel.load(Ordering::Acquire)
                || r.source().changed()
            {
                return false;
            }
            let route = matches!(mutation, TmuxMutation::Create { .. }).then(|| TmuxClaimRoute {
                target: TmuxRoute {
                    stamp: scope.target_stamp.clone(),
                    epoch: scope.network_epoch,
                },
                lineage: host.lineage,
            });
            *r.writing.lock().unwrap() = Some(task);
            {
                let mut data = self.data.lock().unwrap();
                if data.closing || r.cancelled() {
                    return false;
                }
                data.writes
                    .insert(r.id, (r.clone(), self.working.subscribe()));
            }
            let outcome = self.port.tmux_write(task, r.id, route).await;
            if !matches!(outcome, Ok(TmuxWrite::Accepted)) {
                self.data.lock().unwrap().writes.remove(&r.id);
            }
            match outcome {
                Ok(TmuxWrite::Accepted) => {
                    if r.cancelled() {
                        let _ = self.port.tmux_cancel_approval(task).await;
                    }
                    return true;
                }
                Ok(TmuxWrite::Stale) => continue,
                _ => return false,
            }
        }
        false
    }
}

pub(super) fn suggest(label: &str, rows: &[moke_domain::TmuxWireSession]) -> String {
    let mut base = String::new();
    let mut separator = false;
    for c in label.chars() {
        if c.is_alphanumeric() || c == '_' || c == '-' {
            if separator && !base.is_empty() {
                base.push('-')
            }
            separator = false;
            base.push(c);
        } else {
            separator = true;
        }
    }
    let base = base.trim_matches('-');
    let base = if base.is_empty() {
        "moke-terminal"
    } else {
        base
    };
    let names = rows
        .iter()
        .map(|r| r.name.as_str())
        .collect::<std::collections::HashSet<_>>();
    for n in 1.. {
        let suffix = if n == 1 {
            String::new()
        } else {
            format!("-{n}")
        };
        let mut length = suffix.len();
        let mut name = String::new();
        for c in base.chars() {
            length += c.len_utf16();
            if length > 32 {
                break;
            }
            name.push(c)
        }
        name.push_str(&suffix);
        if !names.contains(name.as_str()) {
            return name;
        }
    }
    unreachable!()
}
