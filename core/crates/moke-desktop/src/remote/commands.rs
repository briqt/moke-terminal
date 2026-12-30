// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::protocol::Op;

impl Login {
    pub async fn clear_rejected(&self, args: &Value, cancel: &AtomicBool) -> Result<()> {
        self.clear_fingerprint(
            args["attempt"].as_u64().ok_or("invalid")?,
            args["jump"].as_bool().ok_or("invalid")?,
            args["saved"].as_str().ok_or("invalid")?,
            cancel,
        )
        .await
    }
}
impl Catalog {
    /// Reusing a tmux destination requires the same application pins on
    /// both hops. A fresh login still performs normal host key verification.
    pub(crate) async fn still_trusted(
        &self,
        host: &Host,
        server: &moke_ssh::HostKeys,
    ) -> Result<bool> {
        if !server.complete(host.target.jump.is_some()) {
            return Ok(false);
        }
        let (bytes, _) = self.read(Block::Trust).await?;
        let pins = parse(bytes.as_ref()).map_err(|_| "read")?;
        for (jump, expected) in [
            (false, Some(server.target.as_str())),
            (true, server.jump.as_deref()),
        ] {
            let Some(expected) = expected else { continue };
            let key = moke_kernel::port::route_fingerprint_key(&host.target, jump, None)
                .ok_or("conflict")?;
            if pins[&key].as_str() != Some(expected) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Each edit carries the original card, including its revision.
    pub async fn command(&self, op: Op, args: &Value, cancel: &AtomicBool) -> Result<Value> {
        match op {
            Op::Hosts => self.list().await,
            Op::ImportPreview => self.preview_import(args).await,
            Op::Import => self.import(args, cancel).await,
            Op::UseKey => self.use_key(args, cancel).await.map(|_| json!({})),
            Op::Keys => self.list_keys().await,
            Op::DeleteKey => self.delete_key(args, cancel).await,
            Op::SaveHost => self.save(args, cancel).await,
            Op::DeleteHost => self.delete(args, cancel).await.map(|_| json!({})),
            _ => Err("unsupported"),
        }
    }

    /// The host of a new session, or of one that is opened again. `ssh` is for once in the place
    /// of mosh.
    pub async fn opening(
        &self,
        reference: &Value,
        previous: Option<&Host>,
        ssh: bool,
    ) -> Result<Host> {
        let mut host = match previous {
            Some(host) => self.reconnect(host).await?,
            None => self.resolve(reference).await?,
        };
        if ssh {
            host.card["sshFallback"] = true.into();
        }
        Ok(host)
    }
}

impl sessions::Sessions {
    /// Both a reconnect and a restored tab must forget the attachment
    /// when its server is no longer pinned on this route.
    pub(crate) async fn fresh_if_changed(
        &self,
        host: &Host,
        server: &moke_ssh::HostKeys,
    ) -> Result<Option<Arc<sessions::Link>>> {
        if self.catalog.still_trusted(host, server).await? {
            return Ok(None);
        }
        self.first(host.clone()).await.map(Some)
    }

    pub async fn open_link(
        &self,
        host: Host,
        previous: Option<&sessions::Link>,
        previous_error: Option<&str>,
    ) -> Result<Arc<sessions::Link>> {
        match previous {
            Some(old) => {
                // A one-time trust decision has no stored pin. Require the
                // authenticated peer from the failed attempt on this retry.
                if previous_error == Some("remoteUnsupported") {
                    if old.changed() || old.host.target != host.target || !old.enabled {
                        return Err("conflict");
                    }
                    return self
                        .register(
                            host,
                            moke_domain::TmuxIntent::None,
                            Some(old.verified_keys().ok_or("conflict")?.clone()),
                            None,
                            true,
                        )
                        .await;
                }
                if old.enabled
                    && !old.changed()
                    && old.host.target == host.target
                    && host.card["tmux"] == true
                    && let Some(server) = old.verified_keys()
                    && let Some(fresh) = self.fresh_if_changed(&host, server).await?
                {
                    return Ok(fresh);
                }
                self.restart(host, old).await
            }
            None => self.first(host).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::Desktop;
    use moke_kernel::store::{StoreBytes, StoreCall, StoreReply};
    use std::{collections::HashMap, time::Duration};

    #[test]
    fn saved_cards_reopen_by_identity_and_reject_stale_edits() {
        let desktop = Desktop::new(Catalog::open, || {
            let mut data: HashMap<Block, (u64, StoreBytes)> = HashMap::new();
            Some(Box::new(move |call, _| match call {
                StoreCall::Read { name, .. } => {
                    data.get(&name)
                        .map_or(StoreReply::Missing { version: 0 }, |(v, b)| {
                            StoreReply::Present {
                                version: *v,
                                bytes: b.clone(),
                            }
                        })
                }
                StoreCall::Write {
                    name,
                    expected,
                    bytes: Some(bytes),
                    ..
                } => {
                    if data.get(&name).map_or(0, |v| v.0) != expected {
                        return StoreReply::Conflict;
                    }
                    data.insert(name, (expected + 1, bytes));
                    StoreReply::Durable {
                        version: expected + 1,
                    }
                }
                StoreCall::Seal { .. } => StoreReply::Sealed,
                _ => StoreReply::Refused,
            }))
        });
        desktop.handle().block_on(async {
            tokio::time::timeout(Duration::from_secs(8), async {
                let cat = &desktop.catalog;
                let flag = AtomicBool::new(false);
                let mut args = json!({"user":"u","address":"node","op":"saveHost","tmux":false});
                let mut card = cat.command(Op::SaveHost, &args, &flag).await.unwrap();
                let first = cat.opening(&card, None, false).await.unwrap();
                for field in ["id", "source", "revision"] {
                    args[field] = card[field].clone();
                }
                args["name"] = "updated".into();
                card = cat.command(Op::SaveHost, &args, &flag).await.unwrap();
                assert!(cat.opening(&card, Some(&first), false).await.is_ok());
                assert_eq!(
                    cat.command(Op::DeleteHost, &args, &flag).await,
                    Err("conflict")
                );
                args["revision"] = card["revision"].clone();
                args["address"] = "elsewhere".into();
                let changed = cat.command(Op::SaveHost, &args, &flag).await.unwrap();
                assert!(matches!(
                    cat.opening(&changed, Some(&first), false).await,
                    Err("conflict")
                ));
                assert_eq!(
                    cat.command(Op::Hosts, &json!({}), &flag).await.unwrap()["hosts"][0],
                    changed
                );
                cat.command(Op::DeleteHost, &changed, &flag).await.unwrap();
                assert!(cat.opening(&changed, None, false).await.is_err());
                cat.finish().await;
            })
            .await
            .unwrap()
        });
    }
}
