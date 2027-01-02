// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! The shell reports actions and choices. It cannot return an opened
//! descriptor, a grant, a destination identity or a disk verification.
use super::*;
use command::Name;
use serde::Deserialize;

#[derive(Clone, Copy)]
enum Kind {
    Trash,
    Sources,
    Parent,
    Save,
    Action,
}

pub struct NativeRequest {
    pane: PaneId,
    id: u64,
    kind: Kind,
    body: Value,
    receipt: Receipt,
}
pub enum NativeResult {
    Reply(Reply),
    Sources(Vec<PathBuf>),
    Destination(PathBuf),
    Parent(PathBuf),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Report {
    op: String,
    view: PaneId,
    action: String,
    request: u64,
    result: Reported,
}
#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "camelCase", deny_unknown_fields)]
enum Reported {
    Moved {},
    Unavailable {},
    Cancelled {},
    Ok {},
    Refused { code: String },
    Sources { paths: Vec<Name> },
    Destination { path: Name },
}

fn path(name: Name) -> Result<PathBuf> {
    let key = name.key();
    let p = std::path::Path::new(key.as_ref());
    if !p.is_absolute() || key.as_encoded_bytes().contains(&0) {
        return Err(INVALID);
    }
    Ok(p.to_owned())
}
fn error(code: &str) -> Result<disk::Error> {
    use disk::Error::*;
    Ok(match code {
        "files.fileDenied" => Denied,
        "files.inUse" => InUse,
        "files.readOnly" => ReadOnly,
        "files.diskDisconnected" => Disconnected,
        "files.notDownloaded" => Offline,
        "files.itemMissing" => Missing,
        "files.locationTimeout" => Timeout,
        "files.full" => Full,
        "files.unsupportedItem" => Unsupported,
        "files.deleteFailed" | "files.localRead" => Io,
        _ => return Err(INVALID),
    })
}

impl Job {
    /// The host rechecks the input focus and native selection before
    /// publishing. The returned object owns the receipt until answered.
    pub fn native(self) -> Result<NativeRequest> {
        let (pane, kind, mut body) = match &self.work {
            Work::Trash { pane, item, .. } => (
                *pane,
                Kind::Trash,
                json!({"operation":"trash","path":events::key(item.directory().path().join(item.name()).as_os_str())}),
            ),
            Work::Native { pane, action, .. } => {
                let (kind, body) = match action {
                    Native::Copy(text) => (Kind::Action, json!({"operation":"copy","text":text})),
                    Native::Insert(text) => {
                        (Kind::Action, json!({"operation":"insert","text":text}))
                    }
                    Native::Open(item, handler) => (
                        Kind::Action,
                        json!({"operation":"open","handler":handler,"path":events::key(item.directory().path().join(item.name()).as_os_str())}),
                    ),
                    Native::Launch(token, handler) => (
                        Kind::Action,
                        json!({"operation":"launch","token":token,"handler":handler}),
                    ),
                    Native::Reveal(path) => (
                        Kind::Action,
                        json!({"operation":"reveal","path":events::key(path.as_os_str())}),
                    ),
                    Native::ChooseSources => (Kind::Sources, json!({"operation":"chooseSources"})),
                    Native::ChooseFolders => (Kind::Sources, json!({"operation":"chooseFolders"})),
                    Native::ChooseDirectory => {
                        (Kind::Parent, json!({"operation":"chooseDirectory"}))
                    }
                    Native::SaveAs(name) => (Kind::Save, json!({"operation":"saveAs","name":name})),
                };
                (*pane, kind, body)
            }
            _ => return Err(INVALID),
        };
        let receipt = self.receipt.ok_or(INVALID)?;
        let id = receipt.id();
        body["kind"] = "native".into();
        body["request"] = id.into();
        Ok(NativeRequest {
            pane,
            id,
            kind,
            body,
            receipt,
        })
    }
}

impl NativeRequest {
    pub fn id(&self) -> u64 {
        self.id
    }
    pub fn publish<W: Wake>(&mut self, events: &Events<W>) {
        if !self.body.is_null() {
            events.notify(self.pane, "files", self.body.take());
        }
    }
    /// Reject mismatched replies without taking the pending request.
    /// The host resolves selected paths to native grants on its I/O worker.
    pub fn decode(&self, args: Value) -> Result<NativeResult> {
        let r: Report = serde_json::from_value(args).map_err(|_| INVALID)?;
        if r.op != "files"
            || r.action != "nativeReply"
            || r.view != self.pane
            || r.request != self.id
        {
            return Err(STALE);
        }
        use Reported as R;
        let reply = match (self.kind, r.result) {
            (Kind::Trash, R::Moved {}) => Reply::Trash(Trash::Reported),
            (Kind::Trash, R::Unavailable {}) => Reply::Trash(Trash::Unavailable),
            (Kind::Trash, R::Cancelled {}) => Reply::Trash(Trash::Cancelled),
            (Kind::Trash, R::Refused { code }) => Reply::Trash(Trash::Refused(error(&code)?)),
            (Kind::Action, R::Ok {}) => Reply::Native(Ok(())),
            (Kind::Sources, R::Sources { paths }) if !paths.is_empty() => {
                return Ok(NativeResult::Sources(
                    paths.into_iter().map(path).collect::<Result<Vec<_>>>()?,
                ));
            }
            (Kind::Parent, R::Destination { path: name }) => {
                return Ok(NativeResult::Parent(path(name)?));
            }
            (Kind::Save, R::Destination { path: name }) => {
                return Ok(NativeResult::Destination(path(name)?));
            }
            (kind, result) => {
                let code = match result {
                    R::Cancelled {} => "files.cancelled",
                    R::Refused { code } => error(&code)?.message(Context::Read),
                    _ => return Err(INVALID),
                };
                match kind {
                    Kind::Sources => Reply::Sources(Err(code)),
                    Kind::Save | Kind::Parent => Reply::Destination(Err(code)),
                    Kind::Action => Reply::Native(Err(code)),
                    Kind::Trash => unreachable!(),
                }
            }
        };
        Ok(NativeResult::Reply(reply))
    }

    pub fn complete(self, reply: Reply) -> Result<()> {
        self.receipt.reply(reply)
    }
}
