// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! One WebDAV operation. The caller transports each request exactly once and
//! returns its response. Dropping the continuation cancels the exchange.

mod listing;
#[cfg(test)]
mod tests;
mod url;
mod xml;

use url::Url;
use zeroize::Zeroizing;

const LIMIT: usize = 32 * 1024 * 1024;
const PROPFIND: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<d:propfind xmlns:d="DAV:"><d:prop><d:resourcetype/><d:getcontentlength/><d:getlastmodified/><d:getetag/></d:prop></d:propfind>"#;

pub struct Config<'a> {
    pub url: &'a str,
    pub username: &'a str,
    pub password: &'a str,
    /// Relative to the server URL, including when it starts with a slash.
    pub directory: &'a str,
}

pub enum Operation<'a> {
    Ensure,
    List,
    Create {
        name: &'a str,
        bytes: &'a [u8],
    },
    Get {
        name: &'a str,
    },
    Delete {
        name: &'a str,
        etag: Option<&'a str>,
    },
}

pub struct Request {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(&'static str, Zeroizing<String>)>,
    pub body: Vec<u8>,
    /// Enforce this on declared and actual bytes, before buffering.
    pub limit: usize,
    /// Redirect decisions belong to the exchange, never to the transport.
    pub follow: bool,
}

pub enum Reply {
    Http {
        status: u16,
        etag: Option<String>,
        location: Option<String>,
        body: Vec<u8>,
    },
    Certificate,
    Network,
    TooLarge,
}

#[derive(Debug, PartialEq, Eq)]
pub struct RemoteFile {
    pub name: String,
    pub size: i64,
    pub modified_millis: Option<i64>,
    pub etag: Option<String>,
}

pub enum Step {
    Ask {
        request: Request,
        next: Box<Exchange>,
    },
    Listed(Vec<RemoteFile>),
    Created,
    Exists,
    Body {
        bytes: Vec<u8>,
        etag: Option<String>,
    },
    Done,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct Failure {
    pub failure: &'static str,
    pub status: i32,
}

impl Failure {
    const fn new(failure: &'static str) -> Self {
        Self { failure, status: 0 }
    }

    fn http(status: u16) -> Self {
        let failure = match status {
            401 => "AUTH",
            403 => "FORBIDDEN",
            404 | 409 => "NOT_FOUND",
            507 => "QUOTA",
            500..=599 => "SERVER",
            _ => "PROTOCOL",
        };
        Self {
            failure,
            status: status.into(),
        }
    }
}

const INVALID: Failure = Failure::new("INVALID_URL");
const PROTOCOL: Failure = Failure::new("PROTOCOL");
const TOO_LARGE: Failure = Failure::new("TOO_LARGE");

fn strong_tag(tag: &str) -> bool {
    let bytes = tag.as_bytes();
    matches!(bytes, [b'"', inner @ .., b'"'] if inner.iter().all(|b| matches!(b, 0x21 | 0x23..=0x7e)))
}

// Basic with UTF-8 credentials. Allocate the final sizes up front so neither
// the clear text nor the reusable header is left in a discarded allocation.
fn basic(user: &str, password: &str) -> Zeroizing<String> {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut plain = Zeroizing::new(Vec::with_capacity(user.len() + 1 + password.len()));
    plain.extend_from_slice(user.as_bytes());
    plain.push(b':');
    plain.extend_from_slice(password.as_bytes());
    let mut header = Zeroizing::new(String::with_capacity(6 + 4 * plain.len().div_ceil(3)));
    header.push_str("Basic ");
    for chunk in plain.chunks(3) {
        let a = chunk[0];
        let b = chunk.get(1).copied().unwrap_or(0);
        let c = chunk.get(2).copied().unwrap_or(0);
        let digit = |i: u8| ALPHABET[usize::from(i & 63)] as char;
        header.push(digit(a >> 2));
        header.push(digit((a << 4) | (b >> 4)));
        header.push(if chunk.len() > 1 {
            digit((b << 2) | (c >> 6))
        } else {
            '='
        });
        header.push(if chunk.len() > 2 { digit(c) } else { '=' });
    }
    header
}

enum Action {
    Mkcol,
    List,
    Get,
    Create,
    Delete { conditional: bool },
}

pub struct Exchange {
    action: Action,
    url: Url,
    auth: Option<Zeroizing<String>>,
    folders: std::vec::IntoIter<String>,
    redirects: u8,
    checking: bool,
}

pub fn start(config: Config<'_>, op: Operation<'_>) -> Result<Step, Failure> {
    let mut url = Url::parse(config.url.trim()).ok_or(INVALID)?;
    let mut folders = url.directory(config.directory)?.into_iter();
    let checking = matches!(op, Operation::Ensure);
    if !checking {
        for folder in folders.by_ref() {
            url.append(&folder, true)?;
        }
    }
    let mut body = Vec::new();
    let mut tag = None;
    let action = match op {
        Operation::Ensure | Operation::List => Action::List,
        Operation::Create { name, bytes } => {
            url.append(name, false)?;
            if bytes.len() > LIMIT {
                return Err(TOO_LARGE);
            }
            body = bytes.to_vec();
            Action::Create
        }
        Operation::Get { name } => {
            url.append(name, false)?;
            Action::Get
        }
        Operation::Delete { name, etag } => {
            url.append(name, false)?;
            // Never silently downgrade a conditional delete to a blind one.
            if etag.is_some_and(|value| !strong_tag(value)) {
                return Err(PROTOCOL);
            }
            tag = etag;
            Action::Delete {
                conditional: tag.is_some(),
            }
        }
    };
    let exchange = Box::new(Exchange {
        action,
        url,
        auth: Some(basic(config.username, config.password)),
        folders,
        redirects: 0,
        checking,
    });
    if checking {
        exchange.ensure()
    } else {
        Ok(exchange.ask(body, tag))
    }
}

impl Exchange {
    fn ensure(mut self: Box<Self>) -> Result<Step, Failure> {
        self.action = if let Some(folder) = self.folders.next() {
            self.url.append(&folder, true)?;
            Action::Mkcol
        } else {
            // A collection already existing says nothing about read access.
            Action::List
        };
        Ok(self.ask(Vec::new(), None))
    }

