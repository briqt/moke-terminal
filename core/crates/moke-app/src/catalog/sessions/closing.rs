// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_domain::{
    RemoteCloseAction, SessionCloseAction, SessionCloseDecision, SessionTmuxState,
    session_close_action, session_close_target, tmux_same_object,
};
use serde_json::{Value, json};

/// Visible to one pane for one confirmation. A later observation may update
/// the name and count, but never authorizes a different owner or object.
pub struct CloseProof {
    scope: TmuxScope,
    token: String,
    decision: SessionCloseDecision,
    action: SessionCloseAction,
    changed: bool,
    presence: moke_domain::SessionTmuxPresence,
}
impl Link {
    pub fn close_proof(&self, alive: bool, confirm_close: bool) -> Result<CloseProof> {
        if !self.enabled || self.pending() {
            return Err("unsupported");
        }
        let v = self.state().ok_or("stale")?;
        let observe = !self.plain_shell() || v.has_observer;
        let state = SessionTmuxState {
            snapshot: v.snapshot.clone(),
            presence: v.presence.clone(),
            last_binding: v.last_binding.clone(),
            sessions: v
                .snapshot
                .as_ref()
                .map(|s| s.observation.sessions.clone())
                .unwrap_or_default(),
            restore_missing: v.restore_missing,
            target_changed: v.target_changed,
            not_installed: v.phase == TmuxPhase::NotInstalled,
            can_manage: v.can_manage,
        };
        Ok(CloseProof {
            scope: self.scope.clone(),
            token: crate::new_id().map_err(|_| "busy")?,
            changed: state.target_changed,
            presence: state.presence.clone(),
            decision: session_close_target(&state, observe),
            action: session_close_action(
                &state,
                confirm_close,
                RemoteCloseAction::Ask,
                observe,
                alive,
            ),
        })
    }
}
impl CloseProof {
    pub fn report(&self) -> Value {
        let action = match self.action {
            SessionCloseAction::Ask => "ask",
            SessionCloseAction::Close => "close",
            SessionCloseAction::EndRemote => "end",
        };
        let name = self
            .decision
            .selection
            .as_ref()
            .map(|s| s.session.name.as_str())
            .unwrap_or("");
        json!({"closeToken":self.token,"action":action,"name":name,"otherClients":self.decision.other_clients,
            "unknown":self.decision.unknown,"canEnd":false})
    }
    pub fn accepts(&self, token: &str, link: &Link) -> bool {
        if token != self.token || link.scope != self.scope {
            return false;
        }
        let Some(current) = link.state() else {
            return false;
        };
        if link.pending() || self.changed != current.target_changed {
            return false;
        }
        match &self.decision.selection {
            Some(selection) => {
                current.verified().is_some()
                    && current.current().is_some_and(|b| {
                        tmux_same_object(&selection.session, &b.session)
                            && selection.expected_client.as_ref() == Some(&b.client)
                    })
            }
            None => current.current().is_none() && self.presence == current.presence,
        }
    }
}
