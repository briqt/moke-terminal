// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! One batch of files for a terminal, over a connection of its own or the one
//! of the session. Only verified paths may be rolled back.
use super::{
    FileError, LocalRefusal,
    local::{Lane, Opened, Reservation},
    remote::{Connector, Remote, RemoteFile, Stop, WRITE, connect_expecting},
};
use crate::executor::{Owner, Phase, Pools, Work};
use moke_domain::{attachment_candidate, attachment_directory, attachment_name};
use moke_ssh::{HostKeys, SftpAttrs, SshError};
use std::{io::Read, time::Duration};
use tokio::sync::watch;

pub struct Source {
    pub uri: String,
    pub name: Option<String>,
    pub mime: Option<String>,
    pub fallback: String,
}

pub struct Uploaded {
    pub directory: String,
    pub paths: Vec<String>,
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub enum Error {
    Unsafe(String),
    NoName,
    MissingUser,
    File(FileError),
}

impl From<FileError> for Error {
    fn from(error: FileError) -> Self {
        Self::File(error)
    }
}

impl From<SshError> for Error {
    fn from(error: SshError) -> Self {
        Self::File(FileError::operation(error))
    }
}

const CANCELLED: Error = Error::File(FileError::Cancelled);
const UNREADABLE: Error = Error::File(FileError::Local {
    kind: LocalRefusal::Unreadable,
});
const CREATE_EXCLUSIVE: u32 = 2 | 8 | 32;

pub trait Sources: Send + Sync {
    fn open(
        &self,
        uri: &str,
        reservation: Reservation,
    ) -> impl Future<Output = Result<Opened, FileError>> + Send;
    fn finish(&self, resource: u64) -> impl Future<Output = Result<(), FileError>> + Send;
}

/// What was written to a server, until the batch is complete, or a file is
/// gone or no longer known to be the batch's. A lost connection leaves files
/// behind. Whoever uploads next with the same value removes them first.
#[derive(Default)]
pub struct Leftovers {
    /// The server and the folder. The same names mean nothing elsewhere.
    place: Option<(HostKeys, String)>,
    files: Vec<Written>,
}
#[derive(Clone)]
struct Written {
    path: String,
    /// The account it was written as.
    uid: u32,
    /// Its size is between what the server confirmed and what was sent.
    confirmed: u64,
    sent: u64,
}
pub type Left = std::sync::Arc<std::sync::Mutex<Leftovers>>;

pub struct Attachment<'a, C, L> {
    pub owner: Owner,
    pub connector: C,
    pub local: L,
    pub lane: Lane,
    pub pools: &'a Pools,
    pub progress: watch::Sender<u64>,
    pub left: Left,
}

fn private(attrs: &SftpAttrs, kind: u32) -> bool {
    attrs.uid.is_some() && attrs.gid.is_some() && attrs.mode.is_some_and(|m| m & 0o170077 == kind)
}

fn verified_uid(file: &SftpAttrs, directory: &SftpAttrs) -> Option<u32> {
    file.uid.filter(|_| {
        private(file, 0o100000) && private(directory, 0o040000) && file.uid == directory.uid
    })
}

// A path can change after verification. Recheck both names before each
// removal. In doubt the file stays, as somebody may have put it there since.
async fn remove(remote: &impl Remote, directory: &str, file: &Written) -> Result<(), SshError> {
    let owned = |attrs: &SftpAttrs, kind| private(attrs, kind) && attrs.uid == Some(file.uid);
    if !owned(&remote.lstat(directory).await?, 0o040000) {
        return Ok(());
    }
    let attrs = remote.lstat(&file.path).await?;
    let written = file.confirmed..=file.sent;
    if owned(&attrs, 0o100000) && attrs.size.is_some_and(|size| written.contains(&size)) {
        remote.remove(&file.path).await?;
    }
    Ok(())
}

/// A server that does not vouch for the folder makes it unsafe. A connection
/// lost on the way says nothing about it.
fn doubt(directory: &str, error: SshError) -> Error {
    match error {
        SshError::Sftp { .. } => Error::Unsafe(directory.into()),
        error => error.into(),
    }
}

async fn prepare(remote: &impl Remote, directory: &str) -> Result<(), Error> {
    match remote.lstat(directory).await {
        Ok(_) => {}
        Err(SshError::Sftp { status: 2 }) => {
            // A concurrent creator may have won. Always recheck without following links.
            if let Err(error) = remote.mkdir(directory, Some(0o700)).await
                && remote.lstat(directory).await.is_err()
            {
                return Err(error.into());
            }
        }
        Err(error) => return Err(error.into()),
    }
    let attrs = remote.lstat(directory).await;
    if !private(&attrs.map_err(|e| doubt(directory, e))?, 0o040000) {
        return Err(Error::Unsafe(directory.into()));
    }
    Ok(())
}

