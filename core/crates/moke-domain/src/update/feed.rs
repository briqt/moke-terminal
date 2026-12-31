// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reads the Atom feed of the repository's releases, and only that: not a general XML parser.
//! Names are compared as written, so elements with a prefix are never taken for those of Atom.

use super::Release;

const ATOM: &str = "http://www.w3.org/2005/Atom";

struct Tag<'a> {
    name: &'a str,
    attributes: Vec<(&'a str, &'a str)>,
    /// `<name/>`
    closed: bool,
}

impl Tag<'_> {
    fn attribute(&self, name: &str) -> Option<String> {
        let (_, value) = self.attributes.iter().find(|(key, _)| *key == name)?;
        unescape(value)
    }
}

/// The releases in the feed. A feed that is cut off or not well-formed has none: a later version may
/// have been in the part that is missing.
pub(super) fn releases(xml: &str) -> Vec<Release> {
    read(xml).unwrap_or_default()
}

fn read(xml: &str) -> Option<Vec<Release>> {
    if xml.contains("<!DOCTYPE") {
        return None;
    }
    let mut releases = Vec::new();
    let mut open = Vec::new();
    let mut started = false;
    let (mut page, mut title) = (None, String::new());
    let mut rest = xml;
    while let Some((text, markup)) = rest.split_once('<') {
        let in_title = open == ["feed", "entry", "title"];
        if in_title {
            title += &unescape(text)?;
        }
        rest = if let Some(comment) = markup.strip_prefix("!--") {
            comment.split_once("-->")?.1
        } else if let Some(data) = markup.strip_prefix("![CDATA[") {
            let (text, rest) = data.split_once("]]>")?;
            if in_title {
                title += text;
            }
            rest
        } else if let Some(instruction) = markup.strip_prefix('?') {
            instruction.split_once("?>")?.1
        } else if let Some(end) = markup.strip_prefix('/') {
            let (name, rest) = end.split_once('>')?;
            let name = name.trim_ascii_end();
            if open.pop()? != name {
                return None;
            }
            if name == "entry" && open == ["feed"] {
                let release = page.take().and_then(|page: String| Release::at(&page));
                let title = std::mem::take(&mut title);
                // A tag without a release is listed too, titled with its own name.
                releases.extend(
                    release.filter(|r| !matches!(title.trim(), t if t.is_empty() || t == r.tag)),
                );
            }
            rest
        } else {
            let (tag, rest) = start_tag(markup)?;
            if open.is_empty() {
                let feed = tag.name == "feed" && tag.attribute("xmlns")? == ATOM;
                if started || !feed {
                    return None;
                }
                started = true;
            }
            if tag.name == "link"
                && open == ["feed", "entry"]
                && page.is_none()
                && tag.attribute("rel").as_deref() == Some("alternate")
            {
                page = tag.attribute("href");
            }
            if !tag.closed {
                open.push(tag.name);
            }
            rest
        };
    }
    (started && open.is_empty()).then_some(releases)
}

/// Reads a start tag, from its name on. A `>` may be part of an attribute, but a `<` never is: one that
/// is not closed would otherwise run on into the elements after it.
fn start_tag(markup: &str) -> Option<(Tag<'_>, &str)> {
    let end = markup.find(|c: char| c.is_ascii_whitespace() || matches!(c, '>' | '/'))?;
    let (name, mut rest) = markup.split_at(end);
    let in_name = |c: char| !c.is_ascii_whitespace() && !matches!(c, '>' | '/' | '=');
    let named = |name: &str| !name.is_empty() && name.chars().all(in_name);
    let mut attributes = Vec::new();
    loop {
        rest = rest.trim_ascii_start();
        let end = rest.strip_prefix('>').map(|rest| (false, rest));
        if let Some((closed, rest)) = end.or_else(|| Some((true, rest.strip_prefix("/>")?))) {
            let whole = !markup[..markup.len() - rest.len()].contains('<');
            let tag = Tag {
                name,
                attributes,
                closed,
            };
            return (whole && named(name)).then_some((tag, rest));
        }
        let (key, value) = rest.split_once('=')?;
        let value = value.trim_ascii_start();
        let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let (value, after) = value[1..].split_once(quote)?;
        let key = key.trim_ascii_end();
        if !named(key) {
            return None;
        }
        attributes.push((key, value));
        rest = after;
    }
}

fn unescape(text: &str) -> Option<String> {
    let mut parts = text.split('&');
    let mut out = String::from(parts.next()?);
    for part in parts {
        let (name, after) = part.split_once(';')?;
        out.push(match name {
            "lt" => '<',
            "gt" => '>',
            "amp" => '&',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let digits = name.strip_prefix('#')?;
                let code = match digits.strip_prefix('x') {
                    Some(hex) => u32::from_str_radix(hex, 16),
                    None => digits.parse(),
                };
                char::from_u32(code.ok()?)?
            }
        });
        out.push_str(after);
    }
    Some(out)
}
