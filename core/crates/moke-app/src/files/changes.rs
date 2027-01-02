// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! A batch acts on the entries captured when the user invoked it. In
//! particular, selection and the focused pane never supply an answer's target.
use super::{Binding, Browser, Directory, Event, Interaction, Key, SameFile, Scope};
use moke_domain::{EntryKind, files, trim_entry_name, valid_entry_name};
use std::{
    collections::{HashSet, VecDeque},
    ffi::OsStr,
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

#[derive(Debug)]
pub enum Change {
    Create { name: String, folder: bool },
    Rename { from: Key, name: String },
    Delete(Vec<Key>),
    Copy(Vec<PathBuf>),
}

#[derive(Debug, Clone)]
pub struct Item<I> {
    pub name: Key,
    pub kind: EntryKind,
    pub identity: I,
}

impl<I: SameFile> SameFile for Item<I> {
    fn same_file(&self, other: &Self) -> bool {
        self.name == other.name
            && self.kind == other.kind
            && self.identity.same_file(&other.identity)
    }
}

#[derive(Debug, Clone)]
pub enum Action<I> {
    Create {
        name: String,
        folder: bool,
    },
    Rename {
        from: Item<I>,
        name: String,
    },
    Check(Item<I>),
    CheckAlias {
        item: Item<I>,
        requested: Key,
    },
    Trash(Item<I>),
    Remove(Item<I>),
    Copy {
        source: PathBuf,
        name: Key,
        replace: Option<I>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Question {
    RemoteDelete {
        names: Vec<(Key, EntryKind)>,
    },
    Permanent {
        names: Vec<(Key, EntryKind)>,
    },
    Restart {
        upload: bool,
    },
    ReplaceDownload {
        name: Key,
    },
    Conflicts {
        upload: bool,
        folders: bool,
        count: usize,
        first: Vec<Key>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Cancel,
    Delete,
    Skip,
    KeepBoth,
    Overwrite,
    RestartUpload,
    RestartDownload,
}

#[derive(Debug)]
pub enum Answer {
    Decision(Decision),
    Checked,
    Alias(bool),
    /// The system did not move the entry and cannot recycle it.
    NoTrash,
    Done {
        removed: u64,
    },
    /// Cumulative counts for the current request. Neither is a receipt.
    Removed(u64),
    Copied(u64),
    /// A recursive removal stopped with a known number of completed deletions.
    Partial {
        removed: u64,
        cause: &'static str,
    },
    /// A replace or rename left a possible recovery file. The path may
    /// contain the previous file or the staged contents, even on success.
    Retained {
        path: PathBuf,
        result: Result<(), &'static str>,
    },
    /// The provider guarantees that nothing was changed.
    Refused(&'static str),
    /// No final receipt. Only the confirmed count can be displayed.
    Uncertain {
        removed: u64,
        cause: &'static str,
    },
}

#[derive(Debug, Clone)]
pub struct Request<D, I> {
    pub id: u64,
    pub scope: Scope,
    pub binding: Binding,
    pub directory: Directory<D>,
    pub action: Action<I>,
}

#[derive(Debug, Default)]
pub struct Outcome {
    pub completed: usize,
    pub skipped: usize,
    pub removed: u64,
    pub recycled: usize,
    pub uncertain: bool,
    pub stopped: bool,
    pub error: Option<&'static str>,
}

impl Outcome {
    /// Only say that the rest were untouched after a definitive receipt.
    /// Keep the underlying cause in error for the explanation.
    pub fn notice(&self) -> Option<&'static str> {
        if self.uncertain {
            // The browser alone reports whether the subsequent reload succeeded.
            return self.error.filter(|e| *e == "files.deleteIncomplete");
        }
        if self.stopped || self.error.is_some() {
            if self.removed > 0 {
                return Some("files.partlyDeleted");
            }
            if self.completed > 0 {
                return Some("files.partlyCopied");
            }
        }
        self.error.or(self.stopped.then_some("files.cancelled"))
    }

    pub fn reason(&self) -> Option<&'static str> {
        self.error.or(self.stopped.then_some("files.cancelled"))
    }
}

/// The path is for the native file manager. A missing copy is a UI state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetainedCopy {
    pub path: PathBuf,
    pub confirmed: bool,
}
impl RetainedCopy {
    pub fn notice(&self) -> &'static str {
        if self.confirmed {
            "files.copyLeft"
        } else {
            "files.backupKept"
        }
    }
}

#[derive(Debug)]
pub enum Step<D, I> {
    Ask {
        id: u64,
        scope: Scope,
        binding: Binding,
        directory: Directory<D>,
        question: Question,
    },
    Perform(Request<D, I>),
    Cancel(u64),
    Progress {
        id: u64,
        name: Key,
        completed: usize,
        skipped: usize,
        removed: u64,
        recycled: usize,
        /// Bytes staged for this file. Publication is a separate result.
        copied: Option<u64>,
        stopping: bool,
    },
    Item {
        name: Key,
        retained: Option<RetainedCopy>,
        result: Result<(), &'static str>,
    },
    End(Outcome),
    Display(Event),
}

/// Only one item can be in flight. An unresolved operation holds its place
/// even when cancellation has been requested.
pub struct Batch<D, I> {
    scope: Scope,
    binding: Binding,
    directory: Directory<D>,
    work: VecDeque<Action<I>>,
    permanent: Vec<Item<I>>,
    aliases: VecDeque<(usize, Item<I>)>,
    question: Option<Question>,
    pending: Option<u64>,
    current_count: u64,
    result: Outcome,
    ended: bool,
}

fn checked_name(binding: &Binding, name: &str) -> Result<String, &'static str> {
    let name = if matches!(binding, Binding::Remote { .. }) {
        trim_entry_name(name)
    } else {
        name
    };
    let ok = match binding {
        Binding::Local(system) => files::valid_name(*system, name),
        Binding::Remote { .. } => valid_entry_name(name),
        Binding::Telnet | Binding::LocalSsh => false,
    };
    if ok {
        Ok(name.to_owned())
    } else if binding.system() == files::System::Windows {
        Err("files.invalidWindowsName")
    } else {
        Err("files.invalidName")
    }
}

