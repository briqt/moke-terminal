// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Incremental HTTP/1 response framing (RFC 9112, sections 6 and 7).
//! Only a complete final response can be passed back to the caller.
use super::{Bytes, Response, Result};
use zeroize::Zeroizing;

const FIELDS: usize = 64 * 1024;

enum Stage {
    Status,
    Headers,
    Fixed(usize),
    UntilClose,
    Size,
    Chunk(usize),
    Separator,
    Trailers,
}

pub(super) struct Decoder<'a> {
    method: &'a str,
    limit: usize,
    answer: Response,
    stage: Stage,
    line: Bytes,
    fields: usize,
    extensions: usize,
    length: Option<usize>,
    chunked: bool,
    http11: bool,
}

impl<'a> Decoder<'a> {
    pub fn new(method: &'a str, limit: usize) -> Self {
        Self {
            method,
            limit,
            answer: Response::default(),
            stage: Stage::Status,
            line: Zeroizing::new(Vec::with_capacity(FIELDS)),
            fields: FIELDS,
            extensions: FIELDS,
            length: None,
            chunked: false,
            http11: false,
        }
    }

    // EOF delimits a body only when the server supplied neither framing header.
    pub fn eof(self) -> Result<Response> {
        match self.stage {
            Stage::UntilClose => Ok(self.answer),
            _ => Err("network"),
        }
    }

    pub fn push(&mut self, mut input: &[u8]) -> Result<Option<Response>> {
        while !input.is_empty() {
            match &mut self.stage {
                Stage::UntilClose => {
                    if input.len() > self.limit - self.answer.body.len() {
                        return Err("large");
                    }
                    self.answer.body.extend_from_slice(input);
                    break;
                }
                Stage::Fixed(left) | Stage::Chunk(left) => {
                    let n = input.len().min(*left);
                    self.answer.body.extend_from_slice(&input[..n]);
                    input = &input[n..];
                    *left -= n;
                    if *left == 0 {
                        if matches!(self.stage, Stage::Fixed(_)) {
                            if !input.is_empty() {
                                return Err("network");
                            }
                            return Ok(Some(std::mem::take(&mut self.answer)));
                        }
                        self.stage = Stage::Separator;
                    }
                }
                _ => {
                    let end = input.iter().position(|b| *b == b'\n');
                    let count = end.map_or(input.len(), |n| n + 1);
                    let bound = if matches!(self.stage, Stage::Size | Stage::Separator) {
                        8192
                    } else {
                        FIELDS
                    };
                    if self.line.len() + count > bound {
                        return Err("invalid");
                    }
                    self.line.extend_from_slice(&input[..count]);
                    input = &input[count..];
                    if end.is_none() {
                        break;
                    }
                    let mut bytes = std::mem::take(&mut self.line);
                    let line = bytes.strip_suffix(b"\r\n").ok_or("invalid")?;
                    if line.iter().any(|b| (*b < 32 && *b != b'\t') || *b == 127) {
                        return Err("invalid");
                    }
                    if self.line_complete(line)? {
                        return Ok(Some(std::mem::take(&mut self.answer)));
                    }
                    bytes.clear();
                    self.line = bytes;
                }
            }
        }
        Ok(None)
    }

    fn line_complete(&mut self, line: &[u8]) -> Result<bool> {
        if matches!(self.stage, Stage::Status | Stage::Headers | Stage::Trailers) {
            self.fields = self.fields.checked_sub(line.len() + 2).ok_or("invalid")?;
        }
        match self.stage {
            Stage::Status => {
                let mut parts = line.split(|b| *b == b' ');
                self.http11 = match parts.next() {
                    Some(b"HTTP/1.1") => true,
                    Some(b"HTTP/1.0") => false,
                    _ => return Err("invalid"),
                };
                let code = parts.next().ok_or("invalid")?;
                if code.len() != 3 || !code.iter().all(u8::is_ascii_digit) {
                    return Err("invalid");
                }
                self.answer.status = std::str::from_utf8(code)
                    .ok()
                    .and_then(|s| s.parse().ok())
                    .filter(|n| (100..=599).contains(n))
                    .ok_or("invalid")?;
                self.stage = Stage::Headers;
            }
            Stage::Headers if line.is_empty() => {
                let status = self.answer.status;
                if status < 200 {
                    // Switching protocol is a terminal upgrade, not an interim
                    // response to any of the supported requests.
                    if status == 101 || self.length.is_some() || self.chunked {
                        return Err("invalid");
                    }
                    self.answer = Response::default();
                    self.stage = Stage::Status;
                } else if !matches!((self.method, status), ("GET", 200) | ("PROPFIND", 207)) {
                    return Ok(true);
                } else {
                    let size = self.length.unwrap_or(self.limit);
                    if size > self.limit {
                        return Err("large");
                    }
                    self.answer.body.reserve_exact(size);
                    self.stage = match (self.chunked, self.length) {
                        (true, None) => Stage::Size,
                        (false, None) => Stage::UntilClose,
                        (false, Some(0)) => return Ok(true),
                        (false, Some(n)) => Stage::Fixed(n),
                        _ => return Err("invalid"),
                    };
                }
            }
            Stage::Trailers if line.is_empty() => return Ok(true),
            Stage::Headers | Stage::Trailers => self.field(line)?,
            Stage::Size => {
                let split = line.iter().position(|b| *b == b';').unwrap_or(line.len());
                let number = line[..split].trim_ascii_end();
                self.extensions = self
                    .extensions
                    .checked_sub(line.len() - split)
                    .ok_or("invalid")?;
                if number.is_empty() || !number.iter().all(u8::is_ascii_hexdigit) {
                    return Err("invalid");
                }
                let n =
                    usize::from_str_radix(std::str::from_utf8(number).map_err(|_| "invalid")?, 16)
                        .map_err(|_| "large")?;
                if n > self.limit - self.answer.body.len() {
                    return Err("large");
                }
                self.stage = if n == 0 {
                    Stage::Trailers
                } else {
                    Stage::Chunk(n)
                };
            }
            Stage::Separator if line.is_empty() => self.stage = Stage::Size,
            _ => return Err("invalid"),
        }
        Ok(false)
    }