/// Fills a fast link, and leaves a slow one to the terminal: what is typed
/// waits behind at most one write. `took` is without the round trip, which
/// anything typed needs as well.
fn next_write(size: usize, sent: usize, took: Duration, largest: usize) -> usize {
    if took > Duration::from_millis(300) {
        (size / 2).max(WRITE)
    } else if sent == size && took < Duration::from_millis(125) {
        (size * 2).min(largest)
    } else {
        size
    }
}

impl<C: Connector, L: Sources> Attachment<'_, C, L> {
    fn check(&self) -> Result<(), Error> {
        if self.owner.phase() == Phase::Open {
            Ok(())
        } else {
            Err(CANCELLED)
        }
    }

    /// The batch goes to `server` alone, which may not be known at first. Another
    /// one at the address is sent nothing, also if the host trusts it by now.
    ///
    /// A stop wakes the job even when no network event arrives. Give a pending
    /// write and rollback three seconds on the live connection before dropping it.
    pub async fn upload(
        &self,
        username: &str,
        server: impl Future<Output = Option<HostKeys>>,
        sources: Vec<Source>,
        stopping: impl Future<Output = ()>,
    ) -> Result<Uploaded, Error> {
        let _worker = self.owner.enter().ok_or(CANCELLED)?;
        let upload = self.run(username, server, sources);
        tokio::pin!(upload);
        tokio::select! {
            biased;
            _ = stopping => self.owner.revoke(),
            _ = self.owner.cancelled() => (),
            result = &mut upload => return result,
        }
        let _ = tokio::time::timeout(Duration::from_secs(3), upload).await;
        Err(CANCELLED)
    }

    async fn run(
        &self,
        username: &str,
        server: impl Future<Output = Option<HostKeys>>,
        sources: Vec<Source>,
    ) -> Result<Uploaded, Error> {
        let directory = attachment_directory(username).ok_or(Error::MissingUser)?;
        if sources.is_empty() {
            return Err(UNREADABLE);
        }
        let server = tokio::select! {
            biased;
            _ = self.owner.cancelled() => return Err(CANCELLED),
            server = server => server.ok_or(FileError::Gone)?,
        };
        let stop = Stop::default();
        let remote = connect_expecting(&self.owner, &self.connector, &stop, Some(&server))
            .await
            .map_err(|d| match d.error {
                SshError::OtherHostKey => FileError::OtherServer,
                error => FileError::Connect {
                    error,
                    dial: d.dial,
                },
            })?;
        {
            let mut left = self.left.lock().unwrap();
            let here = |(at, folder): &(HostKeys, String)| {
                at.same_servers(&server) && *folder == directory
            };
            if !left.place.as_ref().is_some_and(here) {
                *left = Leftovers {
                    place: Some((server, directory.clone())),
                    files: Vec::new(),
                };
            }
        }
        prepare(&*remote, &directory).await?;
        self.clean(&*remote, &directory).await?;
        let mut paths = Vec::new();
        for source in sources {
            match self.one(&*remote, &directory, source).await {
                Ok(path) => paths.push(path),
                Err(error) => {
                    if !matches!(error, Error::Unsafe(_)) {
                        let _ = self.clean(&*remote, &directory).await;
                    }
                    return Err(error);
                }
            }
        }
        // They are the user's from now on.
        self.keep(|path| !paths.iter().any(|p| p == path));
        Ok(Uploaded { directory, paths })
    }

    fn keep(&self, known: impl Fn(&str) -> bool) {
        let mut left = self.left.lock().unwrap();
        left.files.retain(|file| known(&file.path));
    }

    /// Removes what the batch wrote, as far as the connection lasts. A file is
    /// forgotten once it is gone or no longer known to be the batch's.
    async fn clean(&self, remote: &C::Remote, directory: &str) -> Result<(), SshError> {
        let left = self.left.lock().unwrap().files.clone();
        for file in left {
            match remove(remote, directory, &file).await {
                Ok(()) | Err(SshError::Sftp { status: 2 }) => self.keep(|path| path != file.path),
                Err(SshError::Sftp { .. }) => (),
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    async fn one(
        &self,
        remote: &C::Remote,
        directory: &str,
        source: Source,
    ) -> Result<String, Error> {
        let name = attachment_name(
            source.name.as_deref(),
            source.mime.as_deref(),
            &source.fallback,
        );
        for index in 0..100 {
            self.check()?;
            let path = format!("{directory}/{}", attachment_candidate(&name, index));
            let file = match remote.open(&path, CREATE_EXCLUSIVE, Some(0o600)).await {
                Ok(file) => file,
                Err(error @ SshError::Sftp { .. }) => match remote.lstat(&path).await {
                    Ok(_) => continue,
                    Err(SshError::Sftp { status: 2 }) => return Err(error.into()),
                    Err(error) => return Err(doubt(directory, error)),
                },
                Err(error) => return Err(error.into()),
            };
            // The file handle tells us the uploading account's uid. Never open
            // the source or unlink by name until this directory is trusted.
            let asked = tokio::time::Instant::now();
            let verified = async {
                let written = file.stat().await?;
                Ok(verified_uid(&written, &remote.lstat(directory).await?))
            };
            let verified = verified.await.map_err(|error| doubt(directory, error));
            let uid = match verified.and_then(|uid| uid.ok_or(Error::Unsafe(directory.into()))) {
                Ok(uid) => uid,
                Err(error) => {
                    let _ = file.close().await;
                    return Err(error);
                }
            };
            let trip = asked.elapsed() / 2;
            // Before anything else can fail or stop.
            self.left.lock().unwrap().files.push(Written {
                path: path.clone(),
                uid,
                confirmed: 0,
                sent: 0,
            });
            let written = self
                .write(&source.uri, &path, &file, remote.largest_write(), trip)
                .await;
            let closed = file.close().await;
            written?;
            closed?;
            self.check()?;
            return Ok(path);
        }
        Err(Error::NoName)
    }

    fn note(&self, path: &str, progress: impl FnOnce(&mut Written)) {
        let mut left = self.left.lock().unwrap();
        if let Some(file) = left.files.iter_mut().rfind(|file| file.path == path) {
            progress(file);
        }
    }

    async fn write(
        &self,
        uri: &str,
        path: &str,
        file: &impl RemoteFile,
        largest: usize,
        trip: Duration,
    ) -> Result<(), Error> {
        self.check()?;
        let reservation = self.lane.reserve(&self.owner)?;
        let opened = tokio::select! {
            biased;
            _ = self.owner.cancelled() => return Err(CANCELLED),
            result = self.local.open(uri, reservation) => match result {
                // The host request also loses its reply on timeout. A real
                // stop revokes this owner in upload before cleanup runs.
                Err(FileError::Cancelled) if self.owner.phase() == Phase::Open => return Err(UNREADABLE),
                other => other?,
            },
        };
        let mut descriptor = opened.descriptor;
        let mut offset = 0;
        let mut buffer = vec![0; WRITE];
        loop {
            self.check()?;
            let permit = self
                .pools
                .acquire(Work::File, &self.owner)
                .await
                .map_err(|_| FileError::Busy)?;
            // A blocked reader keeps both its permit and the root until it actually exits.
            let reading = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                let n = descriptor.file().read(&mut buffer)?;
                if n == 0 {
                    descriptor.close(false)?;
                    Ok(None)
                } else {
                    Ok::<_, std::io::Error>(Some((descriptor, buffer, n)))
                }
            });
            let block = tokio::select! {
                biased;
                _ = self.owner.cancelled() => return Err(CANCELLED),
                result = reading => result.map_err(|_| UNREADABLE)?.map_err(|_| UNREADABLE)?,
            };
            let Some((fd, bytes, n)) = block else { break };
            descriptor = fd;
            buffer = bytes;
            self.check()?;
            let sent = tokio::time::Instant::now();
            let end = offset + n as u64;
            self.note(path, |file| file.sent = end);
            file.write_at(offset, &buffer[..n]).await?;
            self.note(path, |file| file.confirmed = end);
            offset = end;
            self.progress.send_modify(|total| *total += n as u64);
            let took = sent.elapsed().saturating_sub(trip);
            let size = next_write(buffer.len(), n, took, largest);
            buffer.resize(size, 0);
        }
        if opened.adapted {
            tokio::select! {
                biased;
                _ = self.owner.cancelled() => return Err(CANCELLED),
                result = self.local.finish(opened.resource) => result?,
            }
        }
        Ok(())
    }
}