impl<D: Clone + Eq, I: Clone + Eq> Browser<D, I> {
    pub fn item(&self, scope: Scope, name: &OsStr) -> Result<Item<I>, &'static str> {
        let entry = self
            .listing(scope)
            .and_then(|l| l.get(name))
            .ok_or("files.stale")?;
        Ok(Item {
            name: entry.row.key.clone(),
            kind: entry.row.kind,
            identity: entry.item.clone().ok_or("files.attributesRead")?,
        })
    }
}

impl<I> Action<I> {
    fn name(&self) -> Key {
        match self {
            Self::Create { name, .. } => Arc::from(OsStr::new(name)),
            Self::Rename { from, .. }
            | Self::Check(from)
            | Self::Trash(from)
            | Self::Remove(from) => from.name.clone(),
            Self::Copy { name, .. } => name.clone(),
            Self::CheckAlias { requested, .. } => requested.clone(),
        }
    }
}

type Started<D, I> = Result<(Batch<D, I>, Vec<Step<D, I>>), &'static str>;

impl<D: Clone + Eq, I: Clone + Eq + SameFile> Batch<D, I> {
    pub fn begin(
        browser: &mut Browser<D, I>,
        scope: Scope,
        change: Change,
        now: Duration,
    ) -> Started<D, I> {
        if browser.visible() != Some(scope) {
            return Err("files.stale");
        }
        let directory = browser.directory(scope).ok_or("files.stale")?.clone();
        if !directory.writable() {
            return Err("files.unsupportedLocation");
        }
        if matches!(change, Change::Copy(_)) {
            if !browser.can_transfer(scope) {
                return Err(browser.list_error(scope));
            }
        } else if !browser.can_change(scope) {
            return Err("files.stale");
        }
        if browser.changing(scope.pane) {
            return Err("files.busy");
        }
        let binding = browser.binding(scope.pane).unwrap().clone();
        let remote = matches!(directory, Directory::Remote { .. });
        let mut work = VecDeque::new();
        let mut question = None;
        let mut aliases = VecDeque::new();
        let mut skipped = 0;
        let mut events = vec![];
        let validate = |name: &str| {
            let name = checked_name(&binding, name)?;
            if remote
                && browser
                    .listing(scope)
                    .unwrap()
                    .get(OsStr::new(&name))
                    .is_some()
            {
                return Err("files.exists");
            }
            Ok(name)
        };
        match change {
            Change::Create { name, folder } => {
                work.push_back(Action::Create {
                    name: validate(&name)?,
                    folder,
                });
            }
            Change::Rename { from, name } => {
                let from = browser.item(scope, &from)?;
                if from.name.to_string_lossy() != name {
                    let name = validate(&name)?;
                    if *from.name != *OsStr::new(&name) {
                        work.push_back(Action::Rename { from, name });
                    }
                }
            }
            Change::Delete(names) => {
                let mut seen = HashSet::new();
                let mut frozen = Vec::new();
                for name in names {
                    if !seen.insert(name.clone()) {
                        continue;
                    }
                    let item = browser.item(scope, &name)?;
                    if remote {
                        frozen.push((name, item.kind));
                        work.push_back(Action::Remove(item));
                    } else {
                        work.push_back(Action::Check(item));
                    }
                }
                if work.is_empty() {
                    return Err("files.stale");
                }
                if remote {
                    question = Some(Question::RemoteDelete { names: frozen });
                }
            }
            Change::Copy(sources) => {
                if remote {
                    return Err("files.unsupportedLocation");
                }
                let list = browser.listing(scope).unwrap();
                if !list.complete() {
                    return Err(browser.list_error(scope));
                }
                let spellings = list.spellings();
                let mut unique = HashSet::new();
                for source in sources {
                    let name: Key = Arc::from(source.file_name().ok_or("files.invalidName")?);
                    if !unique.insert(name.clone()) {
                        return Err("files.exists");
                    }
                    if let Some(text) = name.to_str() {
                        checked_name(&binding, text)?;
                    } else if !files::valid_unix_name(name.as_encoded_bytes()) {
                        return Err("files.invalidName");
                    }
                    let replace = if list.get(&name).is_some() {
                        let item = browser.item(scope, &name)?;
                        if item.kind != EntryKind::Regular {
                            events.push(Step::Item {
                                name,
                                retained: None,
                                result: Err("files.exists"),
                            });
                            skipped += 1;
                            continue;
                        }
                        Some(item.identity)
                    } else {
                        if let Some(other) =
                            name.to_str().and_then(|n| spellings.get(&n.to_lowercase()))
                        {
                            aliases.push_back((work.len(), browser.item(scope, other)?));
                        }
                        None
                    };
                    work.push_back(Action::Copy {
                        source,
                        name,
                        replace,
                    });
                }
                if aliases.is_empty() {
                    question = Self::conflicts(&work);
                }
            }
        }
        browser.interaction(scope.pane, Interaction::Change, true, now);
        let mut batch = Self {
            scope,
            binding,
            directory,
            work,
            permanent: vec![],
            aliases,
            question,
            pending: None,
            current_count: 0,
            result: Outcome {
                skipped,
                ..Outcome::default()
            },
            ended: false,
        };
        batch.next(browser, now, &mut events);
        Ok((batch, events))
    }

