// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Attach a single control reader to the desktop services.
use crate::network::Networks;
use crate::reader::Control;
pub use crate::reader::{Inbox, Store};
use crate::remote::{
    Catalog, Login, Result,
    sessions::{Link, Sessions},
};
use moke_kernel::{
    Kernel,
    control::OperationId,
    session::{Seed, Session},
};
use std::sync::Arc;

mod files;

pub struct Desktop {
    transfers: Option<Arc<moke_kernel::files::transfer::Transfers>>,
    pub(crate) control: Control,
    pub kernel: Kernel,
    pub networks: Arc<Networks>,
    pub catalog: Arc<Catalog>,
    pub sessions: Arc<Sessions>,
}
impl Desktop {
    /// Bind one catalog and one lazy storage adapter to this kernel.
    /// Opening and using the adapter both run on blocking workers.
    pub fn new(
        open_catalog: impl FnOnce(&Kernel) -> Arc<Catalog>,
        open_store: impl Fn() -> Option<Store> + Send + Sync + 'static,
    ) -> Self {
        let kernel = Control::kernel();
        let catalog = open_catalog(&kernel);
        let networks = Networks::new(&kernel);
        let sessions = Sessions::new(kernel.port.clone(), catalog.clone());
        let replies = networks.clone();
        let stop = networks.clone();
        let control = Control::start(
            &kernel,
            catalog.shared(),
            sessions.clone(),
            open_store,
            move |source, call, until| {
                let networks = replies.clone();
                Box::pin(async move { networks.answer(source, call, until).await })
            },
            move || stop.terminate(),
        );
        Self {
            transfers: None,
            control,
            kernel,
            networks,
            catalog,
            sessions,
        }
    }
    pub async fn finish_guards(&self) {
        self.control.finish_guards().await
    }
    pub fn shutdown(self, deadline: tokio::time::Instant) {
        // The control reader and store must outlive the final receipts.
        // For a host that did not finish them before closing the catalog.
        if self.transfers.is_some() {
            self.kernel.handle().block_on(async {
                let _ = tokio::time::timeout_at(deadline, self.finish_files()).await;
            });
        }
        drop(self.control);
        self.kernel
            .shutdown_timeout(deadline.saturating_duration_since(tokio::time::Instant::now()));
    }
    pub fn register(&self, login: Arc<Login>) {
        self.control.register(login)
    }
    pub fn unregister(&self, attempt: u64) {
        self.control.unregister(attempt)
    }
    pub fn finish_login(&self, attempt: u64) {
        self.control.finish_login(attempt)
    }
    pub fn listen(&self, owner: OperationId) -> Option<Inbox> {
        self.control.listen(owner)
    }
    pub async fn transport_event<'a>(
        &self,
        resumed: bool,
        sessions: impl Iterator<Item = (&'a Arc<Login>, &'a Session)>,
    ) -> Result<()> {
        self.control
            .transport_event(&self.kernel, resumed, sessions)
            .await
    }
    pub async fn open_remote(&self, login: Arc<Login>, link: &Link, seed: Seed) -> Result<Session> {
        self.control
            .open_remote(&self.kernel, login, link, seed)
            .await
    }
}
impl std::ops::Deref for Desktop {
    type Target = Kernel;
    fn deref(&self) -> &Kernel {
        &self.kernel
    }
}
