// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Text,
    Files,
    Image,
}

/// Query formats in preference order. Do not materialize local resources
/// for a connection which accepts only text.
pub fn preferred(local: bool, mut available: impl FnMut(Format) -> bool) -> Option<Format> {
    [Format::Text, Format::Files, Format::Image]
        .into_iter()
        .find(|&f| (local || f == Format::Text) && available(f))
}

#[test]
fn mixed_clipboard_prefers_text_and_never_probes_remote_attachments() {
    use Format::*;
    for (offered, expected) in [
        (&[Image, Text][..], Some(Text)),
        (&[Image, Files], Some(Files)),
        (&[Image], Some(Image)),
        (&[], None),
    ] {
        assert_eq!(preferred(true, |f| offered.contains(&f)), expected);
        let remote = preferred(false, |f| {
            assert_eq!(f, Text);
            offered.contains(&f)
        });
        assert_eq!(remote, expected.filter(|f| *f == Text));
    }
}