    fn conflicts(work: &VecDeque<Action<I>>) -> Option<Question> {
        let mut names = work.iter().filter_map(|a| match a {
            Action::Copy {
                name,
                replace: Some(_),
                ..
            } => Some(name.clone()),
            _ => None,
        });
        let first: Vec<_> = names.by_ref().take(5).collect();
        (!first.is_empty()).then(|| Question::Conflicts {
            folders: false,
            upload: false,
            count: first.len() + names.count(),
            first,
        })
    }

    /// Before answering, compare the captured objects with the latest
    /// complete listing. A confirmed batch keeps its original native handles.
    fn current(&self, browser: &Browser<D, I>) -> bool {
        let Some(scope) = browser.scope(self.scope.pane) else {
            return false;
        };
        browser.same_directory(self.scope)
            && browser.binding(scope.pane) == Some(&self.binding)
            && browser.directory(scope) == Some(&self.directory)
            && browser.can_change(scope)
            && self.work.iter().all(|action| match action {
                Action::Remove(item) => {
                    browser
                        .listing(scope)
                        .is_some_and(|list| list.accepts(&item.name, self.scope.revision, true))
                        && browser
                            .item(scope, &item.name)
                            .is_ok_and(|now| now.same_file(item))
                }
                Action::Copy {
                    name,
                    replace: Some(item),
                    ..
                } => browser
                    .item(scope, name)
                    .is_ok_and(|now| &now.identity == item),
                _ => true,
            })
    }

