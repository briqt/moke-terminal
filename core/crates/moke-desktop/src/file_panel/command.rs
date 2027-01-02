// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Parse on the panel worker. Native names round-trip even when a label
//! cannot represent them. The selected directory never comes from a row.
use super::*;
use serde::Deserialize;
use std::ffi::OsString;

#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum Name {
    Text(String),
    #[cfg(unix)]
    Raw(Vec<u8>),
    #[cfg(windows)]
    Raw(Vec<u16>),
}

impl Name {
    pub(super) fn key(self) -> Key {
        let name: OsString = match self {
            Self::Text(s) => s.into(),
            #[cfg(unix)]
            Self::Raw(v) => {
                use std::os::unix::ffi::OsStringExt;
                OsString::from_vec(v)
            }
            #[cfg(windows)]
            Self::Raw(v) => {
                use std::os::windows::ffi::OsStringExt;
                OsString::from_wide(&v)
            }
        };
        name.into()
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum Command {
    Show,
    Refresh,
    Follow,
    Home,
    Roots,
    Parent,
    Navigate {
        path: Name,
        #[serde(default)]
        typed: bool,
    },
    Enter {
        key: Name,
    },
    View {
        sort: String,
        reverse: bool,
        hidden: bool,
        filter: String,
    },
    Select {
        keys: Vec<Name>,
        selected: bool,
    },
    SelectAll {
        selected: bool,
        count: usize,
        hidden: bool,
        filter: String,
    },
    CopySelection {
        count: usize,
    },
    Anchor {
        key: Option<Name>,
        offset: i32,
    },
    Interaction {
        reason: String,
        active: bool,
    },
    Create {
        folder: bool,
    },
    Rename {
        key: Name,
    },
    Draft {
        text: String,
    },
    Submit {
        text: String,
    },
    CancelEdit,
    Delete {
        keys: Vec<Name>,
    },
    Stop {
        request: u64,
    },
    Answer {
        request: u64,
        choice: String,
    },
    Preview {
        key: Name,
    },
    Reload,
    Back,
    Open {
        key: Name,
        /// Opaque application choice retained by the native file picker.
        handler: Option<u64>,
    },
    Reveal {
        key: Option<Name>,
    },
    CopyPath {
        keys: Vec<Name>,
    },
    InsertPath {
        keys: Vec<Name>,
    },
    Import {
        into: Option<Name>,
        #[serde(default)]
        folders: bool,
    },
    Download {
        keys: Vec<Name>,
        choose: bool,
    },
    Transfer {
        task: String,
        operation: String,
    },
}

impl Command {
    pub(super) fn parse(view: u64, mut args: Value) -> Result<(Self, Option<u64>)> {
        let fields = args.as_object_mut().ok_or(INVALID)?;
        if fields.remove("op").as_ref().and_then(Value::as_str) != Some("files")
            || fields.remove("view").and_then(|v| v.as_u64()) != Some(view)
            || !moke_app::workspace::valid_view(view)
        {
            return Err(INVALID);
        }
        let revision = fields
            .remove("revision")
            .map(|v| v.as_u64().ok_or(INVALID))
            .transpose()?;
        let command = serde_json::from_value(args).map_err(|_| INVALID)?;
        Ok((command, revision))
    }
}

pub(super) fn decision(word: &str) -> Result<Decision> {
    Ok(match word {
        "cancel" => Decision::Cancel,
        "delete" => Decision::Delete,
        "overwrite" => Decision::Overwrite,
        "skip" => Decision::Skip,
        "keepBoth" => Decision::KeepBoth,
        "restartUpload" => Decision::RestartUpload,
        "restartDownload" => Decision::RestartDownload,
        _ => return Err(INVALID),
    })
}

pub(super) fn word(decision: Decision) -> &'static str {
    match decision {
        Decision::Cancel => "cancel",
        Decision::Delete => "delete",
        Decision::Overwrite => "overwrite",
        Decision::Skip => "skip",
        Decision::KeepBoth => "keepBoth",
        Decision::RestartUpload => "restartUpload",
        Decision::RestartDownload => "restartDownload",
    }
}
