// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::sync::atomic::AtomicU64;

impl Hub {
    pub(super) async fn transport(&mut self, kernel: &Kernel, job: &Job) -> Result<Option<Value>> {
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
        Ok(None)
    }
}
