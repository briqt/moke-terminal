// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Exactly one reader acknowledges the process control stream. Each terminal
//! consumes only its own mailbox, including requests from its child operations.
use moke_kernel::{
    Kernel,
    control::{Notice, OperationId},
    port::Port,
};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
};
use tokio::sync::watch;

#[derive(Default)]
struct Routes {
    parent: HashMap<OperationId, u64>,
    mail: HashMap<u64, VecDeque<Notice>>,
}
impl Routes {
    fn deliver(&mut self, item: Notice) {
        let serial = match item {
            Notice::Tmux { .. } => 0,
            Notice::Request { id, source } => {
                self.parent.insert(id.owner, source);
                source
            }
            Notice::Interrupt { id } | Notice::Handoff { id, .. } | Notice::Release { id, .. } => {
                self.parent
                    .get(&id.owner)
                    .copied()
                    .unwrap_or(id.owner.serial)
            }
            Notice::Result { op, .. } => self.parent.get(&op).copied().unwrap_or(op.serial),
            Notice::Terminal { op, .. } => self.parent.remove(&op).unwrap_or(op.serial),
        };
        self.mail.entry(serial).or_default().push_back(item);
    }
}

pub struct Desktop {
    pub kernel: Kernel,
    routes: Arc<Mutex<Routes>>,
    progress: watch::Receiver<u64>,
    reader: tokio::task::JoinHandle<()>,
}
impl Desktop {
    pub fn new() -> Self {
        let kernel = Kernel::new();
        let (tick, progress) = watch::channel(0);
        let routes = Arc::new(Mutex::new(Routes::default()));
        let reader = kernel
            .handle()
            .spawn(drain(kernel.port.clone(), routes.clone(), tick));
        Self {
            kernel,
            routes,
            progress,
            reader,
        }
    }
    pub async fn next(&self, owner: OperationId) -> Option<Notice> {
        if owner.instance != self.port.instance() {
            return None;
        }
        let mut changed = self.progress.clone();
        loop {
            changed.borrow_and_update();
            {
                let mut routes = self.routes.lock().unwrap();
                if let Some(inbox) = routes.mail.get_mut(&owner.serial)
                    && let Some(item) = inbox.pop_front()
                {
                    if inbox.is_empty() {
                        routes.mail.remove(&owner.serial);
                    }
                    return Some(item);
                }
            }
            changed.changed().await.ok()?;
        }
    }
}
impl std::ops::Deref for Desktop {
    type Target = Kernel;
    fn deref(&self) -> &Kernel {
        &self.kernel
    }
}
impl Drop for Desktop {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

async fn drain(port: Port, routes: Arc<Mutex<Routes>>, tick: watch::Sender<u64>) {
    while let Ok(batch) = port.next_control().await {
        // The batch owns the notices until the ACK finishes. Publishing a
        // Terminal earlier could let its recipient dispose an unacked owner.
        if port.ack(batch.instance, batch.sequence).await != Ok(true) {
            break;
        }
        let mut table = routes.lock().unwrap();
        for item in batch.items {
            table.deliver(item);
        }
        drop(table);
        tick.send_replace(batch.sequence);
    }
}
