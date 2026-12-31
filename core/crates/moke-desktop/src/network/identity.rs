// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::identity::{self, State, StateReply};
pub use identity::Vault;
use moke_kernel::network::valid_id;
use serde_json::{Value, json};

pub(super) struct Identities(identity::Identities);

impl std::ops::Deref for Identities {
    type Target = identity::Identities;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl Identities {
    pub fn new(vault: Box<dyn Vault>) -> Self {
        Self(identity::Identities::new(vault))
    }

    pub fn callback(&self, mut frame: Value) -> Option<Value> {
        let id = frame.get("state_id")?.as_u64().filter(|n| *n > 0)?;
        let call = frame.get("call")?.as_str()?;
        let read = match call {
            "Read" => true,
            "Write" => false,
            _ => return None,
        };
        if frame.as_object()?.len() != if read { 4 } else { 5 } {
            return None;
        }
        let network = frame.get("network")?.as_str()?.to_owned();
        if !valid_id(&network) {
            return None;
        }
        let key = frame.get("key")?.as_str()?.to_owned();
        let action = if read {
            State::Read
        } else {
            State::Write(match frame.get_mut("value")?.take() {
                Value::Null => None,
                Value::String(s) => Some(s),
                _ => return None,
            })
        };
        let result = self.0.state(network, key, action)?;
        Some(match result {
            Ok(StateReply::Read(value)) => json!({"state_id":id,"ok":true,"value":value}),
            Ok(StateReply::Written) => json!({"state_id":id,"ok":true}),
            Err(_) => json!({"state_id":id,"ok":false}),
        })
    }
}
