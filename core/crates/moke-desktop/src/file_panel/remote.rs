// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Pass the key of the selected server on every read, including a second
//! read when the file grew across the text limit.
use super::*;
use moke_kernel::control::OperationId;
use moke_ssh::HostKeys;

fn origin(file: &Selected, session: OperationId) -> Result<(String, HostKeys)> {
    let Binding::Remote {
        link: Link::Ready(original),
        ..
    } = &file.binding
    else {
        return Err(STALE);
    };
    let files::Directory::Remote { directory, server } = &file.directory else {
        return Err(STALE);
    };
    if *original != session {
        return Err(STALE);
    }
    let name = file.item.name.to_str().ok_or(STALE)?;
    Ok((
        moke_domain::join_remote_path(&directory.path, name),
        server.clone(),
    ))
}

pub async fn export(
    file: &Selected,
    session: OperationId,
    page: &page::Page,
    id: u64,
    name: String,
) -> Result<u64> {
    let (path, server) = origin(file, session)?;
    page.export(path, name, id, server).await.map_err(|e| {
        #[cfg(target_os = "macos")]
        if matches!(
            e,
            moke_kernel::files::FileError::Local {
                kind: moke_kernel::files::LocalRefusal::Other
            }
        ) {
            return "files.protectedCopyFailed";
        }
        remote_error(Context::Read, &e)
    })
}

fn changed(file: &Selected, snapshot: &page::Snapshot) -> bool {
    file.detail
        .size
        .zip(snapshot.attrs.size)
        .is_some_and(|(a, b)| a != b)
        || file
            .detail
            .modified
            .zip(snapshot.attrs.mtime)
            .is_some_and(|(a, b)| a != i64::from(b))
}

async fn tail(
    file: &Selected,
    page: &page::Page,
    path: String,
    server: HostKeys,
) -> Result<Sample> {
    let data = page
        .tail(path, Some(server))
        .await
        .map_err(|e| remote_error(Context::Read, &e))?;
    let offset = u64::try_from(data.offset).map_err(|_| "files.protocol")?;
    let size = data
        .snapshot
        .attrs
        .size
        .unwrap_or_else(|| offset.saturating_add(data.bytes.len() as u64));
    Ok(Sample::Bytes {
        changed: changed(file, &data.snapshot),
        bytes: data.bytes.into(),
        size,
        offset,
    })
}

/// A stored text result is outside the desktop text limit. Release the
/// temporary copy before waiting for the tail, including on cancellation.
pub async fn remote_preview(
    file: &Selected,
    session: OperationId,
    page: &page::Page,
    id: u64,
    confirmed: bool,
    release: impl FnOnce(u64),
) -> Reply {
    use page::Preview as P;
    let (path, server) = match origin(file, session) {
        Ok(origin) => origin,
        Err(code) => return Reply::Preview(Err(code)),
    };
    if matches!(
        moke_domain::files::preview(
            EntryKind::Regular,
            false,
            &file.item.name.to_string_lossy(),
            file.detail.size.unwrap_or(0),
            confirmed,
            &[]
        ),
        moke_domain::files::Preview::Tail(_)
    ) {
        return Reply::Preview(tail(file, page, path, server).await);
    }
    let preview = page
        .preview(path.clone(), confirmed, id, Some(server.clone()))
        .await;
    let sample = match preview {
        Err(error) => Err(remote_error(Context::Read, &error)),
        Ok(P::Stored {
            token,
            text: false,
            snapshot,
            ..
        }) => {
            return Reply::Stored {
                token,
                changed: changed(file, &snapshot),
            };
        }
        Ok(P::Stored {
            token, text: true, ..
        }) => {
            release(token);
            tail(file, page, path, server).await
        }
        Ok(P::OversizedText { .. } | P::Confirm { text: true, .. }) => {
            tail(file, page, path, server).await
        }
        Ok(P::Confirm { snapshot, .. }) => {
            Ok(Sample::ConfirmImage(snapshot.attrs.size.unwrap_or(0)))
        }
        Ok(P::Text {
            snapshot, bytes, ..
        }) => {
            let size = bytes.len() as u64;
            let different =
                changed(file, &snapshot) || snapshot.attrs.size.is_some_and(|n| n != size);
            let offset = match moke_domain::files::preview(
                EntryKind::Regular,
                false,
                &file.item.name.to_string_lossy(),
                size,
                false,
                &bytes,
            ) {
                moke_domain::files::Preview::Tail(n) => bytes.len() - n,
                _ => 0,
            };
            Ok(Sample::Bytes {
                changed: different,
                size,
                offset: offset as u64,
                bytes: Arc::from(&bytes[offset..]),
            })
        }
        Ok(P::Binary { .. } | P::OversizedMedia { .. }) => Ok(Sample::Binary),
    };
    Reply::Preview(sample)
}