    pub fn question(&self) -> Option<Step<D, I>> {
        Some(Step::Ask {
            id: self.pending?,
            scope: self.scope,
            binding: self.binding.clone(),
            directory: self.directory.clone(),
            question: self.question.clone()?,
        })
    }

    /// Rebuild the progress display without starting another operation.
    pub fn progress(&self) -> Option<Step<D, I>> {
        let id = self.pending?;
        let action = self.work.front()?;
        if !self.aliases.is_empty()
            || self.question.is_some()
            || matches!(action, Action::Create { .. } | Action::Rename { .. })
        {
            return None;
        }
        let copying = matches!(action, Action::Copy { .. });
        Some(Step::Progress {
            id,
            name: action.name(),
            completed: self.result.completed,
            skipped: self.result.skipped,
            removed: self.result.removed + if copying { 0 } else { self.current_count },
            recycled: self.result.recycled,
            copied: copying.then_some(self.current_count),
            stopping: self.result.stopped,
        })
    }

    fn next(&mut self, browser: &mut Browser<D, I>, now: Duration, out: &mut Vec<Step<D, I>>) {
        if self.ended || self.pending.is_some() {
            return;
        }
        if self.work.is_empty()
            && !self.permanent.is_empty()
            && !self.result.stopped
            && self.result.error.is_none()
        {
            self.question = Some(Question::Permanent {
                names: self
                    .permanent
                    .iter()
                    .map(|i| (i.name.clone(), i.kind))
                    .collect(),
            });
            self.work
                .extend(self.permanent.drain(..).map(Action::Remove));
        }
        let bound = browser.binding(self.scope.pane) == Some(&self.binding);
        if self.work.is_empty()
            || self.result.error.is_some()
            || self.result.stopped
            || !bound
            || (self.question.is_some() && !self.current(browser))
        {
            if !self.work.is_empty() && self.result.error.is_none() && !self.result.stopped {
                self.result.error = Some("files.stale");
            }
            if self.work.is_empty() && self.result.error.is_none() {
                self.result.stopped = false;
            }
            self.ended = true;
            if self.result.completed > 0 || self.result.removed > 0 {
                self.result.error = match self.result.error {
                    Some("files.stale") => Some("files.itemChanged"),
                    Some("files.serverChanged") => Some("files.keyChanged"),
                    error => error,
                };
            }
            let refresh =
                self.result.completed > 0 || self.result.uncertain || self.result.removed > 0;
            let pane = self.scope.pane;
            let current = browser
                .scope(pane)
                .filter(|scope| bound && browser.directory(*scope) == Some(&self.directory));
            if let Some(scope) = current
                && self.result.uncertain
            {
                // A partially removed tree already has a specific warning.
                // Still invalidate the rows and refresh before allowing writes.
                browser.invalidate(scope, self.result.notice().is_none());
            }
            out.push(Step::End(std::mem::take(&mut self.result)));
            if !bound {
                return;
            }
            if refresh && current.is_some() {
                out.extend(browser.refresh(pane, now).into_iter().map(Step::Display));
            }
            out.extend(
                browser
                    .interaction(pane, Interaction::Change, false, now)
                    .into_iter()
                    .map(Step::Display),
            );
            return;
        }
        let id = browser.request();
        self.pending = Some(id);
        self.current_count = 0;
        if let Some(ask) = self.question() {
            out.push(ask);
        } else {
            out.push(Step::Perform(Request {
                id,
                scope: self.scope,
                binding: self.binding.clone(),
                directory: self.directory.clone(),
                action: match self.aliases.front() {
                    Some((index, item)) => Action::CheckAlias {
                        item: item.clone(),
                        requested: self.work[*index].name(),
                    },
                    None => self.work[0].clone(),
                },
            }));
        }
    }

