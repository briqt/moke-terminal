// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Bounded XML 1.0 subset for a UTF-8 multistatus. Resolve namespace bindings
//! before interpreting any names. There is no DTD or external resource loader.

use super::{Failure, PROTOCOL};
use std::collections::HashSet;
use zeroize::Zeroizing;

type Result<T> = std::result::Result<T, Failure>;
const XML: &str = "http://www.w3.org/XML/1998/namespace";
const XMLNS: &str = "http://www.w3.org/2000/xmlns/";
const DEPTH: usize = 32;
const FIELD: usize = 16 * 1024;

pub(super) struct Element<'a> {
    /// Empty for elements outside the DAV: namespace.
    pub name: &'a str,
    pub text: Zeroizing<String>,
    pub children: Vec<Self>,
}

struct Reader<'a> {
    rest: &'a str,
    namespaces: Vec<(&'a str, String)>,
    remaining: usize,
}

fn space(c: char) -> bool {
    matches!(c, '\t' | '\r' | '\n' | ' ')
}

fn character(c: char) -> bool {
    space(c) || (c >= ' ' && !matches!(c, '\u{fffe}' | '\u{ffff}'))
}

// XML 1.0, productions [4] and [4a], excluding the namespace separator.
fn name_start(c: char) -> bool {
    matches!(c as u32,
        65..=90 | 95 | 97..=122 | 0xc0..=0xd6 | 0xd8..=0xf6 | 0xf8..=0x2ff |
        0x370..=0x37d | 0x37f..=0x1fff | 0x200c..=0x200d | 0x2070..=0x218f |
        0x2c00..=0x2fef | 0x3001..=0xd7ff | 0xf900..=0xfdcf | 0xfdf0..=0xfffd |
        0x10000..=0xeffff)
}

fn name_char(c: char) -> bool {
    name_start(c)
        || matches!(c, '-' | '.' | '0'..='9' | '\u{b7}' | '\u{300}'..='\u{36f}' | '\u{203f}'..='\u{2040}')
}

fn entity(name: &str) -> Result<char> {
    let (number, radix) = match name {
        "lt" => return Ok('<'),
        "gt" => return Ok('>'),
        "amp" => return Ok('&'),
        "quot" => return Ok('"'),
        "apos" => return Ok('\''),
        _ if name.starts_with("#x") => (&name[2..], 16),
        _ if name.starts_with('#') => (&name[1..], 10),
        _ => return Err(PROTOCOL),
    };
    if !number.as_bytes().first().is_some_and(u8::is_ascii_hexdigit) {
        return Err(PROTOCOL);
    }
    u32::from_str_radix(number, radix)
        .ok()
        .and_then(char::from_u32)
        .filter(|c| character(*c))
        .ok_or(PROTOCOL)
}

fn text(out: &mut String, mut s: &str) -> Result<()> {
    if out.len() + s.len() > FIELD {
        return Err(PROTOCOL);
    }
    while let Some((before, rest)) = s.split_once('&') {
        out.push_str(before);
        let (name, tail) = rest.split_once(';').ok_or(PROTOCOL)?;
        out.push(entity(name)?);
        s = tail;
    }
    out.push_str(s);
    Ok(())
}

impl<'a> Reader<'a> {
    fn consume(&mut self, token: &str) -> bool {
        if let Some(rest) = self.rest.strip_prefix(token) {
            self.rest = rest;
            true
        } else {
            false
        }
    }

    fn require(&mut self, token: &str) -> Result<()> {
        self.consume(token).then_some(()).ok_or(PROTOCOL)
    }

    fn spaces(&mut self) -> bool {
        let len = self.rest.len();
        self.rest = self.rest.trim_start_matches(space);
        self.rest.len() != len
    }

