// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use std::borrow::Cow;

pub fn preview_text<'a>(bytes: &'a [u8], encoding: &str) -> Cow<'a, str> {
    let text = if matches!(encoding, "UTF-16LE" | "UTF-16BE") {
        let units = bytes.as_chunks::<2>().0.iter().skip(1).map(|&b| {
            if encoding == "UTF-16LE" {
                u16::from_le_bytes(b)
            } else {
                u16::from_be_bytes(b)
            }
        });
        Cow::Owned(
            char::decode_utf16(units)
                .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
                .collect(),
        )
    } else {
        String::from_utf8_lossy(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes))
    };
    if text.contains('\0') {
        Cow::Owned(text.replace('\0', "�"))
    } else {
        text
    }
}

/// UTF-8 byte positions in the decoded text. Bound native paragraph
/// layout even when a minified document has no line endings. These
/// positions are a display hint, never a modification of the source.
pub(crate) fn display_breaks(bytes: &[u8], encoding: &str) -> Vec<usize> {
    const LIMIT: usize = 4096;
    let mut breaks = Vec::new();
    if bytes.len() <= LIMIT && encoding == "UTF-8" {
        return breaks;
    }
    let text = preview_text(bytes, encoding);
    let mut start = 0;
    for line in text.split_inclusive(['\n', '\r']) {
        let mut tail = line.trim_end_matches(['\n', '\r']);
        let mut position = start;
        while tail.len() > LIMIT {
            let n = tail.floor_char_boundary(LIMIT);
            position += n;
            breaks.push(position);
            tail = &tail[n..];
        }
        start += line.len();
    }
    breaks
}

#[test]
fn display_breaks_respect_utf8_and_keep_real_line_endings() {
    let text = format!(
        "\u{feff}{}\r\n{}界{}\n",
        "a".repeat(4096),
        "x".repeat(4095),
        "b".repeat(4094)
    );
    let expected = [4098 + 4095, 4098 + 4095 + 4096];
    assert_eq!(display_breaks(text.as_bytes(), "UTF-8"), expected);
    let utf16 = text
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    assert_eq!(display_breaks(&utf16, "UTF-16LE"), expected);
}