    pub fn stop(&mut self, browser: &mut Browser<D, I>, now: Duration) -> Vec<Step<D, I>> {
        if self.ended || self.result.stopped {
            return vec![];
        }
        self.result.stopped = true;
        if self.question.take().is_some() {
            self.pending = None;
            let mut out = vec![];
            self.next(browser, now, &mut out);
            out
        } else {
            self.pending.map(Step::Cancel).into_iter().collect()
        }
    }

    fn decide(
        &mut self,
        browser: &Browser<D, I>,
        question: Question,
        decision: Decision,
    ) -> Result<(), &'static str> {
        if decision == Decision::Cancel {
            self.result.stopped = true;
            return Ok(());
        }
        if !self.current(browser) {
            return Err("files.stale");
        }
        match (question, decision) {
            (Question::RemoteDelete { .. } | Question::Permanent { .. }, Decision::Delete) => (),
            (Question::Conflicts { .. }, Decision::Overwrite) => (),
            (Question::Conflicts { .. }, Decision::Skip) => {
                let before = self.work.len();
                self.work.retain(|a| {
                    !matches!(
                        a,
                        Action::Copy {
                            replace: Some(_),
                            ..
                        }
                    )
                });
                self.result.skipped += before - self.work.len();
            }
            (Question::Conflicts { .. }, Decision::KeepBoth) => {
                let list = browser
                    .listing(browser.scope(self.scope.pane).ok_or("files.stale")?)
                    .ok_or("files.stale")?;
                let mut used: HashSet<_> = self.work.iter().map(Action::name).collect();
                for action in &mut self.work {
                    let Action::Copy { name, replace, .. } = action else {
                        continue;
                    };
                    if replace.take().is_none() {
                        continue;
                    }
                    let original = name.to_str().ok_or("files.invalidName")?;
                    *name = (1..=u32::MAX)
                        .map(|n| files::candidate(original, n))
                        .map(|v| Key::from(OsStr::new(&v)))
                        .find(|v| list.get(v).is_none() && used.insert(v.clone()))
                        .ok_or("files.exists")?;
                }
            }
            _ => return Err("files.stale"),
        }
        Ok(())
    }

    pub fn reply(
        &mut self,
        browser: &mut Browser<D, I>,
        id: u64,
        answer: Answer,
        now: Duration,
    ) -> Vec<Step<D, I>> {
        if self.pending != Some(id) || self.ended {
            return vec![];
        }
        let mut out = vec![];
        if let Some((index, item)) = self.aliases.front() {
            match answer {
                Answer::Alias(true) if item.kind != EntryKind::Regular => {
                    out.push(Step::Item {
                        name: self.work[*index].name(),
                        retained: None,
                        result: Err("files.exists"),
                    });
                    self.work.remove(*index);
                    self.result.skipped += 1;
                    for (n, _) in self.aliases.iter_mut().skip(1) {
                        *n -= 1;
                    }
                }
                Answer::Alias(true) => {
                    let Action::Copy { name, replace, .. } = &mut self.work[*index] else {
                        unreachable!()
                    };
                    *name = item.name.clone();
                    *replace = Some(item.identity.clone());
                }
                Answer::Alias(false) => (),
                Answer::Refused(code) => self.result.error = Some(code),
                _ => return out,
            }
            self.pending = None;
            self.aliases.pop_front();
            if self.aliases.is_empty() {
                let unique: HashSet<_> = self.work.iter().map(Action::name).collect();
                if unique.len() != self.work.len() {
                    self.result.error = Some("files.exists");
                }
                self.question = Self::conflicts(&self.work);
            }
        } else if let Some(question) = self.question.take() {
            let Answer::Decision(choice) = answer else {
                self.question = Some(question);
                return out;
            };
            self.pending = None;
            if let Err(e) = self.decide(browser, question, choice) {
                self.result.error = Some(e);
            }
        } else {
            let action = &self.work[0];
            if let (Answer::Removed(count), Action::Remove(_))
            | (Answer::Copied(count), Action::Copy { .. }) = (&answer, action)
            {
                if *count > self.current_count {
                    self.current_count = *count;
                    out.extend(self.progress());
                }
                return out;
            }
            // A lost receipt can leave only the last confirmed progress.
            let confirmed = if matches!(action, Action::Remove(_)) {
                self.current_count
            } else {
                0
            };
            let name = action.name();
            let (answer, retained) = match answer {
                Answer::Retained { path, result }
                    if matches!(self.directory, Directory::Local { .. })
                        && matches!(
                            action,
                            Action::Rename { .. }
                                | Action::Copy {
                                    replace: Some(_),
                                    ..
                                }
                        ) =>
                {
                    match result {
                        Ok(()) => (
                            Answer::Done { removed: 0 },
                            Some(RetainedCopy {
                                path,
                                confirmed: true,
                            }),
                        ),
                        Err(cause) => (
                            Answer::Uncertain { removed: 0, cause },
                            Some(RetainedCopy {
                                path,
                                confirmed: false,
                            }),
                        ),
                    }
                }
                other => (other, None),
            };
            match answer {
                Answer::Checked if matches!(action, Action::Check(_)) => {
                    let Action::Check(item) = self.work.pop_front().unwrap() else {
                        unreachable!()
                    };
                    self.work.push_front(Action::Trash(item));
                }
                Answer::NoTrash if matches!(action, Action::Trash(_)) => {
                    let Action::Trash(item) = self.work.pop_front().unwrap() else {
                        unreachable!()
                    };
                    self.permanent.push(item);
                }
                Answer::Done { removed } if !matches!(action, Action::Check(_)) => {
                    let trash = matches!(action, Action::Trash(_));
                    let removed = if trash { 1 } else { removed };
                    self.result.recycled += usize::from(trash);
                    self.result.completed += 1;
                    self.result.removed += removed.max(confirmed);
                    self.work.pop_front();
                    out.push(Step::Item {
                        name,
                        retained,
                        result: Ok(()),
                    });
                }
                Answer::Partial { .. } if !matches!(action, Action::Remove(_)) => return out,
                Answer::Refused(code)
                | Answer::Partial { cause: code, .. }
                | Answer::Uncertain { cause: code, .. } => {
                    self.result.error = Some(code);
                    self.result.uncertain = matches!(answer, Answer::Uncertain { .. });
                    if let Answer::Uncertain { removed, .. } | Answer::Partial { removed, .. } =
                        answer
                    {
                        self.result.removed += removed.max(confirmed);
                    }
                    out.push(Step::Item {
                        name,
                        retained,
                        result: Err(code),
                    });
                }
                _ => return out,
            }
            self.pending = None;
        }
        self.next(browser, now, &mut out);
        out
    }
}

