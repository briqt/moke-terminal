// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Images referenced by an untrusted document. Never dial on its behalf.
use super::*;

/// Failed reads also count towards the document's transfer limit.
#[derive(Debug, PartialEq, Eq)]
pub enum PageImage {
    Ready { mime: String, bytes: Vec<u8> },
    Blocked,
    Unsupported,
    Limit,
    Unavailable { spent: u32 },
}

fn relative(name: &str) -> bool {
    name.len() <= 2048
        && !name.contains(['%', '\\', ':'])
        && !name.contains(char::is_control)
        && name.split('/').all(|s| !matches!(s, "" | "." | ".."))
        && name.split('/').count() <= 16
}

fn extension(name: &str) -> Option<&'static str> {
    Some(
        match name.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            "bmp" => "image/bmp",
            "avif" => "image/avif",
            "ico" => "image/x-icon",
            _ => return None,
        },
    )
}

/// Validate the first packet against the file size, including container offsets.
fn header(b: &[u8], size: usize) -> Option<&'static str> {
    let le = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as usize;
    match b {
        _ if b.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") => Some("image/png"),
        [255, 216, 255, 192..=255, _, _, ..] => Some("image/jpeg"),
        _ if b.len() >= 13 && matches!(&b[..6], b"GIF87a" | b"GIF89a") => Some("image/gif"),
        _ if b.len() >= 16
            && b.starts_with(b"RIFF")
            && le(4) == size - 8
            && matches!(&b[8..16], b"WEBPVP8 " | b"WEBPVP8L" | b"WEBPVP8X") =>
        {
            Some("image/webp")
        }
        _ if b.len() >= 26
            && b.starts_with(b"BM")
            && le(2) == size
            && matches!(le(14), 12 | 40 | 52 | 56 | 64 | 108 | 124)
            && (14 + le(14)..=size).contains(&le(10)) =>
        {
            Some("image/bmp")
        }
        _ if b.len() >= 16 && &b[4..8] == b"ftyp" => {
            let end = u32::from_be_bytes(b[..4].try_into().unwrap()) as usize;
            let brands = b.get(8..end)?.as_chunks::<4>().0;
            (end >= 16
                && end.is_multiple_of(4)
                && brands
                    .iter()
                    .enumerate()
                    .any(|(i, brand)| i != 1 && matches!(brand, b"avif" | b"avis")))
            .then_some("image/avif")
        }
        _ if b.len() >= 22 && b.starts_with(b"\0\0\x01\0") => {
            let entries = u16::from_le_bytes([b[4], b[5]]) as usize;
            (entries > 0
                && le(18) >= 6 + 16 * entries
                && le(14) > 0
                && le(18).checked_add(le(14))? <= size)
                .then_some("image/x-icon")
        }
        _ => None,
    }
}

