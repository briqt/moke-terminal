// Copyright (C) 2026 郑州墨客智能科技有限公司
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

    /// The shell retry changes only session selection. It keeps the transport
    /// used by its failed attempt, including a one-time switch to SSH.
    pub async fn opening(
        &self,
        reference: &Value,
        previous: Option<&Host>,
        retry: Retry,
    ) -> Result<Host> {
        if retry == Retry::Edited
            && (reference["source"] != "saved"
                || previous.is_some_and(|old| {
                    old.card["source"] != "saved" || old.card["id"] != reference["id"]
                }))
        {
            return Err("invalid");
        }
        let mut host = match previous {
            Some(host) if retry != Retry::Edited => self.reconnect(host).await?,
            _ => self.resolve(reference).await?,
        };
        let ssh = match retry {
            Retry::Usual | Retry::Edited => false,
            Retry::Ssh => true,
            Retry::Shell => previous.ok_or("stale")?.card["sshFallback"] == true,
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

    /// An edit can authorize a new route, but it cannot carry a prior
    /// server, attachment or fallback over to that route.
    pub async fn open_retry(
        &self,
        host: Host,
        previous: Option<&sessions::Link>,
        retry: Retry,
    ) -> Result<Arc<sessions::Link>> {
        let previous = previous.filter(|old| {
            retry != Retry::Edited
                || old.host.same_route(&host) && old.host.check_launch(&host.card).is_ok()
        });
        self.open_link(host, previous, retry.plain_reason()).await
    }

    pub async fn open_link(
        &self,
        host: Host,
        previous: Option<&sessions::Link>,
        plain_reason: Option<&str>,
    ) -> Result<Arc<sessions::Link>> {
        match previous {
            Some(old) => {
                // A one-time trust decision has no stored pin. Require the
                // authenticated peer from the failed attempt on this retry.
                if plain_reason == Some("remoteUnsupported") {
                    return self.retry_shell(host, old).await;
                }
                if old.enabled
                    && !old.changed()
                    && old.host.same_route(&host)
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
