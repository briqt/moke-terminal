// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! One HTTPS request via GIO with system proxies and certificate validation.
mod response;
use response::Decoder;

use super::*;
use std::time::Duration;
use zeroize::Zeroizing;

type Result<T> = std::result::Result<T, &'static str>;
pub(super) type Bytes = Zeroizing<Vec<u8>>;

#[derive(Default)]
pub(super) struct Response {
    pub status: u16,
    pub location: Option<String>,
    pub etag: Option<String>,
    pub body: Bytes,
}

pub(super) fn reason(error: glib::Error) -> &'static str {
    if error.matches(gio::IOErrorEnum::TimedOut) {
        "timeout"
    } else if error.matches(gio::TlsError::Unavailable) {
        "tlsUnavailable"
    } else if error.matches(gio::TlsError::BadCertificate) {
        "certificate"
    } else {
        "network"
    }
}

// GIO owns each buffer until its completion callback, even after cancellation.
struct Remaining(Bytes, usize);
impl AsRef<[u8]> for Remaining {
    fn as_ref(&self) -> &[u8] {
        &self.0[self.1..]
    }
}

async fn write(stream: &gio::OutputStream, data: Bytes) -> Result<()> {
    let mut part = Remaining(data, 0);
    while !part.as_ref().is_empty() {
        let (mut sent, n) = glib::future_with_timeout(
            Duration::from_secs(60),
            stream.write_future(part, glib::Priority::DEFAULT),
        )
        .await
        .map_err(|_| "timeout")?
        .map_err(|(_, e)| reason(e))?;
        if n == 0 {
            return Err("network");
        }
        sent.1 += n;
        part = sent;
    }
    Ok(())
}

fn request(uri: &glib::Uri, method: &str, headers: &[(&str, &str)], size: usize) -> Result<Bytes> {
    let name = uri.host().ok_or("invalid")?;
    if uri.scheme() != "https"
        || uri.userinfo().is_some()
        || name.is_empty()
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-_:".contains(&c))
        || !matches!(method, "GET" | "PROPFIND" | "MKCOL" | "DELETE" | "PUT")
    {
        return Err("invalid");
    }
    let mut host = if name.contains(':') {
        format!("[{name}]")
    } else {
        name.to_string()
    };
    if !matches!(uri.port(), -1 | 443) {
        host.push_str(&format!(":{}", uri.port()));
    }
    let mut path = uri.path().to_string();
    if let Some(query) = uri.query() {
        path.push('?');
        path.push_str(&query);
    }
    if !path.starts_with('/') || path.bytes().any(|c| !(33..=126).contains(&c)) {
        return Err("invalid");
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(
        256 + path.len()
            + host.len()
            + headers
                .iter()
                .map(|(k, v)| k.len() + v.len() + 4)
                .sum::<usize>(),
    ));
    write!(
        &mut *bytes,
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n"
    )
    .unwrap();
    for &(key, value) in headers {
        if !matches!(
            key,
            "Authorization"
                | "User-Agent"
                | "Accept"
                | "Content-Type"
                | "If-Match"
                | "If-None-Match"
                | "Depth"
        ) || value.bytes().any(|b| !(32..=126).contains(&b))
        {
            return Err("invalid");
        }
        write!(&mut *bytes, "{key}: {value}\r\n").unwrap();
    }
    if method != "GET" {
        write!(&mut *bytes, "Content-Length: {size}\r\n").unwrap();
    }
    bytes.extend_from_slice(b"\r\n");
    Ok(bytes)
}

async fn read(input: gio::InputStream, method: &str, limit: usize) -> Result<Response> {
    let mut block = Zeroizing::new(vec![0u8; 32 * 1024]);
    let mut decoder = Decoder::new(method, limit);
    loop {
        let (buffer, n) = glib::future_with_timeout(
            Duration::from_secs(60),
            input.read_future(block, glib::Priority::DEFAULT),
        )
        .await
        .map_err(|_| "timeout")?
        .map_err(|(_, e)| reason(e))?;
        block = buffer;
        if n == 0 {
            return decoder.eof();
        }
        if let Some(answer) = decoder.push(&block[..n])? {
            return Ok(answer);
        }
    }
}

