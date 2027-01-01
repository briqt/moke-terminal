// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! One serial worker per file panel. Keep sorting, filtering, comparing
//! snapshots and encoding their rows off the terminal's input loop.
use crate::disk::{Directory, Item};
use moke_app::files::{Browser, Identity};
use std::sync::mpsc;
use tokio::sync::oneshot;

pub type Model = Browser<Directory, Identity<Item>>;
type Command = Box<dyn FnOnce(&mut Model) + Send>;

pub struct Panel(mpsc::Sender<Command>);

impl Panel {
    pub fn start() -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel::<Command>();
        std::thread::Builder::new()
            .name("file-panel".into())
            .spawn(move || {
                let mut browser = Model::default();
                for command in rx {
                    command(&mut browser);
                }
            })?;
        Ok(Self(tx))
    }

    /// Do not wait on this receiver in the keyboard loop. Keep final
    /// receipts in the same order as listing and interaction changes.
    pub fn submit<T: Send + 'static>(
        &self,
        apply: impl FnOnce(&mut Model) -> T + Send + 'static,
    ) -> Result<oneshot::Receiver<T>, &'static str> {
        let (tx, rx) = oneshot::channel();
        self.0
            .send(Box::new(move |browser| {
                let _ = tx.send(apply(browser));
            }))
            .map_err(|_| "files.requestEnded")?;
        Ok(rx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moke_app::files::{Binding, Link};
    use moke_kernel::{control::OperationId, files::page};
    use std::time::{Duration, Instant};

    #[test]
    fn a_busy_panel_cannot_block_or_reorder_host_commands() {
        let panel = Panel::start().unwrap();
        let (send, wait) = mpsc::channel();
        let (sent, received) = mpsc::channel();
        let origin = std::thread::current().id();
        let _first = panel
            .submit(move |browser| {
                assert_ne!(std::thread::current().id(), origin);
                wait.recv_timeout(Duration::from_secs(5)).unwrap();
                browser.session(1, Binding::Telnet, Duration::ZERO);
            })
            .unwrap();
        let _second = panel
            .submit(move |browser| sent.send(browser.binding(1).cloned()).unwrap())
            .unwrap();
        send.send(()).unwrap();
        assert_eq!(
            received.recv_timeout(Duration::from_secs(5)).unwrap(),
            Some(Binding::Telnet)
        );
    }

    #[test]
    #[ignore = "measure the host submission separately from worker processing"]
    fn remote_listing_timings() {
        let panel = Panel::start().unwrap();
        for count in [10_000, 50_000] {
            for refresh in [false, true] {
                let listing = page::Listing {
                    directory: page::Directory {
                        path: "/d".into(),
                        own: "/d".into(),
                        leads: Some("/d".into()),
                    },
                    server: moke_ssh::HostKeys {
                        target: "key".into(),
                        jump: None,
                    },
                    entries: (0..count)
                        .map(|i| {
                            let name = format!("file-{}.txt", i * 16381 % count);
                            page::Entry {
                                path: format!("/d/{name}"),
                                name,
                                is_dir: false,
                                is_link: false,
                                size: 3,
                                mtime: 4,
                                permissions: String::new(),
                                mode: Some(0o100644),
                            }
                        })
                        .collect(),
                };
                let (tx, rx) = mpsc::channel();
                let start = Instant::now();
                let _reply = panel
                    .submit(move |b| {
                        let pane = count as u64;
                        b.session(
                            pane,
                            Binding::Remote {
                                host: "h".into(),
                                link: Link::Ready(OperationId {
                                    instance: 1,
                                    serial: 1,
                                }),
                            },
                            Duration::ZERO,
                        );
                        if refresh {
                            b.refresh_now(pane, Duration::ZERO);
                        } else {
                            b.show(None, Duration::ZERO);
                            b.show(Some(pane), Duration::ZERO);
                        }
                        let scope = b.visible().unwrap();
                        let result = b.remote_listing(scope, listing, Duration::ZERO);
                        assert_eq!(b.listing(scope).unwrap().rows().len(), count);
                        tx.send((result.len(), start.elapsed())).unwrap();
                    })
                    .unwrap();
                let elapsed = start.elapsed();
                let (events, worker) = rx.recv_timeout(Duration::from_secs(20)).unwrap();
                println!(
                    "{count} refresh={refresh}: submit {elapsed:?}, result {worker:?}, {events} events"
                );
            }
        }
    }
}
