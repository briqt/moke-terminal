// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_domain::{HostKeyDecision, fingerprint_key, host_key_decision};
use moke_kernel::{
    control::RequestId,
    platform::{HostAnswer, HostRequest},
};
use std::sync::Mutex as Lock;
use tokio::sync::oneshot;
use zeroize::Zeroizing;

pub enum Prompt {
    Trust(bool),
    Password(Zeroizing<String>),
}

struct Question {
    id: RequestId,
    trust: bool,
    tx: oneshot::Sender<Prompt>,
}

#[derive(Default)]
struct State {
    pending: Option<Question>,
    latest_interrupt: u64,
    write: Option<RequestId>,
    failure: Option<&'static str>,
    change: Option<(String, String)>,
}

pub struct Login {
    pub host: Host,
    pub attempt: u64,
    catalog: Arc<Catalog>,
    cancel: Arc<AtomicBool>,
    state: Lock<State>,
    notify: Box<dyn Fn(&'static str, Value) + Send + Sync>,
}

impl Login {
    pub fn new(
        host: Host,
        attempt: u64,
        catalog: Arc<Catalog>,
        cancel: Arc<AtomicBool>,
        notify: impl Fn(&'static str, Value) + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            host,
            attempt,
            catalog,
            cancel,
            state: Default::default(),
            notify: Box::new(notify),
        })
    }
    pub fn failure(&self, error: Option<&moke_ssh::SshError>) -> &'static str {
        use moke_ssh::SshError::*;
        self.state.lock().unwrap().failure.unwrap_or(match error {
            Some(AuthFailed | AuthInput) => "auth",
            Some(HostKeyChanged | OtherHostKey) => "changed",
            Some(HostKeyRejected) => "refused",
            _ => "connect",
        })
    }
    pub fn change(&self) -> Option<(String, String)> {
        self.state.lock().unwrap().change.clone()
    }
    fn dismiss(&self, id: RequestId) {
        (self.notify)(
            "dismiss",
            json!({"attempt":self.attempt,"ask":id.generation}),
        );
    }
    pub fn answer(&self, attempt: u64, ask: u64, prompt: Prompt) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        if attempt != self.attempt || self.cancel.load(Ordering::Acquire) {
            return Err("stale");
        }
        let q = s
            .pending
            .take_if(|q| q.id.generation == ask && q.trust == matches!(prompt, Prompt::Trust(_)))
            .ok_or("stale")?;
        self.dismiss(q.id);
        q.tx.send(prompt).map_err(|_| "stale")
    }
    pub fn stop(&self) {
        self.cancel.store(true, Ordering::Release);
        let mut s = self.state.lock().unwrap();
        s.write = None;
        if let Some(q) = s.pending.take() {
            self.dismiss(q.id)
        }
    }
    pub fn interrupt(&self, id: RequestId) {
        let mut s = self.state.lock().unwrap();
        s.latest_interrupt = s.latest_interrupt.max(id.generation);
        if s.pending.take_if(|q| q.id == id).is_some() {
            self.dismiss(id)
        }
        s.write.take_if(|r| *r == id);
    }
    pub fn claim(&self, waiter: u64) -> bool {
        let mut s = self.state.lock().unwrap();
        s.write.take_if(|id| id.owner.serial == waiter).is_some()
            && !self.cancel.load(Ordering::Acquire)
    }
    fn check(&self, id: RequestId, state: &State) -> Result<()> {
        if self.cancel.load(Ordering::Acquire) || id.generation <= state.latest_interrupt {
            return Err("cancelled");
        }
        Ok(())
    }
    async fn question(&self, id: RequestId, key: Option<(&str, &str)>) -> Result<Prompt> {
        let (tx, rx) = oneshot::channel();
        {
            let mut s = self.state.lock().unwrap();
            self.check(id, &s)?;
            if s.pending.is_some() {
                return Err("busy");
            }
            let e = &self.host.target.host.endpoint;
            let mut fields = json!({"attempt":self.attempt,"ask":id.generation,
                "kind":if key.is_some(){"trust"}else{"password"},
                "address":e.address,"port":e.port,"user":e.username});
            if let Some((algorithm, fp)) = key {
                fields["algorithm"] = algorithm.into();
                fields["fingerprint"] = fp.into();
            }
            s.pending = Some(Question {
                id,
                trust: key.is_some(),
                tx,
            });
            (self.notify)("ask", fields);
        }
        rx.await.map_err(|_| "cancelled")
    }

    async fn verify(
        &self,
        id: RequestId,
        algorithm: &str,
        fingerprint: &str,
        legacy: Option<&str>,
    ) -> Result<HostAnswer> {
        let e = &self.host.target.host.endpoint;
        let key = fingerprint_key(&e.address, e.port, None);
        let (raw, _) = self.catalog.read(Block::Trust).await?;
        let trust = parse(raw.as_ref()).map_err(|_| "read")?;
        let stored = trust[&key].as_str();
        match host_key_decision(stored, fingerprint, legacy) {
            HostKeyDecision::Changed { saved } => {
                self.state.lock().unwrap().change = Some((saved, fingerprint.to_owned()));
                return Err("changed");
            }
            HostKeyDecision::Trust => (),
            decision => {
                if decision == HostKeyDecision::FirstUse
                    && !matches!(
                        self.question(id, Some((algorithm, fingerprint))).await?,
                        Prompt::Trust(true)
                    )
                {
                    return Err("refused");
                }
                let mut next = self.catalog.writes.lock().await;
                self.catalog.resolve_locked(&next, &self.host.card).await?;
                {
                    let mut s = self.state.lock().unwrap();
                    self.check(id, &s)?;
                    s.write = Some(id);
                }
                let result = self
                    .catalog
                    .submit(
                        &mut next,
                        StoreEdit::TrustSet {
                            key,
                            expected: stored.map(str::to_owned),
                            waiter: Some(id.owner.serial),
                        },
                        &self.cancel,
                    )
                    .await;
                self.state.lock().unwrap().write = None;
                result?;
            }
        }
        Ok(HostAnswer::Verified {
            trusted: true,
            changed: false,
            notice: None,
        })
    }
    async fn respond(&self, id: RequestId, request: HostRequest) -> Result<HostAnswer> {
        self.check(id, &self.state.lock().unwrap())?;
        match request {
            HostRequest::Prepare => Ok(HostAnswer::Commands {
                startup: None,
                login: String::new(),
                trust_wait: true,
            }),
            HostRequest::Route { jump: false, .. } => {
                let host = self.catalog.resolve(&self.host.card).await?;
                Ok(HostAnswer::Route {
                    target: host.target,
                    epoch: 0,
                    lineage: host.lineage,
                })
            }
            HostRequest::Verify {
                jump: false,
                algorithm,
                fingerprint,
                legacy,
            } => {
                self.verify(id, &algorithm, &fingerprint, legacy.as_deref())
                    .await
            }
            HostRequest::Authenticate { jump: false } => {
                self.catalog.resolve(&self.host.card).await?;
                let Prompt::Password(mut password) = self.question(id, None).await? else {
                    return Err("invalid");
                };
                self.catalog.resolve(&self.host.card).await?;
                self.check(id, &self.state.lock().unwrap())?;
                Ok(HostAnswer::Password {
                    value: std::mem::take(&mut *password),
                })
            }
            HostRequest::Authenticated { .. } | HostRequest::Banner { jump: false, .. } => {
                Ok(HostAnswer::Done)
            }
            _ => Err("unsupported"),
        }
    }
    pub async fn reply(&self, id: RequestId, request: HostRequest) -> HostAnswer {
        match self.respond(id, request).await {
            Ok(answer) => answer,
            Err(code) => {
                self.state.lock().unwrap().failure.get_or_insert(code);
                if matches!(code, "refused" | "changed") {
                    HostAnswer::Verified {
                        trusted: false,
                        changed: code == "changed",
                        notice: None,
                    }
                } else {
                    HostAnswer::Failed
                }
            }
        }
    }
}
