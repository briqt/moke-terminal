// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::sync::atomic::AtomicU64;

impl Hub {
    pub(super) fn login_control(&self, job: Job) -> Result<()> {
        let view = self
            .views
            .iter()
            .find(|v| v.id == job.view && !v.removed && v.expires.is_none() && v.phase == "ready")
            .ok_or("stale")?;
        let login = view
            .login
            .as_ref()
            .filter(|l| job.args["attempt"] == l.attempt && l.host.uses_mosh())
            .ok_or("stale")?
            .clone();
        let session = view.shell.as_ref().ok_or("closed")?.session.clone();
        let shared = self.shared.clone();
        tokio::spawn(async move {
            let result = login.login_control(&session, job.id, job.cancel).await;
            shared.events.finish(job.id, result);
        });
        Ok(())
    }

    pub(super) async fn transport(&mut self, kernel: &Kernel, job: &Job) -> Result<()> {
        if job.cancel.load(Ordering::Acquire) {
            return Err("cancelled");
        }
        if job.op == Op::TelnetCoding {
            let view = self
                .views
                .iter_mut()
                .find(|v| v.id == job.view && !v.removed)
                .ok_or("missing")?;
            let login = view
                .login
                .as_ref()
                .filter(|l| job.args["attempt"] == l.attempt)
                .ok_or("stale")?;
            let shell = view.shell.as_ref().ok_or("closed")?;
            let coding = login.host.telnet_coding(&job.args)?;
            shell.session.configure(Arc::new(coding));
            view.item["telnetCharset"] = job.args["telnetCharset"].clone();
            view.item["telnetBackspace"] = job.args["telnetBackspace"].clone();
            view.status.changed = true;
        } else {
            static EPOCH: AtomicU64 = AtomicU64::new(1);
            let resumed = job.args["kind"] == "resume";
            let epoch = EPOCH.fetch_add(1, Ordering::Relaxed);
            if resumed {
                kernel.port.resume().await.map_err(|_| "closed")?;
            }
            for view in &self.views {
                let Some(login) = view.login.as_ref().filter(|l| l.host.uses_mosh()) else {
                    continue;
                };
                let Some(shell) = &view.shell else { continue };
                if resumed {
                    login.resumed(&shell.session, epoch);
                } else {
                    shell.session.path_changed();
                }
            }
        }
        Ok(())
    }
}

#[test]
fn network_notifications_finish_their_commands() {
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        let (draw, _frames) = watch::channel(None);
        let mut hub = Hub::new(Shared::new(Wake(0)), draw);
        for (id, kind) in [(1, "path"), (2, "resume")] {
            let cancel = hub.shared.events.accept(id).unwrap();
            hub.message(
                &kernel,
                Message::Command(0, id, Op::TransportEvent, cancel, json!({"kind":kind})),
            )
            .await;
            let events = crate::tests::drain(&hub.shared.events);
            assert!(events.iter().any(|e| e["id"] == id && e["status"] == "ok"));
        }
        hub.close(&kernel).await;
    })
}
