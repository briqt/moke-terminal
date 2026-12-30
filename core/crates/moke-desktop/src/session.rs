// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! What every terminal session of a desktop app has in common.

pub mod list;
pub mod status;

use moke_domain::{EffectiveTarget, RouteAuth, RouteEndpoint, RouteHost};
use moke_kernel::session::Seed;
use moke_vt::{Palette, Size};

/// So many rows above the screen each session keeps.
pub const HISTORY: usize = 10_000;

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
