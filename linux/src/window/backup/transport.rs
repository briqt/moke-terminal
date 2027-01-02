// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use zeroize::{Zeroize, Zeroizing};

#[derive(Default)]
pub(super) struct Transfer(RefCell<Option<(u64, glib::JoinHandle<()>)>>);

impl Transfer {
    pub(super) fn stop(&self, id: Option<u64>) {
        let old = self
            .0
            .borrow_mut()
            .take_if(|(n, _)| id.is_none_or(|i| i == *n));
        if let Some((_, task)) = old {
            task.abort();
        }
    }

    pub(super) fn begin(&self, ui: &Rc<Window>, id: u64) {
        let host = &ui.host;
        if self.0.borrow().as_ref().is_some_and(|(n, _)| *n == id) {
            return;
        }
        let Some(bytes) = host.backup_bytes(id, 0).map(Zeroizing::new) else {
            return;
        };
        let Some(body) = host.backup_bytes(id, 1).map(Zeroizing::new) else {
            return;
        };
        self.stop(None);
        let weak = Rc::downgrade(ui);
        let task = glib::spawn_future_local(async move {
            let response = perform(bytes, body).await;
            let Some(ui) = weak.upgrade() else { return };
            if ui
                .backups
                .transfer
                .0
                .borrow_mut()
                .take_if(|(current, _)| *current == id)
                .is_none()
            {
                return;
            }
            let (info, body) = match response {
                Ok(r) => (
                    json!({"status":r.status,"location":r.location,"etag":r.etag}),
                    r.body,
                ),
                Err(error) => (
                    json!({"error":match error {
                        "large"=>"TooLarge", "certificate"=>"Certificate", _=>"Network",
                    }}),
                    Default::default(),
                ),
            };
            let metadata = Zeroizing::new(info.to_string().into_bytes());
            if metadata.len() > 65536 {
                ui.host.backup_reply(id, br#"{"error":"Network"}"#, &[]);
            } else {
                ui.host.backup_reply(id, &metadata, &body);
            }
        });
        self.0.replace(Some((id, task)));
    }
}

struct Spec(Value);

impl Drop for Spec {
    fn drop(&mut self) {
        if let Some(headers) = self.0.get_mut("headers").and_then(Value::as_object_mut) {
            for v in headers.values_mut() {
                if let Value::String(text) = v {
                    text.zeroize()
                }
            }
        }
        if let Some(Value::String(url)) = self.0.get_mut("url") {
            url.zeroize()
        }
    }
}

async fn perform(bytes: http::Bytes, body: http::Bytes) -> Result<http::Response, &'static str> {
    let spec = Spec(serde_json::from_slice(&bytes).map_err(|_| "invalid")?);
    drop(bytes);
    let spec = &spec.0;
    let uri = glib::Uri::parse(
        spec["url"].as_str().ok_or("invalid")?,
        glib::UriFlags::ENCODED,
    )
    .map_err(http::reason)?;
    let headers = spec["headers"]
        .as_object()
        .ok_or("invalid")?
        .iter()
        .map(|(k, v)| Ok((k.as_str(), v.as_str().ok_or("invalid")?)))
        .collect::<Result<Vec<_>, &str>>()?;
    let method = spec["method"].as_str().ok_or("invalid")?;
    let limit = spec["limit"]
        .as_u64()
        .ok_or("invalid")?
        .min(32 * 1024 * 1024) as usize;
    http::send(&uri, method, &headers, body, limit).await
}
