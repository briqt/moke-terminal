// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::{
    protocol::Op,
    remote::{Catalog, InputText},
};

/// The two native hosts deliver secrets separately from the editable fields.
pub struct Command<'a> {
    pub op: Op,
    pub args: &'a Value,
    pub secret: Option<InputText>,
    pub cancelled: &'a AtomicBool,
}

impl Networks {
    pub async fn command(
        &self,
        catalog: &Catalog,
        command: Command<'_>,
        deadline: tokio::time::Instant,
        setup: impl FnOnce() -> io::Result<Options> + Send + 'static,
    ) -> Result<Value> {
        let Command {
            op,
            args,
            secret,
            cancelled,
        } = command;
        if cancelled.load(Ordering::Acquire) {
            return Err("cancelled");
        }
        if op == Op::NetworkOpen {
            return self.open(setup).await.map(|()| json!({}));
        }
        if matches!(
            op,
            Op::NetworkDevices | Op::NetworkSave | Op::NetworkDelete | Op::NetworkLogout
        ) || op == Op::NetworkWatch && args["on"] == true
        {
            self.ensure(setup).await?;
            if cancelled.load(Ordering::Acquire) {
                return Err("cancelled");
            }
        }
        match op {
            Op::NetworkClose => self.close(deadline).await.map(|()| json!({})),
            Op::NetworkStatus => self.status().await,
            Op::NetworkList => catalog.network_list().await,
            Op::NetworkSave => {
                catalog
                    .save_network(&self.active()?, args, secret.unwrap_or_default(), cancelled)
                    .await
            }
            Op::NetworkDelete | Op::NetworkLogout => {
                self.active()?;
                catalog
                    .retire_network(args, op == Op::NetworkLogout, cancelled)
                    .await
            }
            _ => operation(self, op, args).await,
        }
    }

    pub fn revoked(&self, host: &crate::remote::Host) -> bool {
        host.target.network.as_ref().is_some_and(|route| {
            self.cuts
                .borrow()
                .get(&route.id)
                .is_some_and(|epoch| host.epoch < *epoch)
        })
    }
}

async fn operation(networks: &Networks, op: Op, args: &Value) -> Result<Value> {
    let network = networks.active()?;
    if op == Op::NetworkWatch {
        network.watch(args["on"] == true).await;
        return Ok(json!({}));
    }
    let id = args["id"].as_str().ok_or("invalid")?;
    match op {
        Op::NetworkDevices => {
            let devices = network.devices(id).await.map_err(|e| e.as_str())?;
            Ok(
                json!({"items":devices.iter().map(|d|json!({"id":d.id,"name":d.name(),"address":d.address(),"online":d.online,"os":d.os})).collect::<Vec<_>>()}),
            )
        }
        Op::NetworkLoginUrl => {
            let url = network
                .login_url(
                    id,
                    args["attempt"].as_u64().ok_or("invalid")?,
                    args["auto"] == true,
                )
                .await;
            Ok(json!({"url":url}))
        }
        Op::NetworkCancel => {
            network.cancel_attempt(id, args["attempt"].as_u64().ok_or("invalid")?);
            Ok(json!({}))
        }
        _ => Err("invalid"),
    }
}