    fn until(&mut self, token: &str) -> Result<&'a str> {
        let (value, rest) = self.rest.split_once(token).ok_or(PROTOCOL)?;
        self.rest = rest;
        Ok(value)
    }

    fn name(&mut self) -> Result<&'a str> {
        let start = self.rest;
        self.rest = start.trim_start_matches(|c| name_char(c) || c == ':');
        let value = &start[..start.len() - self.rest.len()];
        let mut parts = value.split(':');
        if value.len() > 256
            || !parts
                .by_ref()
                .take(2)
                .all(|part| part.starts_with(name_start))
            || parts.next().is_some()
        {
            return Err(PROTOCOL);
        }
        Ok(value)
    }

    fn attribute(&mut self) -> Result<(&'a str, &'a str)> {
        let key = self.name()?;
        self.spaces();
        self.require("=")?;
        self.spaces();
        let value = if self.consume("\"") {
            self.until("\"")?
        } else {
            self.require("'")?;
            self.until("'")?
        };
        if value.contains('<') || value.len() > FIELD {
            return Err(PROTOCOL);
        }
        Ok((key, value))
    }

    fn declaration(&mut self) -> Result<()> {
        if !self
            .rest
            .strip_prefix("<?xml")
            .is_some_and(|s| s.starts_with(space))
        {
            return Ok(());
        }
        self.require("<?xml")?;
        self.spaces();
        if self.attribute()? != ("version", "1.0") {
            return Err(PROTOCOL);
        }
        let mut encoding = false;
        while self.spaces() && !self.rest.starts_with("?>") {
            match self.attribute()? {
                ("encoding", value) if !encoding && value.eq_ignore_ascii_case("utf-8") => {
                    encoding = true
                }
                ("standalone", "yes" | "no") => {
                    self.spaces();
                    break;
                }
                _ => return Err(PROTOCOL),
            }
        }
        self.require("?>")
    }

    fn misc(&mut self) -> Result<bool> {
        if self.consume("<!--") {
            self.until("--")?;
            self.require(">")?;
        } else if self.consume("<?") {
            let name = self.name()?;
            if name.eq_ignore_ascii_case("xml") || (!self.spaces() && !self.rest.starts_with("?>"))
            {
                return Err(PROTOCOL);
            }
            self.until("?>")?;
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    fn outside(&mut self) -> Result<()> {
        self.spaces();
        while self.misc()? {
            self.spaces();
        }
        Ok(())
    }

    fn bind(&mut self, prefix: &'a str, uri: String) -> Result<()> {
        if prefix == "xmlns"
            || uri == XMLNS
            || (prefix == "xml") != (uri == XML)
            || (!prefix.is_empty() && uri.is_empty())
            || uri.contains(char::is_whitespace)
            || self.namespaces.len() >= 128
            || uri.len() > 2048
        {
            return Err(PROTOCOL);
        }
        self.namespaces.push((prefix, uri));
        Ok(())
    }

    fn expanded(&self, name: &'a str, attribute: bool) -> Result<(&str, &'a str)> {
        let (prefix, local) = name.split_once(':').unwrap_or(("", name));
        if attribute && prefix.is_empty() {
            return Ok(("", local));
        }
        let uri = self
            .namespaces
            .iter()
            .rev()
            .find(|(p, _)| *p == prefix)
            .ok_or(PROTOCOL)?;
        Ok((&uri.1, local))
    }

    fn attributes(&mut self) -> Result<()> {
        let mut keys = Vec::new();
        while self.spaces() && !self.rest.starts_with(['/', '>']) {
            let (key, raw) = self.attribute()?;
            if keys.len() >= 64 || keys.contains(&key) {
                return Err(PROTOCOL);
            }
            keys.push(key);
            let mut value = String::new();
            text(&mut value, raw)?;
            if key == "xmlns" {
                self.bind("", value)?;
            } else if let Some(prefix) = key.strip_prefix("xmlns:") {
                self.bind(prefix, value)?;
            }
        }
        let mut seen = HashSet::new();
        for key in keys {
            if key != "xmlns"
                && !key.starts_with("xmlns:")
                && !seen.insert(self.expanded(key, true)?)
            {
                return Err(PROTOCOL);
            }
        }
        Ok(())
    }

    fn element(&mut self, depth: usize) -> Result<Element<'a>> {
        if depth >= DEPTH || self.remaining == 0 {
            return Err(PROTOCOL);
        }
        self.remaining -= 1;
        let scope = self.namespaces.len();
        self.require("<")?;
        let tag = self.name()?;
        self.attributes()?;
        let (uri, local) = self.expanded(tag, false)?;
        let mut element = Element {
            name: if uri == "DAV:" { local } else { "" },
            text: Zeroizing::default(),
            children: Vec::new(),
        };
        if !self.consume("/>") {
            self.require(">")?;
            loop {
                if self.consume("</") {
                    if self.name()? != tag {
                        return Err(PROTOCOL);
                    }
                    self.spaces();
                    self.require(">")?;
                    break;
                }
                if self.misc()? {
                    continue;
                }
                if self.consume("<![CDATA[") {
                    let data = self.until("]]>")?;
                    if data.len() + element.text.len() > FIELD {
                        return Err(PROTOCOL);
                    }
                    element.text.push_str(data);
                } else if self.rest.starts_with('<') {
                    let child = self.element(depth + 1)?;
                    if !child.name.is_empty() {
                        element.children.push(child);
                    }
                } else {
                    let (data, tail) = self.rest.split_at(self.rest.find('<').ok_or(PROTOCOL)?);
                    if data.contains("]]>") {
                        return Err(PROTOCOL);
                    }
                    text(&mut element.text, data)?;
                    self.rest = tail;
                }
            }
        }
        self.namespaces.truncate(scope);
        Ok(element)
    }
}

pub(super) fn parse(bytes: &[u8]) -> Result<Element<'_>> {
    let input = std::str::from_utf8(bytes).map_err(|_| PROTOCOL)?;
    if !input.chars().all(character) {
        return Err(PROTOCOL);
    }
    let mut reader = Reader {
        rest: input.strip_prefix('\u{feff}').unwrap_or(input),
        namespaces: vec![("", String::new()), ("xml", XML.to_owned())],
        remaining: 250_000,
    };
    reader.declaration()?;
    reader.outside()?;
    let root = reader.element(0)?;
    reader.outside()?;
    if !reader.rest.is_empty() || root.name != "multistatus" {
        return Err(PROTOCOL);
    }
    Ok(root)
}