pub(super) async fn read(
    remote: &impl Remote,
    folder: &str,
    name: &str,
    remaining: u32,
    reply: &mut Reply<PageImage>,
) -> Result<PageImage, FileError> {
    if folder == "/"
        || !folder.starts_with('/')
        || normalize_remote_path(folder) != folder
        || !relative(name)
    {
        return Ok(PageImage::Blocked);
    }
    let Some(expected) = extension(name) else {
        return Ok(PageImage::Unsupported);
    };
    let inspect = async {
        // Walk from the document's recorded real directory. Even a server whose
        // REALPATH only normalizes dots must report directories and a regular leaf.
        let mut path = folder.to_owned();
        for part in name.split('/') {
            if entry_kind(lstat(remote, &path).await?.mode) != EntryKind::Directory {
                return Ok(None);
            }
            path = join_remote_path(&path, part);
        }
        let attrs = lstat(remote, &path).await?;
        if entry_kind(attrs.mode) != EntryKind::Regular
            || remote.canonicalize(&path).await.map_err(operation)? != path
        {
            return Ok(None);
        }
        Ok::<_, FileError>(Some((path, attrs)))
    };
    let Some((path, attrs)) = (tokio::select! {
        biased;
        _ = reply.closed() => return Err(FileError::Cancelled),
        result = inspect => result?,
    }) else {
        return Ok(PageImage::Blocked);
    };
    let Some(size) = attrs.size else {
        return Ok(PageImage::Unavailable { spent: 0 });
    };
    if size == 0 {
        return Ok(PageImage::Unavailable { spent: 0 });
    }
    if size > u64::from(remaining.min(4_000_000)) {
        return Ok(PageImage::Limit);
    }
    // SFTP has no atomic open-beneath operation. Recheck the path after
    // opening, compare the handle and never read beyond the approved length.
    let size = size as usize;
    if reply.is_closed() {
        return Err(FileError::Cancelled);
    }
    let open = remote.open(&path, READ, None);
    tokio::pin!(open);
    let file = tokio::select! {
        biased;
        result = &mut open => result.map_err(operation)?,
        _ = reply.closed() => {
            // OPEN may already have allocated a handle. Dropping it sends
            // CLOSE without waiting for its acknowledgement. A timeout retires the link.
            let late = timeout(Duration::from_secs(1), open).await
                .map_err(|elapsed| operation(elapsed.into()))?;
            drop(late.map_err(operation)?);
            return Err(FileError::Cancelled);
        }
    };
    let read = async {
        if !attrs.matches_handle(&file.stat().await.map_err(operation)?)
            || remote.canonicalize(&path).await.map_err(operation)? != path
        {
            return Ok(PageImage::Blocked);
        }
        let mut bytes = Vec::new();
        let first = size.min(BUFFER as usize);
        while bytes.len() < size {
            let end = if bytes.len() < first { first } else { size };
            let len = (end - bytes.len()).min(CHECK_BATCH as usize);
            let chunk = file
                .read_at(bytes.len() as u64, len as u32)
                .await
                .map_err(operation)?;
            if chunk.is_empty() || chunk.len() > len {
                return Ok(PageImage::Unavailable { spent: size as u32 });
            }
            bytes.extend_from_slice(&chunk);
            if bytes.len() == first && header(&bytes, size) != Some(expected) {
                let spent = first as u32;
                return Ok(PageImage::Unavailable { spent });
            }
        }
        Ok(PageImage::Ready {
            mime: expected.into(),
            bytes,
        })
    };
    let result = tokio::select! {
        biased;
        _ = reply.closed() => return Err(FileError::Cancelled),
        result = async {
            let data = read.await;
            let closed = file.close().await;
            data.and_then(|value| closed.map(|_| value).map_err(operation))
        } => result,
    };
    match result {
        Err(FileError::Operation { error }) if refused(&error) => {
            Ok(PageImage::Unavailable { spent: size as u32 })
        }
        other => other,
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub(in crate::files::page) const GIF: &[u8] =
        b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";

    #[test]
    fn paths_are_already_decoded_and_relative() {
        let invalid = [
            "/a", "d//a", "d/../a", "d/.", "..", "d/", "a\\b", "a\0.png", "%2e/a", "C:a",
        ];
        for path in invalid {
            assert!(!relative(path), "{path:?}");
        }
        assert!(relative("d/e/图 +.gif"));
    }

    #[test]
    fn extensions_must_match_the_image_header() {
        let samples: &[(&str, &[u8])] = &[
            ("PNG", b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"),
            ("jpeg", b"\xff\xd8\xff\xe0\0\x04ab\xff\xd9"),
            ("jpg", b"\xff\xd8\xff\xdb\0\x04ab\xff\xd9"),
            ("gif", GIF),
            ("gif", b"GIF87a\x01\0\x01\0\x80\0\0;"),
            ("webp", b"RIFF\x08\0\0\0WEBPVP8L"),
            ("bmp", b"BM\x1a\0\0\0\0\0\0\0\x1a\0\0\0\x0c\0\0\0abcdefgh"),
            ("avif", b"\0\0\0\x14ftypmif1\0\0\0\0avif"),
            ("avif", b"\0\0\0\x10ftypavis\0\0\0\0"),
            (
                "ico",
                b"\0\0\x01\0\x01\0\x10\x10\0\0\x01\0 \0\x01\0\0\0\x16\0\0\0x",
            ),
        ];
        for &(ext, bytes) in samples {
            let mime = extension(&format!("dir/a.{ext}")).unwrap();
            assert_eq!(header(bytes, bytes.len()), Some(mime), "{ext}");
            for n in 0..6 {
                assert_eq!(header(&bytes[..n], bytes.len()), None);
            }
        }
        for bytes in [
            b"SECRET=value" as &[u8],
            b"<svg/>",
            b"BMSECRET=anything else...",
            b"GIF89a",
            b"RIFF\x08\0\0\0WAVEVP8L",
            b"\0\0\0\x10ftypmif1\0\0\0\0avif",
            b"\0\0\x01\0\0\0",
        ] {
            assert_eq!(header(bytes, bytes.len()), None);
        }
    }
}
