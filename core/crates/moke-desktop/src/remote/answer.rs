// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Keep secret strings out of the general command tree and its parser's
//! temporary string buffer, including when the command is rejected.
use std::borrow::Cow;
use zeroize::Zeroizing;

pub type InputText = Zeroizing<String>;

#[derive(Default)]
pub struct CommandSecrets {
    pub password: Option<InputText>,
    pub passphrase: Option<InputText>,
    pub pem: Option<InputText>,
}

/// Remove credentials before decoding the command. Leave their quotes in
/// place so the ordinary JSON parser still validates the entire structure.
/// Only top-level fields can supply credentials.
pub fn split_secrets(input: &[u8]) -> Option<(Cow<'_, [u8]>, CommandSecrets)> {
    let mut secrets = CommandSecrets::default();
    let mut header = Vec::new();
    let mut copied = 0;
    let mut depth = 0usize;
    let mut pos = 0;
    while let Some(&byte) = input.get(pos) {
        match byte {
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth = depth.checked_sub(1)?,
            b'"' => {
                let start = pos;
                pos = end(input, start)?;
                let mut colon = pos + 1;
                skip_spaces(input, &mut colon);
                if depth == 1 && input.get(colon) == Some(&b':') {
                    let key = &input[start..=pos];
                    let decoded;
                    let name = if key.contains(&b'\\') {
                        decoded = serde_json::from_slice::<String>(key).ok()?;
                        decoded.as_bytes()
                    } else {
                        &key[1..key.len() - 1]
                    };
                    let field = match name {
                        b"value" | b"password" => &mut secrets.password,
                        b"passphrase" => &mut secrets.passphrase,
                        b"pem" => &mut secrets.pem,
                        _ => {
                            pos += 1;
                            continue;
                        }
                    };
                    let mut quote = colon + 1;
                    skip_spaces(input, &mut quote);
                    if field.is_some() || input.get(quote) != Some(&b'"') {
                        return None;
                    }
                    pos = end(input, quote)?;
                    *field = Some(decode(std::str::from_utf8(&input[quote + 1..pos]).ok()?)?);
                    header.extend_from_slice(&input[copied..=quote]);
                    copied = pos;
                }
            }
            _ => (),
        }
        pos += 1;
    }
    let data = if copied == 0 {
        Cow::Borrowed(input)
    } else {
        header.extend_from_slice(&input[copied..]);
        Cow::Owned(header)
    };
    Some((data, secrets))
}

fn skip_spaces(bytes: &[u8], pos: &mut usize) {
    while matches!(bytes.get(*pos), Some(b' ' | b'\t' | b'\r' | b'\n')) {
        *pos += 1;
    }
}

fn end(bytes: &[u8], quote: usize) -> Option<usize> {
    let mut pos = quote + 1;
    loop {
        match bytes.get(pos)? {
            b'"' => return Some(pos),
            b'\\' => pos += 2,
            _ => pos += 1,
        }
    }
}

fn unit(chars: &mut std::str::Chars<'_>) -> Option<u16> {
    let mut n = 0;
    for _ in 0..4 {
        n = n * 16 + chars.next()?.to_digit(16)? as u16;
    }
    Some(n)
}

/// RFC 8259 section 7. Decode directly into wiping storage.
fn decode(text: &str) -> Option<InputText> {
    // Decoding never grows beyond the wire length. No prior allocation
    // containing part of the password is released on a resize.
    let mut out = InputText::new(String::with_capacity(text.len()));
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        out.push(match c {
            '\\' => match chars.next()? {
                c @ ('"' | '\\' | '/') => c,
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                'b' => '\x08',
                'f' => '\x0c',
                'u' => {
                    let first = unit(&mut chars)?;
                    if (0xd800..=0xdbff).contains(&first) {
                        if chars.next()? != '\\' || chars.next()? != 'u' {
                            return None;
                        }
                        char::decode_utf16([first, unit(&mut chars)?])
                            .next()?
                            .ok()?
                    } else {
                        char::from_u32(first.into())?
                    }
                }
                _ => return None,
            },
            '\0'..='\x1f' => return None,
            c => c,
        });
    }
    Some(out)
}

#[test]
fn passwords_never_enter_the_command_tree() {
    for wire in [
        r#"{"value":"a\\\"b\\\\c","op":"answer"}"#,
        r#"{"op":"answer","v\u0061lue" : "\ud83d\ude00\t\u4e2d"}"#,
        r#"{"op":"answer","value":"  中文  "}"#,
    ] {
        let want = serde_json::from_str::<serde_json::Value>(wire).unwrap();
        let (header, secrets) = split_secrets(wire.as_bytes()).unwrap();
        assert_eq!(want["value"], secrets.password.unwrap().as_str());
        let command: serde_json::Value = serde_json::from_slice(&header).unwrap();
        assert_eq!(command["value"], "");
    }
    let host = r#"{"op":"saveHost","password":"\u0061 b","name":"n"}"#;
    let (header, secrets) = split_secrets(host.as_bytes()).unwrap();
    assert_eq!(&*secrets.password.unwrap(), "a b");
    assert!(!String::from_utf8_lossy(&header).contains("b\","));
    let import = br#"{"op":"saveKey","pem":"first\nlast","passphrase":"a\u0022b"}"#;
    let (header, secrets) = split_secrets(import).unwrap();
    assert_eq!(&*secrets.pem.unwrap(), "first\nlast");
    assert_eq!(&*secrets.passphrase.unwrap(), "a\"b");
    assert_eq!(&*header, br#"{"op":"saveKey","pem":"","passphrase":""}"#);
    for invalid in [
        r#"{"value":"first","value":"second"}"#,
        r#"{"value":"\uD800"}"#,
        r#"{"value":"\q"}"#,
        r#"{"value":false}"#,
    ] {
        assert!(split_secrets(invalid.as_bytes()).is_none());
    }
}
