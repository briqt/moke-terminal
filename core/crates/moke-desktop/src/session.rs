// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! What every terminal session of a desktop app has in common.

pub mod closing;
pub mod list {
    pub use crate::list::*;
}
pub mod status;

use moke_domain::{EffectiveTarget, RouteAuth, RouteEndpoint, RouteHost};
use moke_kernel::session::Seed;
use moke_vt::{Palette, Size};

/// So many rows above the screen each session keeps.
pub const HISTORY: usize = 10_000;

/// Copies a text for an app that wants UTF-16. Returns how many units it takes, and copies them if
/// there is room for all.
#[cfg(any(windows, target_os = "macos"))]
fn copy_text(text: &str, out: &mut [u16]) -> usize {
    let text: Vec<_> = text.encode_utf16().collect();
    if let Some(out) = out.get_mut(..text.len()) {
        out.copy_from_slice(&text);
    }
    text.len()
}

/// A session of this computer. One of a host gets its target when it is opened.
pub fn seed(id: String, size: Size, palette: Palette) -> Seed {
    Seed {
        id,
        target: EffectiveTarget {
            host: RouteHost {
                id: "local".into(),
                telnet: false,
                use_mosh: false,
                auth: RouteAuth::Password,
                network_id: String::new(),
                jump_id: String::new(),
                endpoint: RouteEndpoint {
                    address: String::new(),
                    port: 0,
                    username: String::new(),
                },
            },
            jump: None,
            network: None,
        },
        epoch: 0,
        text: Default::default(),
        size,
        cursor: 0,
        palette: Some(palette),
        history: HISTORY,
        forwards: Vec::new(),
    }
}
