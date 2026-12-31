// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_desktop::{remote::Catalog, windows::storage::Storage};

fn storage() -> std::io::Result<Storage> {
    match preferences::test_home() {
        Some(home) => Storage::open_profile(&home),
        None => Storage::open(),
    }
}

pub(super) async fn list(catalog: &Catalog) -> Result<Value> {
    let mut list = catalog.list().await?;
    tokio::task::spawn_blocking(move || {
        let settings = storage()
            .and_then(|s| s.load())
            .map(|l| l.settings)
            .unwrap_or_default();
        settings.host_menu(&mut list);
        list
    })
    .await
    .map_err(|_| "read")
}

pub(super) fn connected(catalog: Arc<Catalog>, shared: Arc<Shared>, card: Value) {
    tokio::spawn(async move {
        if card["source"] == "config" {
            let at = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as i64;
            let _ = tokio::task::spawn_blocking(move || {
                if let Some(id) = card["id"].as_str() {
                    let _ =
                        storage().and_then(|s| s.update(|settings| settings.touch_config(id, at)));
                }
            })
            .await;
        } else {
            let _ = catalog.touch(&card).await;
        }
        shared.events.notify(0, "configChanged", Value::Null);
    });
}