/// Files this process may open itself, by path.
pub struct LocalPaths {
    pub lane: Lane,
}
impl Sources for LocalPaths {
    async fn open(&self, uri: &str, reservation: Reservation) -> Result<Opened, FileError> {
        let path = uri.to_owned();
        // Opening can wait for a sleeping disk or a network share.
        let opened = tokio::task::spawn_blocking(move || {
            let file = std::fs::File::open(path)?;
            let info = file.metadata()?;
            if !info.is_file() {
                return Err(std::io::ErrorKind::IsADirectory.into());
            }
            Ok((file, info.len()))
        });
        let (file, size) = opened
            .await
            .map_err(|_| FileError::Local {
                kind: LocalRefusal::Other,
            })?
            .map_err(|error: std::io::Error| FileError::Local {
                kind: match error.kind() {
                    std::io::ErrorKind::NotFound => LocalRefusal::Missing,
                    std::io::ErrorKind::PermissionDenied => LocalRefusal::Denied,
                    _ => LocalRefusal::Unreadable,
                },
            })?;
        Ok(Opened {
            descriptor: super::local::Descriptor::adopt(
                file.into(),
                reservation,
                self.lane.clone(),
            ),
            resource: 0,
            uri: uri.to_owned(),
            token: 0,
            seekable: true,
            syncable: false,
            adapted: false,
            actual_tree: None,
            size: Some(size),
            modified: None,
        })
    }
    async fn finish(&self, _: u64) -> Result<(), FileError> {
        Ok(())
    }
}

