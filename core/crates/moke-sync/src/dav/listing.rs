// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{
    Failure, RemoteFile, Url, strong_tag,
    xml::{self, Element},
};
use crate::backup_name::{days_in_month, is_backup_name};

impl Element<'_> {
    fn named<'a>(&'a self, name: &'static str) -> impl Iterator<Item = &'a Self> {
        self.children.iter().filter(move |e| e.name == name)
    }

    fn field(&self, name: &'static str) -> Option<&str> {
        self.named(name).next().map(|e| e.text.trim())
    }

    fn status(&self) -> Option<u16> {
        let code = self.field("status")?.split_ascii_whitespace().nth(1)?;
        (code.len() == 3).then(|| code.parse().ok())?
    }

    fn refusal(&self) -> Option<Failure> {
        let mut seen = false;
        let mut error = None;
        for status in self.named("propstat").filter_map(Self::status) {
            seen = true;
            match status {
                200..=299 => return None,
                // An absent property does not mean the collection is absent.
                404 => (),
                _ => {
                    error.get_or_insert(Failure::http(status));
                }
            }
        }
        if seen {
            error
        } else {
            self.status()
                .filter(|s| !(200..=299).contains(s))
                .map(Failure::http)
        }
    }

    fn file(&self, name: String) -> Option<RemoteFile> {
        let mut size = None;
        let mut modified = None;
        let mut tag = None;
        for p in self
            .named("propstat")
            .filter(|s| s.field("status").is_none_or(|v| v.is_empty()) || s.status() == Some(200))
            .flat_map(|s| s.named("prop"))
        {
            if p.named("resourcetype")
                .any(|t| t.named("collection").next().is_some())
            {
                return None;
            }
            size = size.or_else(|| p.field("getcontentlength")?.parse().ok());
            modified = modified.or_else(|| p.field("getlastmodified"));
            tag = tag.or_else(|| p.field("getetag"));
        }
        Some(RemoteFile {
            name,
            size: size.unwrap_or(-1),
            modified_millis: modified.and_then(http_date),
            etag: tag.filter(|s| strong_tag(s)).map(str::to_owned),
        })
    }
}

pub(super) fn parse(bytes: &[u8], directory: &Url) -> Result<Vec<RemoteFile>, Failure> {
    let root = xml::parse(bytes)?;
    let mut files = vec![];
    for item in root.named("response") {
        let Some(name) = item.field("href").and_then(|s| directory.member(s)) else {
            continue;
        };
        if name.is_empty() {
            if let Some(failure) = item.refusal() {
                return Err(failure);
            }
        } else if is_backup_name(&name)
            && let Some(file) = item.file(name)
        {
            files.push(file);
        }
    }
    Ok(files)
}

// RFC 1123 as used by WebDAV. A bad optional date leaves the file usable.
fn http_date(value: &str) -> Option<i64> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    let (weekday, date) = match value.split_once(',') {
        Some((day, date)) => (Some(day), date),
        None => (None, value),
    };
    let mut parts = date.split_ascii_whitespace();
    let day: u8 = parts.next()?.parse().ok()?;
    let mon = parts.next()?;
    let month = MONTHS.iter().position(|s| s.eq_ignore_ascii_case(mon))? as u8 + 1;
    let year: i32 = parts.next()?.parse().ok()?;
    if !(1..=9999).contains(&year) || !(1..=days_in_month(year, month)?).contains(&day) {
        return None;
    }
    let y = i64::from(year) - 1;
    let mut days = 365 * y + y / 4 - y / 100 + y / 400 + i64::from(day) - 1 - 719_162;
    for m in 1..month {
        days += i64::from(days_in_month(year, m)?);
    }
    if weekday.is_some_and(|s| !s.eq_ignore_ascii_case(DAYS[days.rem_euclid(7) as usize])) {
        return None;
    }
    let pair = |s: &str| -> Option<i64> {
        if s.len() != 2 || !s.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        s.parse().ok()
    };
    let mut clock = parts.next()?.split(':');
    let h = pair(clock.next()?)?;
    let m = pair(clock.next()?)?;
    let s = pair(clock.next().unwrap_or("00"))?;
    if h > 23 || m > 59 || s > 59 || clock.next().is_some() {
        return None;
    }
    let zone = parts.next()?;
    let offset = if zone.eq_ignore_ascii_case("GMT") {
        0
    } else {
        let sign = match zone.as_bytes().first()? {
            b'+' => 1,
            b'-' => -1,
            _ => return None,
        };
        let h = pair(zone.get(1..3)?)?;
        let m = pair(zone.get(3..).unwrap_or("00"))?;
        if h > 18 || m > 59 || (h == 18 && m != 0) {
            return None;
        }
        sign * (h * 60 + m)
    };
    parts
        .next()
        .is_none()
        .then_some((((days * 24 + h) * 60 + m - offset) * 60 + s) * 1000)
}
