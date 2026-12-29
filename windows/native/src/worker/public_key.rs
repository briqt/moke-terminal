// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_desktop::remote::Catalog;

pub(super) async fn copy_public_key(
    catalog: &Catalog,
    args: &Value,
    cancel: Arc<AtomicBool>,
) -> Result<Value> {
    // The host editor has no terminal surface bound to its window.
    let window = args["window"].as_u64().ok_or("invalid")? as usize;
    let text = catalog.public_key(args).await?;
    exchange(window, Some(text), cancel, 0).await?;
    Ok(json!({}))
}

#[test]
fn copying_a_saved_public_key_uses_the_injected_clipboard() {
    use moke_kernel::store::{Block, StoreCall, StoreReply};
    let desktop = moke_desktop::control::Desktop::new(Catalog::open, || {
        Some(Box::new(|call, _| match call {
            StoreCall::Read {
                name: Block::Keys, ..
            } => StoreReply::Present {
                version: 1,
                bytes: json!([{"id":"one","name":"first","fingerprint":"fp",
                    "privateKeyPem":"private","publicKey":"public"}])
                .to_string()
                .into_bytes()
                .into(),
            },
            StoreCall::Seal { .. } => StoreReply::Sealed,
            _ => StoreReply::Refused,
        }))
    });
    desktop.handle().block_on(async {
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            let mut args = json!({"id":"one","name":"first","fingerprint":"fp","window":1});
            copy_public_key(&desktop.catalog, &args, Default::default())
                .await
                .unwrap();
            args["fingerprint"] = "different".into();
            assert_eq!(
                copy_public_key(&desktop.catalog, &args, Default::default()).await,
                Err("keyChanged")
            );
            assert!(
                exchange(1, None, Default::default(), 0)
                    .await
                    .unwrap()
                    .as_str()
                    == "public"
            );
            desktop.catalog.finish().await;
        })
        .await
        .unwrap()
    });
}
