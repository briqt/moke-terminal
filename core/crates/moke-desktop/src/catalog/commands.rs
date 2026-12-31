// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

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