    fn ask(self: Box<Self>, mut body: Vec<u8>, tag: Option<&str>) -> Step {
        let mut headers = Vec::new();
        if let Some(auth) = &self.auth {
            headers.push(("Authorization", auth.clone()));
        }
        let mut header = |key, value: &str| headers.push((key, Zeroizing::new(value.to_owned())));
        let method = match self.action {
            Action::List => {
                body = PROPFIND.to_vec();
                header("Content-Type", "application/xml; charset=utf-8");
                header("Depth", "1");
                "PROPFIND"
            }
            Action::Get => "GET",
            Action::Mkcol => "MKCOL",
            Action::Create => {
                header("Content-Type", "application/octet-stream");
                header("If-None-Match", "*");
                "PUT"
            }
            Action::Delete { .. } => {
                if let Some(value) = tag {
                    header("If-Match", value);
                }
                "DELETE"
            }
        };
        let request = Request {
            method,
            url: self.url.address(),
            headers,
            body,
            limit: LIMIT,
            follow: false,
        };
        Step::Ask {
            request,
            next: self,
        }
    }

    /// Consume the request's continuation. A transport failure, including an
    /// uncertain result of a write, ends the operation without replaying it.
    pub fn reply(mut self: Box<Self>, reply: Reply) -> Result<Step, Failure> {
        let (status, etag, location, body) = match reply {
            Reply::Http {
                status,
                etag,
                location,
                body,
            } => (status, etag, location, body),
            Reply::Certificate => return Err(Failure::new("CERTIFICATE")),
            Reply::Network => return Err(Failure::new("NETWORK")),
            Reply::TooLarge => return Err(TOO_LARGE),
        };
        let mut body = Zeroizing::new(body);
        match (&self.action, status) {
            (Action::Mkcol, 200 | 201 | 204 | 301 | 405) => self.ensure(),
            (Action::Create, 200 | 201 | 204) => Ok(Step::Created),
            (Action::Create, 412) => Ok(Step::Exists),
            (Action::Delete { .. }, 200 | 202 | 204 | 404) => Ok(Step::Done),
            (Action::Delete { conditional: true }, 412) => Err(Failure {
                failure: "CHANGED",
                status: 412,
            }),
            (Action::List | Action::Get, 300..=303 | 307 | 308) => {
                let target = location
                    .as_deref()
                    .and_then(|s| self.url.resolve(s.trim()))
                    .filter(|_| self.redirects < 20)
                    .ok_or_else(|| Failure::http(status))?;
                if !self.url.same_origin(&target) {
                    // A later redirect back must not reinstate the credentials.
                    self.auth = None;
                }
                self.url = target;
                self.redirects += 1;
                Ok(self.ask(Vec::new(), None))
            }
            (Action::Get, 200) | (Action::List, 207) if body.len() > LIMIT => Err(TOO_LARGE),
            (Action::Get, 200) => Ok(Step::Body {
                bytes: std::mem::take(&mut *body),
                etag: etag.filter(|value| strong_tag(value)),
            }),
            (Action::List, 207) => {
                let files = listing::parse(&body, &self.url)?;
                Ok(if self.checking {
                    Step::Done
                } else {
                    Step::Listed(files)
                })
            }
            _ => Err(Failure::http(status)),
        }
    }
}
