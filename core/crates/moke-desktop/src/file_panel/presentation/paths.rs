// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Each segment has separate display text and a lossless navigation target.
//! Only the native control knows which middle segments fit.
use super::*;
use moke_domain::files::{Parent, System, display_name, local_system, split_path};
use std::{ffi::OsStr, path::PathBuf};

#[derive(Debug, PartialEq)]
pub struct Segment {
    pub label: String,
    pub path: PathBuf,
}

impl Segment {
    fn new(label: &str, path: impl Into<PathBuf>) -> Self {
        Self {
            label: display_name(label),
            path: path.into(),
        }
    }
    pub(crate) fn value(&self) -> Value {
        json!({"title":self.label,"path":events::key(self.path.as_os_str())})
    }
}

#[derive(Debug, Default)]
pub struct Trail {
    pub segments: Vec<Segment>,
    pub parent: bool,
    pub short: String,
}

impl Trail {
    fn windows(path: &str, home: Option<&str>) -> Option<Self> {
        let parts = split_path(System::Windows, path)?;
        let parent = parts.parent() != Parent::Root;
        let mut full = parts.root.clone();
        let mut segments = vec![Segment::new(&full, &full)];
        for part in parts.names {
            if !full.ends_with('\\') {
                full.push('\\');
            }
            full.push_str(&part);
            segments.push(Segment::new(&part, &full));
        }
        Some(Self::fold(segments, home, parent, "\\"))
    }

    fn fold(mut segments: Vec<Segment>, home: Option<&str>, parent: bool, sep: &str) -> Self {
        if let Some(home) = home.filter(|p| !p.is_empty())
            && let Some(i) = segments
                .iter()
                .position(|s| s.path.as_os_str() == OsStr::new(home))
            && i > 0
        {
            segments.drain(..i);
            segments[0].label = "~".into();
        }
        let mut short = String::new();
        for segment in &segments {
            if !short.is_empty() && !short.ends_with(sep) {
                short.push_str(sep);
            }
            short.push_str(&segment.label);
        }
        Self {
            segments,
            parent,
            short,
        }
    }

    pub fn new(path: &files::Path, home: Option<&str>, system: System) -> Self {
        match path {
            files::Path::Home | files::Path::Roots => Self::default(),
            files::Path::Remote(path) => {
                // Remote paths always use slash, including on Windows.
                let mut segments = vec![Segment::new("/", "/")];
                let mut end = 0;
                for part in path.split('/') {
                    end += part.len();
                    if !part.is_empty() {
                        segments.push(Segment::new(part, &path[..end]));
                    }
                    end += 1;
                }
                Self::fold(segments, home, path != "/", "/")
            }
            files::Path::Local(path) => {
                if system == System::Windows
                    && let Some(s) = path.to_str()
                {
                    return Self::windows(s, home).unwrap_or_default();
                }
                // Native ancestors preserve non-Unicode bytes and UTF-16
                // units. Never construct an ancestor from its label.
                let mut segments: Vec<_> = path
                    .ancestors()
                    .filter(|p| !p.as_os_str().is_empty())
                    .map(|p| {
                        Segment::new(&p.file_name().unwrap_or(p.as_os_str()).to_string_lossy(), p)
                    })
                    .collect();
                segments.reverse();
                Self::fold(
                    segments,
                    home,
                    path.parent().is_some(),
                    if system == System::Windows { "\\" } else { "/" },
                )
            }
        }
    }
}

pub fn places(system: System, volumes: Vec<Segment>, zh: bool) -> Vec<Place> {
    let mut out = vec![Place::Home(label("home", zh))];
    if system != System::Windows {
        out.push(Place::Directory(Segment::new("/", "/")));
    }
    for volume in volumes {
        if (system == System::MacOS && !volume.path.starts_with("/Volumes"))
            || volume.path.as_os_str().is_empty()
            || volume.path == std::path::Path::new("/")
        {
            continue;
        }
        out.push(Place::Directory(volume));
    }
    out
}

pub enum Place {
    Home(&'static str),
    Directory(Segment),
}

pub(super) fn locations(q: &Value, zh: bool) -> Option<Value> {
    let volumes = q["volumes"]
        .as_array()?
        .iter()
        .filter_map(|v| {
            let name: command::Name = serde_json::from_value(v["path"].clone()).ok()?;
            let path = PathBuf::from(name.key().to_os_string());
            let title = match v["title"].as_str() {
                Some(text) => display_name(text),
                None => events::label(path.as_os_str()),
            };
            Some(Segment { label: title, path })
        })
        .collect();
    let items: Vec<_> = places(local_system(), volumes, zh)
        .into_iter()
        .map(|p| match p {
            Place::Home(title) => json!({"title":title,"action":"home"}),
            Place::Directory(segment) => segment.value(),
        })
        .collect();
    Some(json!({"items":items}))
}

pub fn drop_label(remote: bool, host: &str, short: &str, folder: Option<&str>, zh: bool) -> String {
    let mut text = if remote {
        format!("{} {host}:{short}", label("uploadTo", zh))
    } else {
        format!("{} {short}", label("copyTo", zh))
    };
    if let Some(name) = folder {
        let sep = if remote || !cfg!(windows) { '/' } else { '\\' };
        if !short.ends_with(sep) {
            text.push(sep)
        }
        text.push_str(name);
    }
    text
}