pub(super) async fn send(
    uri: &glib::Uri,
    method: &str,
    headers: &[(&str, &str)],
    body: Bytes,
    limit: usize,
) -> Result<Response> {
    let head = request(uri, method, headers, body.len())?;
    if !gio::TlsBackend::default().supports_tls() {
        return Err("tlsUnavailable");
    }
    let client = gio::SocketClient::new();
    client.set_tls(true);
    client.set_timeout(60);
    let connection = glib::future_with_timeout(
        Duration::from_secs(15),
        client.connect_to_uri_future(&uri.to_str(), 443),
    )
    .await
    .map_err(|_| "timeout")?
    .map_err(reason)?;
    let output = connection.output_stream();
    write(&output, head).await?;
    write(&output, body).await?;
    read(connection.input_stream(), method, limit).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_headers_are_framed_once() {
        let uri = |s: &str| glib::Uri::parse(s, glib::UriFlags::ENCODED).unwrap();
        let path = uri("https://[::1]:8443/a%23b?test=1");
        let headers = [
            ("If-None-Match", "*"),
            ("Content-Type", "application/octet-stream"),
        ];
        let head = request(&path, "PUT", &headers, 257).unwrap();
        assert_eq!(&*head,b"PUT /a%23b?test=1 HTTP/1.1\r\nHost: [::1]:8443\r\nConnection: close\r\nIf-None-Match: *\r\nContent-Type: application/octet-stream\r\nContent-Length: 257\r\n\r\n");
        assert!(request(&uri("http://example.com/"), "GET", &[], 0).is_err());
        assert!(request(&uri("https://user@example.com/"), "GET", &[], 0).is_err());
        assert!(request(&path, "DELETE", &[("If-Match", "x\r\nY: z")], 0).is_err());
        assert!(request(&path, "GET", &[("Host", "other.example.com")], 0).is_err());
    }

    #[test]
    fn response_limits_and_incomplete_transfers() {
        let read_bytes = |method: &str, bytes: &[u8], limit| {
            let input = gio::MemoryInputStream::from_bytes(&glib::Bytes::from(bytes));
            glib::MainContext::new().block_on(read(input.upcast(), method, limit))
        };
        let redirect = read_bytes(
            "GET",
            b"HTTP/1.1 307 Redirect\r\nLocation: /new\r\nContent-Length: 100\r\n\r\n",
            5,
        )
        .unwrap();
        assert_eq!(redirect.location.as_deref(), Some("/new"));
        let reply = read_bytes(
            "GET",
            b"HTTP/1.0 200 OK\r\neTAG: \"v1\"\r\nContent-Length: 3\r\n\r\n\x00\xffx",
            3,
        )
        .unwrap();
        assert_eq!(reply.etag.as_deref(), Some("\"v1\""));
        assert_eq!(&*reply.body, b"\x00\xffx");
        let mut large = b"HTTP/1.0 207 Multi-Status\r\n\r\n".to_vec();
        large.resize(70000, 1);
        assert_eq!(read_bytes("PROPFIND", &large, 60000).err(), Some("large"));
        assert_eq!(
            read_bytes("GET", b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\n", 3).err(),
            Some("large")
        );
        assert_eq!(
            read_bytes("GET", b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nab", 3).err(),
            Some("network")
        );
        for bad in [
            "Transfer-Encoding: gzip",
            "Content-Length: 2\r\nContent-Length: 3",
            "Content-Length: -1",
            "ETag: a\r\nETag: b",
        ] {
            assert!(
                read_bytes(
                    "GET",
                    format!("HTTP/1.1 200 OK\r\n{bad}\r\n\r\n").as_bytes(),
                    3
                )
                .is_err()
            );
        }
    }
}
