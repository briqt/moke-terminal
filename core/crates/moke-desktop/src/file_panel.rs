// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! One serial worker per file panel. Keep sorting, filtering, comparing
//! snapshots and encoding their rows off the terminal's input loop.
mod changes;
mod command;
mod downloads;
mod events;
pub mod host;
pub mod presentation;
mod preview;
mod remote;
mod transfers;
pub use remote::{export, remote_preview};
mod native;
mod receipts;
mod worker;
pub use native::{NativeRequest, NativeResult};
pub use worker::{Job, Panel, Receipt};
mod window;
pub use changes::{local_change, remote_change};
use receipts::Pending;
#[cfg(test)]
mod fixtures;

use crate::{
    disk::{self, Directory, Item},
    message::{self, files as text},
    protocol::{Events, Wake},
};
use moke_app::files::{self, *};
use moke_domain::{EntryKind, local_shell::PasteShell, split::PaneId};
use moke_kernel::files::{FileError, Registry, page};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, LazyLock, mpsc},
    time::{Duration, Instant},
};
pub use transfers::{Application, Updates, inspect};
use window::Window;

type Result<T> = std::result::Result<T, &'static str>;
const INVALID: &str = "invalid";
const STALE: &str = "files.stale";
pub type Model = Browser<Directory, Identity<Item>>;
pub type Selected = File<Directory, Identity<Item>>;
pub type Mutation = Request<Directory, Identity<Item>>;
type BatchStep = Step<Directory, Identity<Item>>;

pub fn enabled() -> bool {
    static ENABLED: LazyLock<bool> = LazyLock::new(|| {
        std::env::var_os("MOKE_FILES").as_deref() == Some(std::ffi::OsStr::new("1"))
    });
    *ENABLED
}

/// Only Command is sourced from UI JSON. Session, visibility, native grants
/// and the evidence returned by disk or network workers come from the host.
pub enum Input {
    Session {
        pane: PaneId,
        binding: Binding,
        label: String,
        home: Option<String>,
        shell: Option<PasteShell>,
        connection: Option<Box<Connection>>,
    },
    Drop {
        scope: Scope,
        into: Option<Key>,
        sources: Vec<Source>,
    },
    Show(Option<PaneId>),
    Remove(PaneId),
    Terminal {
        pane: PaneId,
        binding: Binding,
        path: Option<Path>,
    },
    Refresh(PaneId),
    Language(bool),
    Command {
        id: u64,
        view: PaneId,
        args: Value,
    },
    Local(Scope, disk::Update),
    Remote(Scope, std::result::Result<page::Listing, FileError>),
    FailedRead(Scope, &'static str),
    Reply(u64, Reply),
    Timeout(u64),
    Transfers(Arc<[TransferEvent]>),
    FolderQuestion {
        pane: PaneId,
        id: String,
        question: Question,
        answer: tokio::sync::oneshot::Sender<Decision>,
    },
    EndFolderQuestion(String),
    Wake,
}

pub enum Reply {
    Discarded(moke_kernel::files::queue::Discarded),
    Change(Answer),
    Trash(Trash),
    Verified(disk::Result<disk::Presence>),
    Preview(Result<Sample>),
    Stored { token: u64, changed: bool },
    Export(Result<u64>),
    Native(Result<()>),
    Sources(Result<Vec<Source>>),
    Destination(Result<String>),
    Child(Result<page::Listing>),
    Inspected(Result<HashMap<String, Option<moke_ssh::SftpAttrs>>>),
}

pub enum Trash {
    Reported,
    Unavailable,
    Cancelled,
    Refused(disk::Error),
}

pub struct Source {
    pub path: PathBuf,
    /// The source reference for remote uploads, obtained by the host.
    pub grant: Option<String>,
    pub directory: bool,
}

/// Requests contain the original objects. A native shell never chooses
/// the input destination, the server or the target of a pending question.
pub enum Work {
    Folder(Box<folders::Run>),
    ForgetFolder(String),
    CleanAbandoned,
    Unavailable,
    Discard {
        id: u64,
        run: u64,
        task: String,
    },
    Read {
        scope: Scope,
        binding: Binding,
        path: Path,
        previous: Option<Directory>,
    },
    CancelRead(Scope),
    /// All mutations for a removed pane have a terminal receipt. The
    /// session owner still waits for its kernel transfers to drain.
    Retired(PaneId),
    Mutate(Box<Mutation>),
    Trash {
        pane: PaneId,
        id: u64,
        item: Item,
    },
    VerifyTrash {
        id: u64,
        item: Item,
    },
    Cancel(u64),
    Native {
        id: u64,
        pane: PaneId,
        binding: Binding,
        action: Native,
    },
    Preview {
        id: u64,
        file: Box<Selected>,
        offset: u64,
        limit: usize,
        image: bool,
        confirmed: bool,
    },
    Export {
        id: u64,
        file: Box<Selected>,
        name: String,
    },
    Release(u64),
    Child {
        id: u64,
        pane: PaneId,
        path: String,
        server: moke_ssh::HostKeys,
        session: moke_kernel::control::OperationId,
    },
    Inspect {
        id: u64,
        pane: PaneId,
        session: moke_kernel::control::OperationId,
        directory: page::Directory,
        server: moke_ssh::HostKeys,
        names: Vec<String>,
    },
}

pub enum Native {
    Copy(String),
    Insert(String),
    Open(Item, Option<u64>),
    Reveal(PathBuf),
    Launch(u64, Option<u64>),
    ChooseSources,
    ChooseFolders,
    ChooseDirectory,
    SaveAs(String),
}

/// Invoke publish on the serial panel worker. Only the returned requests
/// and next wake time need to cross back to the host loop.
#[derive(Default)]
pub struct Delivery {
    events: Vec<(PaneId, Value)>,
    completed: Option<(u64, Result<()>)>,
    work: Vec<Work>,
    receipts: Vec<Option<Receipt>>,
    pub deadline: Option<Instant>,
}
impl Delivery {
    pub fn publish<W: Wake>(self, events: &Events<W>) -> (Vec<Job>, Option<Instant>) {
        for (pane, value) in self.events {
            events.notify(pane, "files", value);
        }
        if let Some((id, result)) = self.completed {
            events.finish(id, result);
        }
        debug_assert_eq!(self.work.len(), self.receipts.len());
        let jobs = self
            .work
            .into_iter()
            .zip(self.receipts)
            .map(|(work, receipt)| Job { work, receipt })
            .collect();
        (jobs, self.deadline)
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
        let panel = Panel::spawn(
            Application::new(Arc::new(Registry::default()), 1),
            false,
            |_| {},
        )
        .unwrap();
        let (send, wait) = mpsc::channel();
        let (sent, received) = mpsc::channel();
        let origin = std::thread::current().id();
        let _first = panel
            .probe(move |browser| {
                assert_ne!(std::thread::current().id(), origin);
                wait.recv_timeout(Duration::from_secs(5)).unwrap();
                browser.session(1, Binding::Telnet, Duration::ZERO);
            })
            .unwrap();
        let _second = panel
            .probe(move |browser| sent.send(browser.binding(1).cloned()).unwrap())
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
        let panel = Panel::spawn(
            Application::new(Arc::new(Registry::default()), 1),
            false,
            |_| {},
        )
        .unwrap();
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
                    .probe(move |b| {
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