    fn field(&mut self, line: &[u8]) -> Result<()> {
        let at = line.iter().position(|b| *b == b':').ok_or("invalid")?;
        let name = &line[..at];
        if name.is_empty()
            || !name
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_|~".contains(b))
        {
            return Err("invalid");
        }
        let value = line[at + 1..].trim_ascii();
        let trailer = matches!(self.stage, Stage::Trailers);
        if name.eq_ignore_ascii_case(b"content-length") {
            if self.length.is_some()
                || self.chunked
                || trailer
                || value.is_empty()
                || !value.iter().all(u8::is_ascii_digit)
            {
                return Err("invalid");
            }
            self.length = Some(
                std::str::from_utf8(value)
                    .ok()
                    .and_then(|s| s.parse().ok())
                    .ok_or("large")?,
            );
        } else if name.eq_ignore_ascii_case(b"transfer-encoding") {
            if self.length.is_some()
                || self.chunked
                || trailer
                || !self.http11
                || !value.eq_ignore_ascii_case(b"chunked")
            {
                return Err("invalid");
            }
            self.chunked = true;
        } else if name.eq_ignore_ascii_case(b"location") && (300..400).contains(&self.answer.status)
        {
            if self.answer.location.is_some() {
                return Err("invalid");
            }
            self.answer.location = Some(
                std::str::from_utf8(value)
                    .map_err(|_| "invalid")?
                    .to_owned(),
            );
        } else if name.eq_ignore_ascii_case(b"etag") {
            if self.answer.etag.is_some() {
                return Err("invalid");
            }
            self.answer.etag = Some(
                std::str::from_utf8(value)
                    .map_err(|_| "invalid")?
                    .to_owned(),
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn receive<'a>(pieces: impl IntoIterator<Item = &'a [u8]>, limit: usize) -> Result<Response> {
        let mut parser = Decoder::new("PROPFIND", limit);
        for piece in pieces {
            if let Some(reply) = parser.push(piece)? {
                return Ok(reply);
            }
        }
        parser.eof()
    }

    #[test]
    fn chunked_listing_with_interim_responses_at_every_split() {
        let stream=b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 103 Early Hints\r\nLink: </help>\r\n\r\nHTTP/1.1 207 Multi-Status\r\nTransfer-Encoding: Chunked\r\n\r\n3;id=one\r\n<xy\r\nA ; tag=\"foo; bar\"\r\n>1234</xy>\r\n0;last\r\nX-Count: 2\r\nETag: \"a\"\r\n\r\n";
        let check = |reply: Response| {
            assert_eq!(reply.status, 207);
            assert_eq!(reply.etag.as_deref(), Some("\"a\""));
            assert_eq!(reply.body.as_slice(), b"<xy>1234</xy>");
        };
        for i in 0..=stream.len() {
            check(receive([&stream[..i], &stream[i..]], 13).unwrap());
            if i != stream.len() {
                assert!(receive([&stream[..i]], 13).is_err(), "prefix {i}")
            }
        }
        check(receive(stream.chunks(1), 13).unwrap());
        assert_eq!(receive(stream.chunks(1), 12).err(), Some("large"));
    }

    #[test]
    fn reject_conflicting_lengths_and_incomplete_chunks() {
        for headers in [
            "Content-Length: 0\r\nTransfer-Encoding: chunked",
            "Transfer-Encoding: chunked\r\nContent-Length: 0",
            "Transfer-Encoding: chunked, chunked",
            "Transfer-Encoding: chunked\r\nTransfer-Encoding: chunked",
            "Transfer-Encoding : chunked",
        ] {
            let input = format!("HTTP/1.1 207 Multi-Status\r\n{headers}\r\n\r\n0\r\n\r\n");
            assert_eq!(
                receive(input.as_bytes().chunks(2), 20).err(),
                Some("invalid")
            );
        }
        for body in [
            "-1\r\n",
            "+1\r\n",
            "00X\r\n",
            "0\n\n",
            "1\r\nx\r0\r\n\r\n",
            "1\r\nx\r\n0\r\nContent-Length: 1\r\n\r\n",
            "0\r\nbad trailer\r\n\r\n",
            "1\r\nx\r\n0\r\n",
        ] {
            let input =
                format!("HTTP/1.1 207 Multi-Status\r\nTransfer-Encoding: chunked\r\n\r\n{body}");
            assert!(receive(input.as_bytes().chunks(3), 20).is_err(), "{body:?}");
        }
        let interim = "HTTP/1.1 103 Early Hints\r\n\r\n".repeat(3000);
        assert_eq!(
            receive(interim.as_bytes().chunks(1024), 100).err(),
            Some("invalid")
        );
    }
}