impl Sources for super::local::HostFiles {
    async fn open(&self, uri: &str, reservation: Reservation) -> Result<Opened, FileError> {
        self.receive(
            crate::platform::HostRequest::FileOpen {
                uri: uri.to_owned(),
                mode: super::local::OpenMode::Read,
            },
            reservation,
        )
        .await
    }

    async fn finish(&self, resource: u64) -> Result<(), FileError> {
        use crate::{
            platform::{HostAnswer, HostRequest},
            port::Unanswered,
        };
        let mut result = None;
        loop {
            let request = HostRequest::FileFinish {
                resource,
                ack: result.is_some(),
            };
            match self.port.try_ask(self.root, request).await {
                Err(Unanswered::Closed) => return Err(FileError::Gone),
                Err(Unanswered::Dropped) => continue,
                Err(Unanswered::Refused) => tokio::time::sleep(crate::platform::RETRY).await,
                Ok((answer, _)) => match answer {
                    HostAnswer::Done => {
                        if let Some(kept) = result {
                            return kept;
                        }
                        result = Some(Ok(()));
                    }
                    HostAnswer::Refused { reason } if result.is_none() => {
                        result = Some(Err(FileError::Local { kind: reason }));
                    }
                    _ => {
                        return Err(FileError::Local {
                            kind: LocalRefusal::Other,
                        });
                    }
                },
            }
        }
    }
}

