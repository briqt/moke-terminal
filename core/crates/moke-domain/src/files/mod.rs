// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Rules for one directory. Display text never serves as a file identity.
mod path;
pub use path::{Parent, Parts, split_path};

use crate::{EntryKind, PreviewFormat, PreviewRead, plan_preview};
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum System {
    Linux,
    MacOS,
    Windows,
}

pub fn hidden(system: System, name: &str, attribute: bool) -> bool {
    match system {
        System::Windows => attribute,
        System::MacOS => attribute || name.starts_with('.'),
        System::Linux => name.starts_with('.'),
    }
}

/// Validate new native names without converting to display text.
pub fn valid_unix_name(name: &[u8]) -> bool {
    crate::safe_entry_bytes(name) && !name.contains(&b'\r') && !name.contains(&b'\n')
}

/// A new local leaf. An existing entry keeps its original spelling.
pub fn valid_name(system: System, name: &str) -> bool {
    if !valid_unix_name(name.as_bytes()) {
        return false;
    }
    if system != System::Windows {
        return true;
    }
    if name.ends_with(['.', ' '])
        || name.contains(['<', '>', ':', '"', '\\', '|', '?', '*'])
        || name.bytes().any(|c| c < 32)
    {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "AUX" | "PRN" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return false;
    }
    !matches!(
        stem.strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT")),
        Some("1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
    )
}

/// Each candidate must still be created exclusively. Keep the original
/// extension and never split a multibyte character to make room.
pub fn candidate(name: &str, attempt: u32) -> String {
    if name.len() <= 200 {
        return crate::attachment_candidate(name, attempt);
    }
    if attempt == 0 {
        return name.to_owned();
    }
    let suffix = format!("-{attempt}");
    let room = 255 - suffix.len();
    let (stem, extension) = name
        .rfind('.')
        .filter(|&i| i != 0 && name.len() - i < room)
        .map_or((name, ""), |i| name.split_at(i));
    let end = stem.floor_char_boundary(room - extension.len());
    format!("{}{suffix}{extension}", &stem[..end])
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Sort {
    Name,
    Time,
    Size,
}

#[derive(Clone, Copy, Debug)]
pub struct Row<'a> {
    pub name: &'a str,
    pub folder: bool,
    pub modified: Option<i64>,
    pub size: Option<u64>,
}

/// Numeric runs can be longer than any machine integer. Resolve ties in
/// spelling only after the remainder of both names has been compared.
fn natural(a: &str, b: &str) -> Ordering {
    let mut left = a.chars().flat_map(char::to_lowercase).peekable();
    let mut right = b.chars().flat_map(char::to_lowercase).peekable();
    fn number(it: &mut std::iter::Peekable<impl Iterator<Item = char>>) -> (usize, usize) {
        let mut zeroes = 0;
        while it.next_if_eq(&'0').is_some() {
            zeroes += 1;
        }
        let mut digits = 0;
        while it.next_if(char::is_ascii_digit).is_some() {
            digits += 1;
        }
        (zeroes, digits)
    }
    let mut tie = Ordering::Equal;
    loop {
        if left.peek().is_some_and(char::is_ascii_digit)
            && right.peek().is_some_and(char::is_ascii_digit)
        {
            let (l, r) = (left.clone(), right.clone());
            let (lz, ln) = number(&mut left);
            let (rz, rn) = number(&mut right);
            let cmp = ln
                .cmp(&rn)
                .then_with(|| l.skip(lz).take(ln).cmp(r.skip(rz).take(rn)));
            if !cmp.is_eq() {
                return cmp;
            }
            tie = tie.then(lz.cmp(&rz));
        } else {
            match (left.next(), right.next()) {
                (None, None) => return tie.then_with(|| a.cmp(b)),
                (x, y) if x == y => (),
                (x, y) => return x.cmp(&y),
            }
        }
    }
}

pub fn compare(sort: Sort, a: Row<'_>, b: Row<'_>) -> Ordering {
    b.folder
        .cmp(&a.folder)
        .then_with(|| match sort {
            Sort::Name => Ordering::Equal,
            Sort::Time => b.modified.cmp(&a.modified),
            Sort::Size => b.size.cmp(&a.size),
        })
        .then_with(|| natural(a.name, b.name))
}

pub fn matches_filter(name: &str, query: &str) -> bool {
    let query = crate::trim_entry_name(query);
    query.is_empty() || name.to_lowercase().contains(&query.to_lowercase())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Icon {
    Folder,
    Link,
    Package,
    File,
    Text,
    Image,
    Pdf,
    Other,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Preview {
    Info,
    Probe(usize),
    Text,
    Tail(usize),
    Image,
    ConfirmImage,
}

pub fn icon(kind: EntryKind, package: bool, name: &str) -> Icon {
    match kind {
        EntryKind::Symlink => Icon::Link,
        EntryKind::Directory if package => Icon::Package,
        EntryKind::Directory => Icon::Folder,
        EntryKind::Other => Icon::Other,
        EntryKind::Regular => match plan_preview(name, 0, false, None).format {
            PreviewFormat::BitmapImage | PreviewFormat::Svg => Icon::Image,
            PreviewFormat::Pdf => Icon::Pdf,
            PreviewFormat::CodeOrText => Icon::File,
            PreviewFormat::Markdown | PreviewFormat::Html => Icon::Text,
        },
    }
}

/// The native viewer shows plain text or a raster image. No markup is executed.
pub fn preview(
    kind: EntryKind,
    offline: bool,
    name: &str,
    size: u64,
    confirmed: bool,
    sample: Option<&[u8]>,
) -> Preview {
    if kind != EntryKind::Regular || offline {
        return Preview::Info;
    }
    let size = i64::try_from(size).unwrap_or(i64::MAX);
    let plan = plan_preview(name, size, confirmed, sample);
    match (plan.format, plan.read) {
        (PreviewFormat::Pdf | PreviewFormat::Svg, _) => Preview::Info,
        (PreviewFormat::BitmapImage, PreviewRead::StreamMedia) => Preview::Image,
        (PreviewFormat::BitmapImage, PreviewRead::Confirm) => Preview::ConfirmImage,
        (PreviewFormat::BitmapImage, _) | (_, PreviewRead::Binary) => Preview::Info,
        (_, PreviewRead::Probe) => Preview::Probe(plan.probe_bytes as usize),
        _ if size > 1_000_000 => Preview::Tail(plan.tail_read_bytes as usize),
        _ => Preview::Text,
    }
}

#[cfg(test)]
mod tests;
