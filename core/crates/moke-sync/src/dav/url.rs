// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! HTTPS endpoints and path segments. Only generated request URLs go to the
//! transport. A directory entry is a name, never a URL to fetch or delete.

use super::{Failure, INVALID};
use std::net::Ipv6Addr;

const MAX_URL: usize = 16 * 1024;

pub(super) struct Url {
    authority: String,
    path: String,
    query: String,
}

fn authority(input: &str) -> Option<String> {
    let (mut host, port) = if let Some(addr) = input.strip_prefix('[') {
        let (ip, suffix) = addr.split_once(']')?;
        (format!("[{}]", ip.parse::<Ipv6Addr>().ok()?), suffix)
    } else {
        let end = input.find(':').unwrap_or(input.len());
        let (host, port) = input.split_at(end);
        if host.len() > 254
            || host.strip_suffix('.').unwrap_or(host).split('.').any(|s| {
                s.is_empty()
                    || s.len() > 63
                    || s.starts_with('-')
                    || s.ends_with('-')
                    || !s
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            })
        {
            return None;
        }
        (host.to_ascii_lowercase(), port)
    };
    if !port.is_empty() {
        let number = port.strip_prefix(':')?;
        if !number.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        match number.parse::<u16>().ok()? {
            0 => return None,
            443 => (),
            n => host.push_str(&format!(":{n}")),
        }
    }
    Some(host)
}

fn digit(b: u8) -> Option<u8> {
    (b as char).to_digit(16).map(|d| d as u8)
}

fn decode(s: &str) -> Option<String> {
    let mut bytes = s.bytes();
    let mut out = Vec::with_capacity(s.len());
    while let Some(b) = bytes.next() {
        out.push(if b == b'%' {
            digit(bytes.next()?)? * 16 + digit(bytes.next()?)?
        } else {
            b
        });
    }
    String::from_utf8(out).ok()
}

fn encode(s: &str, segment: bool) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric()
            || b"-._~".contains(&b)
            || (!segment && b"%!$&'()*+,;=:@/?".contains(&b))
        {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 15) as usize] as char);
        }
    }
    out
}

fn valid_name(s: &str) -> bool {
    !matches!(s, "" | "." | "..") && !s.contains(['/', '\\']) && !s.contains(char::is_control)
}

fn valid_reference(s: &str) -> bool {
    s.len() <= MAX_URL && !s.contains('\\') && !s.contains(char::is_control)
}

fn parts(input: &str) -> (&str, &str) {
    let s = input.split('#').next().unwrap_or_default();
    s.split_at(s.find('?').unwrap_or(s.len()))
}

impl Url {
    pub(super) fn parse(input: &str) -> Option<Self> {
        if !valid_reference(input) || !input.get(..8)?.eq_ignore_ascii_case("https://") {
            return None;
        }
        let (base, query) = parts(&input[8..]);
        let (host, path) = base.split_once('/').unwrap_or((base, ""));
        let mut result = Self {
            authority: authority(host)?,
            path: String::new(),
            query: encode(query, false),
        };
        result.join(path)?;
        Some(result)
    }

    pub(super) fn same_origin(&self, other: &Self) -> bool {
        self.authority == other.authority
    }

    pub(super) fn address(&self) -> String {
        format!("https://{}{}{}", self.authority, self.path, self.query)
    }

    // URI references are already escaped. Remove dot segments before handing
    // off to the system, retaining the distinction between %2F and a slash.
    fn join(&mut self, path: &str) -> Option<()> {
        let mut segments = path.split('/').peekable();
        while let Some(segment) = segments.next() {
            let decoded = decode(segment)?;
            if matches!(decoded.as_str(), "." | "..") {
                if decoded == ".." {
                    self.path.truncate(self.path.rfind('/').unwrap_or(0));
                }
                if segments.peek().is_none() {
                    self.path.push('/');
                }
            } else {
                self.path.push('/');
                self.path.push_str(&encode(segment, false));
            }
        }
        (self.address().len() <= MAX_URL).then_some(())
    }

    pub(super) fn resolve(&self, input: &str) -> Option<Self> {
        if !valid_reference(input) || input.is_empty() {
            return None;
        }
        if input.starts_with("//") {
            return Self::parse(&format!("https:{input}"));
        }
        let (path, query) = parts(input);
        if path.split('/').next()?.contains(':') {
            return Self::parse(input);
        }
        let mut url = Self {
            authority: self.authority.clone(),
            path: String::new(),
            query: encode(query, false),
        };
        if path.is_empty() {
            url.path.clone_from(&self.path);
            if query.is_empty() {
                url.query.clone_from(&self.query);
            }
            (url.address().len() <= MAX_URL).then_some(())?;
        } else if let Some(absolute) = path.strip_prefix('/') {
            url.join(absolute)?;
        } else {
            url.path.push_str(self.path.rsplit_once('/')?.0);
            url.join(path)?;
        }
        Some(url)
    }

    // Validate the entire directory before emitting even the first MKCOL.
    pub(super) fn directory(&mut self, directory: &str) -> Result<Vec<String>, Failure> {
        if directory.len() > MAX_URL {
            return Err(INVALID);
        }
        if !self.path.ends_with('/') {
            self.path.push('/');
        }
        let mut length = self.address().len();
        let mut parts = Vec::new();
        for part in directory.split('/').filter(|s| !s.trim().is_empty()) {
            if !valid_name(part) || parts.len() >= 256 {
                return Err(INVALID);
            }
            length += encode(part, true).len() + 1;
            parts.push(part.to_owned());
        }
        if length > MAX_URL {
            return Err(INVALID);
        }
        Ok(parts)
    }

    pub(super) fn append(&mut self, name: &str, directory: bool) -> Result<(), Failure> {
        if name.len() > MAX_URL || !valid_name(name) {
            return Err(INVALID);
        }
        self.path.push_str(&encode(name, true));
        if directory {
            self.path.push('/');
        }
        if self.address().len() > MAX_URL {
            return Err(INVALID);
        }
        Ok(())
    }

    /// An empty name denotes the collection itself. Decode once, after
    /// splitting the path, so an escaped separator cannot change directories.
    pub(super) fn member(&self, href: &str) -> Option<String> {
        if !valid_reference(href) {
            return None;
        }
        let path = parts(href).0;
        let target;
        let leaf = if !path.contains(['/', ':']) && !matches!(path, "." | "..") {
            path
        } else {
            target = self.resolve(href)?;
            let parent = self.path.trim_end_matches('/');
            let path = target.path.trim_end_matches('/');
            let same = |l: &str, r: &str| l.split('/').map(decode).eq(r.split('/').map(decode));
            if same(path, parent) {
                return Some(String::new());
            }
            let (folder, name) = path.rsplit_once('/')?;
            if !same(folder, parent) || target.path.ends_with('/') || !self.same_origin(&target) {
                return None;
            }
            name
        };
        let name = decode(leaf)?;
        (name.is_empty() || valid_name(&name)).then_some(name)
    }
}