#[cfg(feature = "vt")]
impl Attachment<'_, super::remote::Dialer<super::remote::SshHandshake>, super::local::HostFiles> {
    /// Keep the same owner through the upload, the host command barrier and
    /// the ordered insert.
    pub async fn run_batch(
        self,
        registry: &super::Registry,
        session: crate::control::OperationId,
        expected: Option<crate::rules::Context>,
        sources: Vec<Source>,
    ) -> Result<(Uploaded, bool), Error> {
        use crate::platform::{HostAnswer, HostRequest};
        let _worker = self.owner.enter().ok_or(CANCELLED)?;
        let port = &self.local.port;
        let terminal = port
            .session(session)
            .await
            .ok()
            .flatten()
            .ok_or(CANCELLED)?;
        let username = &self.connector.target.host.endpoint.username;
        let uploaded = self
            .upload(
                username,
                terminal.server_once_ready(),
                sources,
                terminal.stopping(),
            )
            .await?;
        let Some(expected) = expected else {
            return Ok((uploaded, false));
        };
        let Some(claim) = registry.insertion(self.local.root) else {
            return Ok((uploaded, false));
        };
        let settle = async {
            if let Ok((HostAnswer::Settled { insert: true }, _)) =
                port.ask(self.local.root, HostRequest::AttachSettle).await
            {
                let text = moke_domain::attachment_insertion(&uploaded.paths);
                let _ = terminal.attach_insert(text, expected, claim.clone()).await;
            }
        };
        tokio::select! {
            biased;
            _ = self.owner.cancelled() => (),
            _ = terminal.stopping() => (),
            _ = settle => (),
        }
        // Cancellation can beat delivery of the receipt but cannot undo a
        // claim already made by the writer. Close the pending side first.
        claim.withdraw();
        Ok((uploaded, claim.claimed()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        control::OperationId,
        files::{
            Registry,
            fake::{FakeConnector, Fs, Node, bounded},
            local::Descriptor,
            registry::Kind,
        },
    };
    use std::{future::pending, io::Write, sync::Arc};
    use tokio::{runtime::Handle, sync::oneshot};

    struct Input(Lane);
    impl Sources for Input {
        async fn open(&self, uri: &str, reservation: Reservation) -> Result<Opened, FileError> {
            if uri == "denied" {
                return Err(FileError::Local {
                    kind: LocalRefusal::Denied,
                });
            }
            let (read, mut write) = std::io::pipe().unwrap();
            write.write_all(b"data").unwrap();
            Ok(Opened {
                descriptor: Descriptor::adopt(read.into(), reservation, self.0.clone()),
                resource: 1,
                uri: uri.to_owned(),
                token: 0,
                seekable: false,
                syncable: false,
                adapted: uri == "short",
                actual_tree: None,
                size: None,
                modified: None,
            })
        }
        async fn finish(&self, _: u64) -> Result<(), FileError> {
            Err(FileError::Local {
                kind: LocalRefusal::Unreadable,
            })
        }
    }
    fn source(uri: &str) -> Source {
        Source {
            uri: uri.into(),
            name: Some("a".into()),
            mime: None,
            fallback: "item".into(),
        }
    }
    async fn known(target: &str) -> Option<HostKeys> {
        Some(HostKeys {
            target: target.into(),
            jump: None,
        })
    }
    fn batch(fs: &Arc<Fs>, owner: Owner) -> Attachment<'static, FakeConnector, Input> {
        let pools = Box::leak(Box::new(Pools::new(Handle::current(), 1, 2, 1)));
        let lane = Lane::new(pools.cleanup().clone());
        fs.dir("/tmp");
        Attachment {
            owner,
            connector: fs.connector(),
            local: Input(lane.clone()),
            lane,
            pools,
            progress: watch::Sender::new(0),
            left: Left::default(),
        }
    }

    #[test]
    fn only_verified_private_paths_belong_to_the_batch() {
        let file = SftpAttrs {
            mode: Some(0o100600),
            uid: Some(0),
            gid: Some(0),
            size: None,
            mtime: None,
        };
        let dir = SftpAttrs {
            mode: Some(0o040700),
            ..file.clone()
        };
        assert_eq!(verified_uid(&file, &dir), Some(0));
        for unsafe_attrs in [
            SftpAttrs {
                uid: None,
                ..file.clone()
            },
            SftpAttrs {
                gid: None,
                ..file.clone()
            },
            SftpAttrs {
                mode: None,
                ..file.clone()
            },
            SftpAttrs {
                uid: Some(1),
                ..file.clone()
            },
            SftpAttrs {
                mode: Some(0o100640),
                ..file.clone()
            },
            SftpAttrs {
                mode: Some(0o120600),
                ..file.clone()
            },
            dir.clone(),
        ] {
            assert_eq!(verified_uid(&unsafe_attrs, &dir), None);
        }
        for unsafe_dir in [
            SftpAttrs {
                uid: None,
                ..dir.clone()
            },
            SftpAttrs {
                gid: None,
                ..dir.clone()
            },
            SftpAttrs {
                mode: None,
                ..dir.clone()
            },
            SftpAttrs {
                uid: Some(1),
                ..dir.clone()
            },
            SftpAttrs {
                mode: Some(0o040701),
                ..dir.clone()
            },
            SftpAttrs {
                mode: Some(0o120700),
                ..dir.clone()
            },
            file.clone(),
        ] {
            assert_eq!(verified_uid(&file, &unsafe_dir), None);
        }
    }

    #[test]
    fn a_write_grows_on_a_fast_link_and_leaves_a_slow_one_to_the_terminal() {
        const K: usize = 1024;
        let ms = Duration::from_millis;
        for (size, sent, took, expected) in [
            (32 * K, 32 * K, ms(20), 64 * K),
            (512 * K, 512 * K, ms(20), 512 * K),
            // The end of a file says nothing about the link.
            (64 * K, K, ms(1), 64 * K),
            (128 * K, 128 * K, ms(150), 128 * K),
            (128 * K, 128 * K, ms(301), 64 * K),
            (32 * K, 32 * K, ms(900), 32 * K),
        ] {
            assert_eq!(next_write(size, sent, took, 512 * K), expected);
        }
        assert_eq!(next_write(WRITE, WRITE, ms(1), WRITE), WRITE);
    }

    #[tokio::test]
    async fn a_path_opens_only_as_a_readable_file() {
        let pools = Pools::new(Handle::current(), 1, 1, 1);
        let lane = Lane::new(pools.cleanup().clone());
        let local = LocalPaths { lane: lane.clone() };
        let dir = std::env::temp_dir().join(format!("moke-attach-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("\u{56fe} a.png");
        std::fs::write(&file, b"abc").unwrap();
        let open = async |path: &std::path::Path| {
            let reservation = lane.reserve(&Owner::default()).unwrap();
            local.open(path.to_str().unwrap(), reservation).await
        };
        let opened = open(&file).await.unwrap();
        assert_eq!(opened.size, Some(3));
        opened.descriptor.close(false).unwrap();
        let missing = open(&dir.join("gone")).await.err();
        let kind = LocalRefusal::Missing;
        assert_eq!(missing, Some(FileError::Local { kind }));
        // Some systems refuse to open a directory at all.
        assert!(matches!(open(&dir).await, Err(FileError::Local { .. })));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn an_attachment_batch_is_all_or_nothing() {
        bounded(async {
            let fs = Fs::new();
            let job = batch(&fs, Owner::default());
            let result = job
                .upload(
                    "u",
                    known("first"),
                    vec![source("ok"), source("denied")],
                    pending(),
                )
                .await;
            assert_eq!(
                result.err(),
                Some(Error::File(FileError::Local {
                    kind: LocalRefusal::Denied
                }))
            );
            assert_eq!(fs.node("/tmp/moke-terminal-u/a"), None);
            assert_eq!(fs.node("/tmp/moke-terminal-u/a-1"), None);
            assert_eq!(fs.handles(), (2, 2));
            assert_eq!(
                fs.node("/tmp/moke-terminal-u"),
                Some(Node::Dir { mode: 0o700 })
            );
            fs.file("/tmp/moke-terminal-u/a", b"old");
            let result = job
                .upload("u", known("first"), vec![source("ok")], pending())
                .await
                .unwrap();
            assert_eq!(result.paths, ["/tmp/moke-terminal-u/a-1"]);
            assert!(matches!(
                fs.node(&result.paths[0]),
                Some(Node::File { mode: 0o600, .. })
            ));

            let fs = Fs::new();
            let job = batch(&fs, Owner::default());
            // The directory becomes public between opening the second file and checking it.
            fs.stall("close", {
                let fs = fs.clone();
                move || fs.put("/tmp/moke-terminal-u", Node::Dir { mode: 0o755 })
            });
            let result = job
                .upload(
                    "u",
                    known("first"),
                    vec![source("ok"), source("ok")],
                    pending(),
                )
                .await;
            assert_eq!(
                result.err(),
                Some(Error::Unsafe("/tmp/moke-terminal-u".into()))
            );
            assert_eq!(fs.calls("remove"), 0);
            assert_eq!(fs.calls("write"), 1);
            assert_eq!(fs.handles(), (2, 2));
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    async fn rollback_rechecks_the_parent_and_file_after_the_last_close() {
        bounded(async {
            const DIR: &str = "/tmp/moke-terminal-u";
            const PATH: &str = "/tmp/moke-terminal-u/a";
            for (dir, mode) in [
                (
                    Node::Link {
                        target: "/other".into(),
                    },
                    0o600,
                ),
                (Node::Dir { mode: 0o755 }, 0o600),
                (Node::Dir { mode: 0o700 }, 0o644),
            ] {
                let fs = Fs::new();
                let job = batch(&fs, Owner::default());
                let replacement = Node::File {
                    bytes: b"replacement".to_vec(),
                    mode,
                    mtime: 1,
                };
                fs.stall("close", {
                    let fs = fs.clone();
                    let file = replacement.clone();
                    move || {
                        fs.put(DIR, dir);
                        fs.put(PATH, file);
                    }
                });
                let result = job
                    .upload("u", known("first"), vec![source("short")], pending())
                    .await;
                assert_eq!(result.err(), Some(UNREADABLE));
                assert_eq!(fs.handles(), (1, 1));
                assert_eq!(fs.node(PATH), Some(replacement));
                assert_eq!(fs.calls("remove"), 0);
            }
        })
        .await;
    }

    /// The next batch of a terminal, or one that a lost connection broke.
    async fn again(fs: &Arc<Fs>, left: &Left, names: &[&str]) -> Result<Vec<String>, Error> {
        let mut job = batch(fs, Owner::default());
        job.left = left.clone();
        let sources = names.iter().map(|name| Source {
            name: Some((*name).into()),
            ..source("ok")
        });
        let sources = sources.collect();
        let sent = job.upload("u", known("first"), sources, pending()).await;
        sent.map(|sent| sent.paths)
    }

    #[tokio::test(start_paused = true)]
    async fn files_of_a_batch_that_was_dropped_after_three_seconds_are_not_forgotten() {
        bounded(async {
            let fs = Fs::new();
            fs.hold("write");
            let job = batch(&fs, Owner::default());
            let left = job.left.clone();
            let stopping = fs.entered("write", 1);
            let result = job
                .upload("u", known("first"), vec![source("ok")], stopping)
                .await;
            assert_eq!(result.err(), Some(CANCELLED));
            assert!(fs.node("/tmp/moke-terminal-u/a").is_some());
            fs.cut();
            fs.release("write");
            let sent = again(&fs, &left, &["a"]).await;
            assert_eq!(sent.unwrap(), ["/tmp/moke-terminal-u/a"]);
            assert_eq!(fs.node("/tmp/moke-terminal-u/a-1"), None);
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    async fn files_stay_known_until_the_server_confirms_that_they_are_gone() {
        bounded(async {
            let fs = Fs::new();
            let cut = |op, count| {
                let line = fs.clone();
                fs.after(op, count, move || line.cut());
            };
            fs.dir("/tmp");
            let names = ["a", "b"];
            let left = Left::default();
            cut("write", 1);
            assert!(again(&fs, &left, &names).await.is_err());
            // The connection is lost once more while the first one is removed,
            // and then after it was.
            for count in [0, 1] {
                cut("remove", count);
                assert!(again(&fs, &left, &names).await.is_err());
            }
            // A file which somebody put at a freed name since is not the batch's.
            fs.file("/tmp/moke-terminal-u/a", b"other");
            let sent = again(&fs, &left, &names).await.unwrap();
            assert_eq!(sent, ["/tmp/moke-terminal-u/a-1", "/tmp/moke-terminal-u/b"]);
            let paths = fs.paths();
            let there = paths
                .iter()
                .filter(|p| p.starts_with("/tmp/moke-terminal-u/"));
            assert_eq!(there.count(), 3);
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_file_that_took_the_name_of_a_left_one_is_never_removed() {
        bounded(async {
            const PATH: &str = "/tmp/moke-terminal-u/a";
            let private = |bytes: &[u8], mode| Node::File {
                bytes: bytes.to_vec(),
                mode,
                mtime: 1,
            };
            // Four bytes are written, and confirmed only if the connection
            // lasts until the file is closed.
            for (cut, sizes, others) in [
                ("write", vec![0, 1, 4], vec![5, 100]),
                ("close", vec![4], vec![0, 3, 5]),
            ] {
                for (size, ours) in sizes
                    .iter()
                    .map(|n| (*n, true))
                    .chain(others.iter().map(|n| (*n, false)))
                {
                    let fs = Fs::new();
                    let line = fs.clone();
                    fs.stall(cut, move || line.cut());
                    let left = Left::default();
                    fs.dir("/tmp");
                    assert!(again(&fs, &left, &["a"]).await.is_err());
                    let there = private(&vec![b'x'; size], 0o600);
                    fs.put(PATH, there.clone());
                    let name = if ours {
                        PATH.into()
                    } else {
                        format!("{PATH}-1")
                    };
                    assert_eq!(again(&fs, &left, &["a"]).await.unwrap(), [name]);
                    let kept = fs.node(PATH) == Some(there);
                    assert_eq!(kept, !ours, "{cut} {size}");
                }
            }
            // Once it was somebody else's, it does not become the batch's
            // again, whatever it looks like later.
            let fs = Fs::new();
            let line = fs.clone();
            fs.stall("close", move || line.cut());
            let left = Left::default();
            fs.dir("/tmp");
            assert!(again(&fs, &left, &["a"]).await.is_err());
            fs.put(PATH, private(b"data", 0o644));
            again(&fs, &left, &["b"]).await.unwrap();
            fs.put(PATH, private(b"data", 0o600));
            again(&fs, &left, &["c"]).await.unwrap();
            assert_eq!(fs.node(PATH), Some(private(b"data", 0o600)));
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    async fn files_left_in_one_folder_say_nothing_about_another() {
        bounded(async {
            const PATH: &str = "/tmp/moke-terminal-u/a";
            let fs = Fs::new();
            let line = fs.clone();
            fs.stall("close", move || line.cut());
            let left = Left::default();
            fs.dir("/tmp");
            assert!(again(&fs, &left, &["a"]).await.is_err());
            // Another name of the same account has a folder of its own.
            let mut job = batch(&fs, Owner::default());
            job.left = left.clone();
            let sent = job.upload("v", known("first"), vec![source("ok")], pending());
            assert_eq!(sent.await.unwrap().paths, ["/tmp/moke-terminal-v/a"]);
            assert!(fs.node(PATH).is_some());
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    async fn files_of_the_same_name_on_another_server_are_not_those_left_behind() {
        bounded(async {
            const PATH: &str = "/tmp/moke-terminal-u/a";
            let fs = Fs::new();
            let line = fs.clone();
            fs.stall("write", move || line.cut());
            let left = Left::default();
            fs.dir("/tmp");
            assert!(again(&fs, &left, &["a"]).await.is_err());
            assert!(fs.node(PATH).is_some());
            // Another one answers for the host, with a file of that name and
            // of a size that was sent.
            let theirs = Node::File {
                bytes: b"them".to_vec(),
                mode: 0o600,
                mtime: 1,
            };
            fs.put(PATH, theirs.clone());
            fs.host_keys(known("second").await.unwrap());
            let mut job = batch(&fs, Owner::default());
            job.left = left.clone();
            let sent = job.upload("u", known("second"), vec![source("ok")], pending());
            assert_eq!(sent.await.unwrap().paths, ["/tmp/moke-terminal-u/a-1"]);
            assert_eq!(fs.node(PATH), Some(theirs));
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_connection_lost_before_the_check_says_nothing_of_the_folder() {
        bounded(async {
            let fs = Fs::new();
            let line = fs.clone();
            fs.after("fstat", 1, move || line.cut());
            let job = batch(&fs, Owner::default());
            let left = job.left.clone();
            let sources = vec![source("ok"), source("ok")];
            let result = job.upload("u", known("first"), sources, pending()).await;
            assert_eq!(result.err(), Some(crate::files::fake::reset().into()));
            // The first of them is still the batch's to remove.
            assert_eq!(left.lock().unwrap().files.len(), 1);
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    async fn an_adapted_source_that_fails_midway_is_never_a_success() {
        bounded(async {
            let fs = Fs::new();
            let job = batch(&fs, Owner::default());
            let result = job
                .upload("u", known("first"), vec![source("short")], pending())
                .await;
            assert_eq!(result.err(), Some(UNREADABLE));
            assert_eq!(fs.calls("write"), 1);
            assert_eq!(fs.node("/tmp/moke-terminal-u/a"), None);
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_source_open_timeout_is_unreadable_unless_cancelled() {
        use crate::{
            control::Notice,
            files::local::HostFiles,
            platform::HostRequest,
            port::{Port, TestClock},
        };
        use tokio::time::{Instant, timeout};

        timeout(Duration::from_secs(320), async {
            for cancel in [true, false] {
                let fs = Fs::new();
                let owner = Owner::default();
                let job = batch(&fs, owner.clone());
                let start = Instant::now();
                let port = Port::start(&Handle::current(), 1, Arc::new(TestClock(start)));
                let job = Attachment {
                    local: HostFiles {
                        port: port.clone(),
                        root: OperationId {
                            instance: 1,
                            serial: 2,
                        },
                        lane: job.lane.clone(),
                    },
                    owner: job.owner,
                    connector: job.connector,
                    lane: job.lane,
                    pools: job.pools,
                    progress: job.progress,
                    left: job.left,
                };
                let worker = tokio::spawn(async move {
                    job.upload("u", known("first"), vec![source("item")], pending())
                        .await
                        .err()
                });
                let batch = port.next_control().await.unwrap();
                let Notice::Request { id, .. } = batch.items[0] else {
                    panic!("expected a source request");
                };
                assert!(matches!(
                    port.host_request(id).await.unwrap(),
                    Some((HostRequest::FileOpen { .. }, _))
                ));
                assert!(port.ack(1, batch.sequence).await.unwrap());
                // Acknowledge delivery but never answer the open.
                if cancel {
                    owner.revoke();
                    assert_eq!(worker.await.unwrap(), Some(CANCELLED));
                } else {
                    assert_eq!(worker.await.unwrap(), Some(UNREADABLE));
                    assert_eq!(owner.phase(), Phase::Open);
                    assert!(start.elapsed() >= Duration::from_secs(300));
                }
                assert_eq!(fs.node("/tmp/moke-terminal-u/a"), None);
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_batch_goes_only_to_the_server_its_terminal_is_with() {
        bounded(async {
            // Whoever else is at the address is sent nothing.
            let fs = Fs::new();
            let job = batch(&fs, Owner::default());
            let paths = fs.paths();
            let other = job.upload("u", known("second"), vec![source("ok")], pending());
            assert_eq!(other.await.err(), Some(Error::File(FileError::OtherServer)));
            assert_eq!((fs.connections(), fs.paths()), (0, paths));

            // Which one it is with may not be known yet.
            let fs = Fs::new();
            let job = batch(&fs, Owner::default());
            let (shown, server) = oneshot::channel();
            let server = async { known(server.await.unwrap()).await };
            let sources = vec![source("ok")];
            let (result, ()) = tokio::join!(job.upload("u", server, sources, pending()), async {
                tokio::task::yield_now().await;
                assert_eq!(fs.calls("connect"), 0);
                shown.send("first").unwrap();
            });
            assert_eq!(result.unwrap().paths, ["/tmp/moke-terminal-u/a"]);

            // It never becomes known, or the batch is stopped before.
            for stop in [false, true] {
                let fs = Fs::new();
                let owner = Owner::default();
                let job = batch(&fs, owner.clone());
                let started = tokio::time::Instant::now();
                let sources = vec![source("ok")];
                let error = if stop {
                    let stopping = tokio::task::yield_now();
                    job.upload("u", pending(), sources, stopping).await
                } else {
                    job.upload("u", async { None }, sources, pending()).await
                };
                let expected = if stop {
                    FileError::Cancelled
                } else {
                    FileError::Gone
                };
                assert_eq!(error.err(), Some(Error::File(expected)));
                assert_eq!(started.elapsed(), Duration::ZERO);
                assert_eq!(fs.calls("connect"), 0);
            }
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_closing_session_wakes_a_stuck_batch_and_aborts_at_three_seconds() {
        bounded(async {
            let files = Registry::default();
            let root = OperationId {
                instance: 1,
                serial: 2,
            };
            for op in ["connect", "write"] {
                let fs = Fs::new();
                fs.hold(op);
                let owner = files
                    .admit(root, Kind::Attachment { session: None }, None)
                    .unwrap();
                let job = batch(&fs, owner.clone());
                let (stop, stopped) = oneshot::channel();
                let worker = tokio::spawn(async move {
                    job.upload("u", known("first"), vec![source("ok")], async {
                        stopped.await.unwrap()
                    })
                    .await
                    .err()
                });
                fs.entered(op, 1).await;
                stop.send(()).unwrap();
                owner.cancelled().await;
                let started = tokio::time::Instant::now();
                assert_eq!(worker.await.unwrap(), Some(CANCELLED));
                assert_eq!(started.elapsed(), Duration::from_secs(3));
                assert_eq!(fs.aborts(), usize::from(op == "write"));
                assert!(files.drain(root).await);
                assert!(files.is_empty());
            }
        })
        .await;
    }
}
