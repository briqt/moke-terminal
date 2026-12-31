// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use moke_desktop::{control, remote::Catalog, windows::storage::Storage};

pub struct Desktop(pub(crate) control::Desktop);

impl Desktop {
    pub fn shutdown(self, deadline: tokio::time::Instant) {
        self.0.shutdown(deadline);
    }
    pub fn new() -> Self {
        Self(control::Desktop::new(
            |kernel| Catalog::open_with_profile(kernel, crate::preferences::test_home()),
            || {
                let store = match crate::preferences::test_home() {
                    Some(profile) => Storage::open_profile(&profile),
                    None => Storage::open(),
                }
                .ok()?;
                Some(Box::new(move |call, claim| store.answer(call, claim).reply))
            },
        ))
    }
}

impl std::ops::Deref for Desktop {
    type Target = control::Desktop;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[test]
fn a_concurrent_edit_does_not_delete_or_replace_a_new_target() {
    use moke_kernel::store::{Block, StoreCall, StoreReply};
    use serde_json::json;
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;
    let dir = std::env::temp_dir().join(format!("moke-hosts-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    {
        let profile = dir.clone();
        let kernel = control::Desktop::new(Catalog::open, move || {
            let store = Storage::open_profile(&profile).unwrap();
            let other = Storage::open_profile(&profile).unwrap();
            let mut version = 0;
            let mut ordinal = 0;
            let mut replace = move |name: &str| {
                ordinal += 1;
                let bytes = json!([{"id":"sample","host":name,"username":"user","port":22}])
                    .to_string()
                    .into_bytes();
                let call = StoreCall::Write {
                    name: Block::Hosts,
                    round: 1,
                    commit: ordinal,
                    expected: version,
                    bytes: Some(bytes.into()),
                    waiter: None,
                };
                let StoreReply::Durable { version: next } = other.answer(call, |_| false).reply
                else {
                    panic!("could not stage competing revision")
                };
                version = next;
            };
            replace("first");
            let mut turn = 0;
            Some(Box::new(move |call, claim| {
                if matches!(
                    call,
                    StoreCall::Write {
                        name: Block::Hosts,
                        ..
                    }
                ) {
                    turn += 1;
                    assert!(turn <= 2, "unexpected automatic retry");
                    // A second adapter commits after the form check but before
                    // the original adapter can acquire the file lock.
                    replace(if turn == 1 { "second" } else { "third" });
                }
                store.answer(call, claim).reply
            }))
        });
        let catalog = &kernel.catalog;
        kernel.handle().block_on(async {
            let steps = async {
                let cancel = AtomicBool::new(false);
                let first = catalog.list().await.unwrap()["hosts"][0].clone();
                assert_eq!(first["address"], "first");
                assert_eq!(catalog.delete(&first, &cancel).await, Err("conflict"));
                let mut next = catalog.list().await.unwrap()["hosts"][0].clone();
                assert_eq!(next["address"], "second");
                // The form does not send back what a card only shows.
                for shown in ["last", "passwordSaved", "connectCommand"] {
                    next.as_object_mut().unwrap().remove(shown);
                }
                next["address"] = "replacement".into();
                assert!(matches!(
                    catalog.save(&next, &cancel).await,
                    Err("conflict")
                ));
                assert_eq!(
                    catalog.list().await.unwrap()["hosts"][0]["address"],
                    "third"
                );
                catalog.finish().await;
            };
            tokio::time::timeout(Duration::from_secs(15), steps)
                .await
                .unwrap();
        });
    }
    std::fs::remove_dir_all(dir).unwrap();
}
