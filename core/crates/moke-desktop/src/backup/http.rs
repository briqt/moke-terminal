// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! The queue carries only a request number. Secret headers and binary
//! payloads are borrowed by number until the reply or an interruption.
use super::*;
use crate::protocol::{INVALID, MORE, OK};
use moke_kernel::store::{
    DavOp,
    dav::{self, Reply, Step},
};
use std::{collections::BTreeMap, sync::Mutex};
use tokio::sync::oneshot;
use zeroize::Zeroizing;

struct Pending {
    number: u64,
    metadata: Zeroizing<Vec<u8>>,
    body: Zeroizing<Vec<u8>>,
    limit: usize,
    response: oneshot::Sender<Reply>,
}
#[derive(Default)]
pub struct Http(Mutex<Option<Pending>>);
type Notify = dyn Fn(&'static str, Value) + Send + Sync;
struct Waiting<'a> {
    http: &'a Http,
    id: u64,
    notify: &'a Notify,
}
impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        if self
            .http
            .0
            .lock()
            .unwrap()
            .take_if(|p| p.number == self.id)
            .is_some()
        {
            (self.notify)("backupHttpCancel", json!({"request":self.id}));
        }
    }
}

#[derive(serde::Serialize)]
struct Metadata<'a> {
    method: &'a str,
    url: &'a str,
    headers: BTreeMap<&'a str, &'a str>,
    limit: usize,
    follow: bool,
}
impl Http {
    async fn ask(&self, request: dav::Request, notify: &Notify) -> Reply {
        let number = number();
        let (tx, rx) = oneshot::channel();
        let metadata = Metadata {
            method: request.method,
            url: &request.url,
            headers: request
                .headers
                .iter()
                .map(|(k, v)| (*k, v.as_str()))
                .collect(),
            limit: request.limit,
            follow: request.follow,
        };
        // Reserve space before encoding the credentials, including escaping.
        let mut bytes = Zeroizing::new(Vec::with_capacity(
            1024 + 6
                * (request.url.len()
                    + request
                        .headers
                        .iter()
                        .map(|(k, v)| k.len() + v.len())
                        .sum::<usize>()),
        ));
        if serde_json::to_writer(&mut *bytes, &metadata).is_err() {
            return Reply::Network;
        }
        {
            let mut slot = self.0.lock().unwrap();
            if slot.is_some() {
                return Reply::Network;
            }
            *slot = Some(Pending {
                number,
                metadata: bytes,
                body: Zeroizing::new(request.body),
                limit: request.limit,
                response: tx,
            });
        }
        let _guard = Waiting {
            http: self,
            id: number,
            notify,
        };
        notify("backupHttp", json!({"request":number}));
        rx.await.unwrap_or(Reply::Network)
    }
    fn with_bytes<T>(&self, id: u64, part: u32, use_bytes: impl FnOnce(&[u8]) -> T) -> Option<T> {
        let slot = self.0.lock().unwrap();
        let pending = slot.as_ref().filter(|p| p.number == id)?;
        Some(use_bytes(match part {
            0 => &pending.metadata,
            1 => &pending.body,
            _ => return None,
        }))
    }
    pub fn bytes(&self, id: u64, part: u32) -> Option<Vec<u8>> {
        self.with_bytes(id, part, <[u8]>::to_vec)
    }
    pub fn reply(&self, id: u64, metadata: &[u8], body: &[u8]) -> i32 {
        if metadata.len() > 65536 || body.len() > LIMIT {
            return INVALID;
        }
        let Ok(info) = serde_json::from_slice::<Value>(metadata) else {
            return INVALID;
        };
        let mut slot = self.0.lock().unwrap();
        let Some(p) = slot.as_ref().filter(|p| p.number == id) else {
            return INVALID;
        };
        let text = |k: &str| info[k].as_str().map(String::from);
        let response = match info.get("error") {
            Some(error) if body.is_empty() => match error.as_str() {
                Some("Certificate") => Reply::Certificate,
                Some("Network") => Reply::Network,
                Some("TooLarge") => Reply::TooLarge,
                _ => return INVALID,
            },
            Some(_) => return INVALID,
            None if body.len() > p.limit => Reply::TooLarge,
            None => {
                let Some(status) = info["status"].as_u64().filter(|v| (100..=599).contains(v))
                else {
                    return INVALID;
                };
                Reply::Http {
                    status: status as u16,
                    etag: text("etag"),
                    location: text("location"),
                    body: body.to_vec(),
                }
            }
        };
        let sender = slot.take().unwrap().response;
        drop(slot);
        if sender.send(response).is_ok() {
            OK
        } else {
            INVALID
        }
    }
    /// # Safety
    /// The caller supplies a writable length and disjoint output buffer.
    pub unsafe fn copy(
        &self,
        id: u64,
        part: u32,
        out: *mut u8,
        cap: usize,
        size: *mut usize,
    ) -> i32 {
        if size.is_null() || (cap != 0 && out.is_null()) || cap > isize::MAX as usize {
            return INVALID;
        }
        self.with_bytes(id, part, |bytes| {
            // SAFETY: the caller owns the output for this entire call.
            unsafe {
                size.write(bytes.len());
            }
            if bytes.len() > cap {
                return MORE;
            }
            if !bytes.is_empty() {
                unsafe {
                    std::ptr::copy_nonoverlapping(bytes.as_ptr(), out, bytes.len());
                }
            }
            OK
        })
        .unwrap_or(INVALID)
    }
    /// # Safety
    /// Nonempty input buffers must be readable until this call returns.
    pub unsafe fn receive(
        &self,
        id: u64,
        meta: *const u8,
        len: usize,
        body: *const u8,
        n: usize,
    ) -> i32 {
        if meta.is_null() || len > 65536 || (n != 0 && body.is_null()) || n > LIMIT {
            return INVALID;
        }
        // SAFETY: both borrowed buffers have bounded lengths. The empty one may be null.
        unsafe {
            self.reply(
                id,
                std::slice::from_raw_parts(meta, len),
                if n == 0 {
                    &[]
                } else {
                    std::slice::from_raw_parts(body, n)
                },
            )
        }
    }
    pub(super) async fn exchange(
        &self,
        config: StoreBytes,
        op: DavOp,
        notify: &Notify,
    ) -> SyncReply {
        let mut step = start(config, op);
        loop {
            return match step {
                Ok(Step::Ask { request, next }) => {
                    let response = self.ask(request, notify).await;
                    step = next.reply(response);
                    continue;
                }
                Ok(Step::Listed(rows)) => {
                    let files=rows.into_iter().map(|r|json!({"name":r.name,"size":r.size,"modifiedMillis":r.modified_millis,"etag":r.etag})).collect::<Vec<_>>();
                    SyncReply::Listed {
                        files: serde_json::to_vec(&files).unwrap().into(),
                    }
                }
                Ok(Step::Created) => SyncReply::Created,
                Ok(Step::Exists) => SyncReply::Exists,
                Ok(Step::Body { bytes, etag }) => SyncReply::Body {
                    bytes: bytes.into(),
                    etag,
                },
                Ok(Step::Done) => SyncReply::Done,
                Err(e) => SyncReply::DavFailed {
                    failure: e.failure.into(),
                    status: e.status,
                },
            };
        }
    }
}

fn start(config: StoreBytes, op: DavOp) -> std::result::Result<Step, dav::Failure> {
    let cfg = Settings::parse(&config).ok_or(dav::Failure {
        failure: "INVALID_URL",
        status: 0,
    })?;
    let operation = match &op {
        DavOp::List => dav::Operation::List,
        DavOp::Ensure => dav::Operation::Ensure,
        DavOp::Get { name } => dav::Operation::Get { name },
        DavOp::Delete { name, etag } => dav::Operation::Delete {
            name,
            etag: etag.as_deref(),
        },
        DavOp::Create { name, bytes } => dav::Operation::Create {
            name,
            bytes: bytes.as_ref(),
        },
    };
    dav::start(
        dav::Config {
            url: &cfg.url,
            username: &cfg.username,
            password: &cfg.password,
            directory: &cfg.directory,
        },
        operation,
    )
}