/// One inline field. Enter and the resulting focus loss both submit the same
/// draft, so only the first is allowed to post a request.
#[derive(Debug)]
pub struct Edit<D, I> {
    binding: Binding,
    directory: Directory<D>,
    pub scope: Scope,
    pub draft: String,
    /// UTF-8 byte offset in the editable name. The suffix stays unselected.
    pub select_to: usize,
    pub error: Option<&'static str>,
    original: Option<Item<I>>,
    folder: bool,
    submitted: bool,
}

impl<D: Clone + Eq, I: Clone + Eq + SameFile> Edit<D, I> {
    pub fn begin(
        browser: &mut Browser<D, I>,
        scope: Scope,
        original: Option<Key>,
        folder: bool,
        now: Duration,
    ) -> Result<Self, &'static str> {
        if browser.visible() != Some(scope) || !browser.can_change(scope) {
            return Err("files.stale");
        }
        let mut draft = String::new();
        let mut select_to = 0;
        let original = original
            .as_ref()
            .map(|name| browser.item(scope, name))
            .transpose()?;
        if let Some(item) = &original {
            draft = item.name.to_string_lossy().into_owned();
            select_to = if item.kind == EntryKind::Directory {
                draft.len()
            } else {
                draft.rfind('.').filter(|n| *n > 0).unwrap_or(draft.len())
            };
        }
        browser.interaction(scope.pane, Interaction::Edit, true, now);
        Ok(Self {
            scope,
            binding: browser.binding(scope.pane).unwrap().clone(),
            directory: browser.directory(scope).unwrap().clone(),
            original,
            folder,
            draft,
            select_to,
            error: None,
            submitted: false,
        })
    }
    pub fn submit(
        &mut self,
        browser: &mut Browser<D, I>,
        draft: String,
        now: Duration,
    ) -> Option<Started<D, I>> {
        if self.submitted {
            return None;
        }
        self.draft = draft;
        self.select_to = self.draft.len();
        let change = match &self.original {
            Some(item) => Change::Rename {
                from: item.name.clone(),
                name: self.draft.clone(),
            },
            None => Change::Create {
                name: self.draft.clone(),
                folder: self.folder,
            },
        };
        let result = browser
            .visible()
            .filter(|scope| {
                scope.pane == self.scope.pane
                    && browser.same_directory(self.scope)
                    && browser.binding(scope.pane) == Some(&self.binding)
                    && browser.directory(*scope) == Some(&self.directory)
                    && self.original.as_ref().is_none_or(|original| {
                        browser.listing(*scope).is_some_and(|list| {
                            list.accepts(&original.name, self.scope.revision, true)
                        }) && browser
                            .item(*scope, &original.name)
                            .is_ok_and(|item| item.same_file(original))
                    })
            })
            .ok_or("files.stale")
            .and_then(|scope| {
                self.scope = scope;
                Batch::begin(browser, scope, change, now)
            });
        self.error = result.as_ref().err().copied();
        self.submitted = result.is_ok();
        Some(result)
    }
    pub fn original(&self) -> Option<&Key> {
        self.original.as_ref().map(|i| &i.name)
    }
    pub fn folder(&self) -> bool {
        self.folder
    }
    /// True only when the original field can still correct a name error.
    pub fn finish(
        &mut self,
        browser: &mut Browser<D, I>,
        error: Option<&'static str>,
        now: Duration,
    ) -> (bool, Vec<Event>) {
        if matches!(
            error,
            Some("files.invalidName" | "files.invalidWindowsName" | "files.exists")
        ) && browser.visible().is_some_and(|s| {
            s.pane == self.scope.pane
                && browser.binding(s.pane) == Some(&self.binding)
                && browser.directory(s) == Some(&self.directory)
        }) {
            self.error = error;
            self.submitted = false;
            return (true, vec![]);
        }
        self.submitted = true;
        if browser.binding(self.scope.pane) != Some(&self.binding) {
            return (false, vec![]);
        }
        (
            false,
            browser.interaction(self.scope.pane, Interaction::Edit, false, now),
        )
    }
}
