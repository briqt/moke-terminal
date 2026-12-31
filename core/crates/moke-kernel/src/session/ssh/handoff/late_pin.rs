// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Use the same host and real SSH fixture as the picker integration test.
//! Only the library test build can stop just before command submission.
use crate as moke_kernel;
use crate::{
    Kernel,
    control::*,
    platform::{HostAnswer, HostRequest},
    session::{Start, Text},
    tmux::*,
};
use moke_domain::{
    EffectiveTarget, RouteAuth, RouteEndpoint, RouteHost, TmuxIntent, TmuxScope, tmux_machine::*,
    tmux_target_stamp,
};
use moke_vt::Size;
use std::{env, sync::Arc, time::Duration};
include!("../../../../tests/support/ssh.rs");
#[allow(dead_code)]
mod relay {
    include!("../../../../tests/support/front.rs");
}
use relay::front_with_cut;
#[allow(dead_code)]
mod picker {
    include!("../../../../tests/support/picker.rs");
}

#[test]
#[ignore = "requires a local secure shell fixture"]
fn clearing_a_pin_after_open_requires_another_login() {
    use crate::store::{Block, StoreEdit, StoreStatus};
    use std::sync::atomic::{AtomicUsize, Ordering};
    let mut kernel = Kernel::new();
    let checks = Arc::new(AtomicUsize::new(0));
    let called = checks.clone();
    let store = kernel.store.clone();
    let root = OperationId {
        instance: kernel.port.instance(),
        serial: 8,
    };
    kernel.port.before_handoff_check = Some(Arc::new(move || {
        let store = store.clone();
        let n = called.fetch_add(1, Ordering::Relaxed);
        Box::pin(async move {
            // The second check is after PTY confirmation, just before exec.
            if n == 1 {
                let view = store
                    .view(root, vec![Block::Trust], false, false)
                    .await
                    .unwrap();
                let pins =
                    moke_domain::store::parse(view.blocks[0].bytes.as_ref().unwrap().as_ref())
                        .unwrap();
                let (key, value) = pins.as_object().unwrap().iter().next().unwrap();
                let edit = StoreEdit::TrustSet {
                    key: key.clone(),
                    expected: Some(value.as_str().unwrap().to_owned()),
                    waiter: None,
                };
                let id = OperationId { serial: 9, ..root };
                assert_eq!(store.submit(root, id, edit), Admission::Accepted);
                assert!(store.result(root, id).await.unwrap().status == StoreStatus::Saved);
            }
        })
    }));
    kernel.handle().block_on(async {
        tokio::time::timeout(
            Duration::from_secs(25),
            picker::pick(&kernel, picker::Case::ClearedPin { after_open: true }),
        )
        .await
        .unwrap();
    });
    assert_eq!(checks.load(Ordering::Relaxed), 2);
}
