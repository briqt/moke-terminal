// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{Anchor, Block, Key, Listing, View};
use moke_domain::{
    EntryKind,
    files::{self, System},
    split::PaneId,
};
use moke_kernel::{control::OperationId, files::page};
use moke_ssh::HostKeys;
use std::{
    collections::{BTreeMap, HashSet},
    path::PathBuf,
    time::Duration,
};

/// Only a ready session identifies a connection to borrow.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Link {
    Login,
    Disconnected,
    Ready(OperationId),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Binding {
    Local(System),
    Remote { host: String, link: Link },
    Telnet,
    LocalSsh,
}
impl Binding {
    pub fn system(&self) -> System {
        match self {
            Self::Local(s) => *s,
            _ => System::Linux,
        }
    }
    pub(super) fn unavailable(&self) -> Option<&'static str> {
        match self {
            Self::Telnet => Some("files.telnet"),
            Self::LocalSsh => Some("files.localSsh"),
            Self::Remote {
                link: Link::Login, ..
            } => Some("files.signIn"),
            Self::Remote {
                link: Link::Disconnected,
                ..
            } => Some("files.disconnected"),
            _ => None,
        }
    }
    fn accepts(&self, path: &Path) -> bool {
        matches!(
            (self, path),
            (Self::Local(_), Path::Local(_) | Path::Roots)
                | (Self::Remote { .. }, Path::Remote(_))
                | (_, Path::Home)
        )
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Path {
    Home,
    Roots,
    Local(PathBuf),
    Remote(String),
}

impl Path {
    pub fn typed(system: System, remote: bool, raw: &str, home: Option<&str>) -> Option<Self> {
        if raw == "~" {
            return Some(Self::Home);
        }
        let expanded;
        let path = if let Some(suffix) = raw.strip_prefix("~/").or_else(|| {
            (system == System::Windows)
                .then(|| raw.strip_prefix("~\\"))
                .flatten()
        }) {
            expanded = format!("{}/{suffix}", home?.trim_end_matches('/'));
            &expanded
        } else {
            raw
        };
        let parts = files::split_path(if remote { System::Linux } else { system }, path)?;
        let separator = if remote || system != System::Windows {
            "/"
        } else {
            "\\"
        };
        let path = parts.root + &parts.names.join(separator);
        Some(if remote {
            Self::Remote(path)
        } else {
            Self::Local(path.into())
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Directory<D> {
    Roots,
    Local {
        path: PathBuf,
        directory: D,
        writable: bool,
    },
    Remote {
        directory: page::Directory,
        server: HostKeys,
    },
}
impl<D> Directory<D> {
    pub fn path(&self) -> Path {
        match self {
            Self::Roots => Path::Roots,
            Self::Local { path, .. } => Path::Local(path.clone()),
            Self::Remote { directory, .. } => Path::Remote(directory.path.clone()),
        }
    }
    pub fn writable(&self) -> bool {
        matches!(
            self,
            Self::Remote { .. } | Self::Local { writable: true, .. }
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct Scope {
    pub pane: PaneId,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, Hash, Eq, PartialEq)]
pub enum Interaction {
    Change,
    Edit,
    Menu,
    Drag,
    Question,
    Preview,
}

/// Values supplied by a disk request or by a page listing on the borrowed connection.
pub enum Update<D, I> {
    Opened(Directory<D>),
    Names(Vec<(Key, EntryKind)>),
    Details(Vec<super::Attributes<I>>),
    Listed { watching: bool },
    Changed,
    Finished(Result<(), &'static str>),
}

#[derive(Debug)]
pub enum Event {
    Location {
        scope: Scope,
        binding: Binding,
        path: Path,
        following: bool,
        at_terminal: bool,
        writable: bool,
        view: View,
    },
    Read {
        scope: Scope,
        binding: Binding,
        path: Path,
    },
    Cancel(Scope),
    Reset(Scope),
    Rows(Scope, Block),
    End(Scope, Option<Anchor>),
    NavigationError(Scope, Path, &'static str),
    Status(Scope, Option<&'static str>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RefreshBlock {
    Hidden,
    Switching,
    Disconnected,
    Reading,
    Editing,
    Question,
    Changing,
    Dragging,
    Cooldown,
}

struct Page<D, I> {
    binding: Binding,
    directory: Option<Directory<D>>,
    terminal: Option<Path>,
    following: bool,
    follow_pending: bool,
    held: HashSet<Interaction>,
    list: Listing<I>,
    // The active read can be newer than the rows the user sees.
    revision: u64,
    displayed: u64,
    arrived: u64,
    notice: Option<&'static str>,
    dirty: bool,
    loading: bool,
    pending_refresh: bool,
    next_refresh: Duration,
    uncertain: bool,
}
impl<D, I: Eq> Page<D, I> {
    fn new(binding: Binding) -> Self {
        Self {
            list: Listing::new(binding.system(), View::default()),
            binding,
            directory: None,
            terminal: None,
            following: true,
            follow_pending: false,
            held: HashSet::new(),
            revision: 0,
            displayed: 0,
            arrived: 0,
            notice: None,
            dirty: false,
            loading: false,
            pending_refresh: false,
            next_refresh: Duration::ZERO,
            uncertain: false,
        }
    }
    fn follows(&self) -> bool {
        self.following && self.held.is_empty() && self.list.view().filter.is_empty()
    }
    fn path(&self) -> Path {
        self.directory
            .as_ref()
            .map(Directory::path)
            .or_else(|| self.terminal.clone())
            .unwrap_or(Path::Home)
    }
    fn status(&self) -> Option<&'static str> {
        self.binding
            .unavailable()
            .or(self.notice)
            .or_else(|| {
                matches!(
                    self.directory,
                    Some(Directory::Local {
                        writable: false,
                        ..
                    })
                )
                .then_some("files.unsupportedLocation")
            })
            .or_else(|| self.list.status())
    }
    fn writable(&self) -> bool {
        self.displayed >= self.arrived && self.list.complete() && self.trusted()
    }
    fn trusted(&self) -> bool {
        !self.dirty
            && self.binding.unavailable().is_none()
            && self.directory.as_ref().is_some_and(Directory::writable)
    }
    fn at_terminal(&self) -> bool {
        self.directory
            .as_ref()
            .zip(self.terminal.as_ref())
            .is_some_and(|(directory, path)| directory.path() == *path)
    }
    fn header(&self, scope: Scope) -> Event {
        Event::Location {
            scope,
            binding: self.binding.clone(),
            path: self.path(),
            following: self.following,
            at_terminal: self.at_terminal(),
            writable: self.writable(),
            view: self.list.view().clone(),
        }
    }
    fn show(&self, scope: Scope) -> Vec<Event> {
        let mut events = vec![self.header(scope), Event::Reset(scope)];
        events.extend(self.list.show().into_iter().map(|b| Event::Rows(scope, b)));
        if self.list.complete() {
            events.push(Event::End(scope, self.list.anchor().cloned()));
        }
        events.push(Event::Status(scope, self.status()));
        events
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Intent {
    Follow,
    Manual { typed: bool },
    Refresh,
}

struct Read<D, I> {
    scope: Scope,
    path: Path,
    intent: Intent,
    busy_at: Option<Duration>,
    staging: Option<(Directory<D>, Listing<I>)>,
    listed: bool,
    opened: bool,
}

/// One browser per window. No timers or I/O survive invisibility.
pub struct Browser<D, I> {
    pages: BTreeMap<PaneId, Page<D, I>>,
    visible: Option<PaneId>,
    read: Option<Read<D, I>>,
    next: u64,
    switch_at: Option<Duration>,
}

impl<D, I> Default for Browser<D, I> {
    fn default() -> Self {
        Self {
            pages: BTreeMap::new(),
            visible: None,
            read: None,
            next: 0,
            switch_at: None,
        }
    }
}

impl<D: Clone + Eq, I: Clone + Eq> Browser<D, I> {
    pub(super) fn invalidate(&mut self, scope: Scope, explain_reload: bool) {
        if let Some(p) = self.pages.get_mut(&scope.pane)
            && p.revision == scope.revision
        {
            p.dirty = true;
            p.uncertain = explain_reload;
            p.notice = explain_reload.then_some("files.unknownPending");
        }
    }
    /// Native actions and panel operations share the same serial space.
    pub fn request(&self) -> u64 {
        // A page and its retained receipts can outlive the window.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    }
    pub(super) fn changing(&self, pane: PaneId) -> bool {
        self.pages
            .get(&pane)
            .is_some_and(|p| p.held.contains(&Interaction::Change))
    }
    pub fn scope(&self, pane: PaneId) -> Option<Scope> {
        let page = self.pages.get(&pane)?;
        Some(Scope {
            pane,
            revision: page.revision,
        })
    }
    pub fn visible(&self) -> Option<Scope> {
        self.scope(self.visible?)
    }
    pub fn location(&self, pane: PaneId) -> Option<Event> {
        let scope = self.visible().filter(|s| s.pane == pane)?;
        Some(self.pages.get(&pane)?.header(scope))
    }
    pub fn listing(&self, scope: Scope) -> Option<&Listing<I>> {
        self.pages
            .get(&scope.pane)
            .filter(|p| p.revision == scope.revision)
            .map(|p| &p.list)
    }
    pub fn directory(&self, scope: Scope) -> Option<&Directory<D>> {
        self.listing(scope)?;
        self.pages[&scope.pane].directory.as_ref()
    }
    pub fn binding(&self, pane: PaneId) -> Option<&Binding> {
        self.pages.get(&pane).map(|p| &p.binding)
    }
    pub(super) fn list_error(&self, scope: Scope) -> &'static str {
        if self.pages.get(&scope.pane).is_some_and(|p| p.loading) {
            "files.loading"
        } else {
            "files.listRead"
        }
    }
    /// A header or a replay of old rows must never grant the revision
    /// reserved for an unfinished replacement.
    pub fn displayed(&self, pane: PaneId) -> Option<Scope> {
        self.pages.get(&pane).map(|page| Scope {
            pane,
            revision: page.displayed,
        })
    }

    /// Rebase a user gesture, never a disk block or a completion receipt.
    pub fn command_scope(&self, shown: Scope) -> Result<Scope, &'static str> {
        let current = self
            .visible()
            .filter(|s| s.pane == shown.pane)
            .ok_or("files.stale")?;
        let page = &self.pages[&shown.pane];
        if !(page.arrived..=page.displayed).contains(&shown.revision) {
            return Err("files.stale");
        }
        Ok(current)
    }

    /// Only mutations require a continuous chain of file identities.
    pub fn check_entry(
        &self,
        shown: Scope,
        key: &std::ffi::OsStr,
        change: bool,
    ) -> Result<(), &'static str> {
        self.command_scope(shown)?;
        self.pages[&shown.pane]
            .list
            .accepts(key, shown.revision, change)
            .then_some(())
            .ok_or("files.itemChanged")
    }

    /// Accepted questions may be answered after their pane was hidden.
    pub(super) fn same_directory(&self, issued: Scope) -> bool {
        self.pages
            .get(&issued.pane)
            .is_some_and(|p| (p.arrived..=p.revision).contains(&issued.revision))
    }

    pub fn can_transfer(&self, scope: Scope) -> bool {
        self.can_change(scope)
    }
    pub fn can_change(&self, scope: Scope) -> bool {
        self.pages
            .get(&scope.pane)
            .is_some_and(|p| p.revision == scope.revision && p.writable())
    }
    pub fn session(&mut self, pane: PaneId, binding: Binding, now: Duration) -> Vec<Event> {
        if self.binding(pane) == Some(&binding) {
            return vec![];
        }
        let mut events = vec![];
        if self.visible == Some(pane) {
            self.cancel(&mut events);
        }
        self.next += 1;
        let mut page = Page::new(binding);
        page.displayed = self.next;
        if let Some(old) = self.pages.remove(&pane)
            && let (Binding::Remote { host: a, .. }, Binding::Remote { host: b, .. }) =
                (&old.binding, &page.binding)
            && a == b
        {
            page.displayed = old.displayed;
            page.following = old.following;
            page.directory = old.directory;
            page.list = old.list;
            page.dirty = true;
        }
        page.revision = self.next;
        page.arrived = self.next;
        self.pages.insert(pane, page);
        if self.visible == Some(pane) {
            self.load_current(now, true, &mut events);
        }
        events
    }
    pub fn remove(&mut self, pane: PaneId) -> Vec<Event> {
        let mut events = vec![];
        if self.visible == Some(pane) {
            self.cancel(&mut events);
            self.visible = None;
        }
        self.pages.remove(&pane);
        events
    }
    fn cancel(&mut self, events: &mut Vec<Event>) {
        self.switch_at = None;
        if let Some(read) = self.read.take() {
            if let Some(p) = self.pages.get_mut(&read.scope.pane) {
                p.loading = false;
            }
            events.push(Event::Cancel(read.scope));
        }
    }
    pub fn show(&mut self, pane: Option<PaneId>, now: Duration) -> Vec<Event> {
        if pane == self.visible
            && let Some(scope) = self.visible()
        {
            return self.pages[&scope.pane].show(scope);
        }
        let switched = self.visible.is_some();
        let mut out = vec![];
        self.cancel(&mut out);
        self.visible = pane;
        let Some(scope) = self.visible() else {
            return out;
        };
        let page = &self.pages[&scope.pane];
        if switched {
            out.extend(page.show(scope));
            if page.binding.unavailable().is_none() {
                self.switch_at = Some(now + Duration::from_millis(150));
            }
        } else {
            self.load_current(now, true, &mut out);
        }
        out
    }
    #[cfg(test)]
    pub(super) fn requested(&self) -> Option<(Scope, Path)> {
        self.read
            .as_ref()
            .filter(|r| !r.listed)
            .map(|r| (r.scope, r.path.clone()))
    }
    pub fn deadline(&self) -> Option<Duration> {
        if let Some(at) = self.switch_at {
            return Some(at);
        }
        let pane = self.visible?;
        let page = self.pages.get(&pane)?;
        if page.pending_refresh && self.blocked(pane, Duration::MAX).is_none() {
            return Some(page.next_refresh);
        }
        self.read.as_ref()?.busy_at
    }
    pub fn wake(&mut self, now: Duration) -> Vec<Event> {
        let mut out = vec![];
        if self.switch_at.is_some_and(|t| t <= now) {
            self.switch_at = None;
            self.load_current(now, false, &mut out);
        } else if let Some(pane) = self.visible {
            out.extend(self.resume_follow(pane, now));
        }
        if let Some(r) = &mut self.read
            && r.busy_at.is_some_and(|t| t <= now)
        {
            r.busy_at = None;
            out.push(Event::Status(r.scope, Some("files.loading")));
        }
        out
    }
    fn load_current(&mut self, now: Duration, restore: bool, out: &mut Vec<Event>) {
        let Some(pane) = self.visible else { return };
        let Some(page) = self.pages.get(&pane) else {
            return;
        };
        if page.directory.is_some()
            && !page.dirty
            && page.held.iter().any(|i| {
                matches!(
                    i,
                    Interaction::Change
                        | Interaction::Edit
                        | Interaction::Question
                        | Interaction::Drag
                )
            })
        {
            if restore {
                out.extend(page.show(self.scope(pane).unwrap()));
            }
            self.pages.get_mut(&pane).unwrap().pending_refresh = true;
            return;
        }
        let (intent, path) = if page.follows() {
            (Intent::Follow, page.terminal.clone().unwrap_or(Path::Home))
        } else {
            (Intent::Refresh, page.path())
        };
        self.start(intent, path, now, restore, out);
    }
    fn start(
        &mut self,
        intent: Intent,
        path: Path,
        now: Duration,
        restore: bool,
        out: &mut Vec<Event>,
    ) {
        let Some(pane) = self.visible else { return };
        let Some(page) = self.pages.get(&pane) else {
            return;
        };
        if page.binding.unavailable().is_some() || !page.binding.accepts(&path) {
            if restore {
                out.extend(page.show(self.scope(pane).unwrap()));
            }
            return;
        }
        self.cancel(out);
        let page = self.pages.get_mut(&pane).unwrap();
        self.next += 1;
        page.revision = self.next;
        // Invalidate the previous directory before dispatch. Even a failed
        // navigation must not resurrect gestures queued before it began.
        if matches!(intent, Intent::Manual { .. })
            || page.directory.is_none()
            || page.dirty
            || page.path() != path
        {
            page.arrived = self.next;
        }
        if page.directory.is_none() {
            page.displayed = self.next;
        }
        let scope = Scope {
            pane,
            revision: self.next,
        };
        if intent == Intent::Follow {
            page.follow_pending = false;
        }
        page.pending_refresh = false;
        page.loading = true;
        page.notice = page.uncertain.then_some("files.unknownPending");
        self.read = Some(Read {
            scope,
            path: path.clone(),
            intent,
            busy_at: Some(now + Duration::from_millis(400)),
            staging: None,
            listed: false,
            opened: false,
        });
        if restore {
            out.extend(page.show(scope));
        } else {
            out.push(page.header(scope));
        }
        out.push(Event::Read {
            scope,
            binding: page.binding.clone(),
            path,
        });
    }
    /// The parent of a drive root is the drive picker. A share root
    /// never leads to an attempt to enumerate the server.
    pub fn parent(&self, scope: Scope) -> Option<Path> {
        let dir = self.directory(scope)?;
        let (system, path) = match dir {
            Directory::Roots => return None,
            Directory::Local { path, .. }
                if !matches!(
                    self.binding(scope.pane),
                    Some(Binding::Local(System::Windows))
                ) =>
            {
                return path.parent().map(|p| Path::Local(p.to_owned()));
            }
            Directory::Local { path, .. } => {
                if let Some(text) = path.to_str() {
                    (System::Windows, text)
                } else {
                    // An unpaired UTF-16 unit in an existing component is
                    // part of the path. Never round-trip it through a label.
                    return path.parent().map(|p| Path::Local(p.to_owned()));
                }
            }
            Directory::Remote { directory, .. } => (System::Linux, directory.path.as_str()),
        };
        match files::split_path(system, path)?.parent() {
            files::Parent::Root => None,
            files::Parent::Drives => Some(Path::Roots),
            files::Parent::Directory(s) => Some(if system == System::Windows {
                Path::Local(s.into())
            } else {
                Path::Remote(s)
            }),
        }
    }
    pub fn navigate(&mut self, path: Path, now: Duration) -> Vec<Event> {
        let mut out = vec![];
        self.start(Intent::Manual { typed: false }, path, now, false, &mut out);
        out
    }
    pub fn navigate_input(&mut self, path: Path, now: Duration) -> Vec<Event> {
        let mut out = vec![];
        self.start(Intent::Manual { typed: true }, path, now, false, &mut out);
        out
    }
    /// Coalesce background notifications. The clock is measured from the
    /// previous completion, not from the last notification in a busy folder.
    pub fn refresh(&mut self, pane: PaneId, now: Duration) -> Vec<Event> {
        if let Some(page) = self.pages.get_mut(&pane) {
            page.pending_refresh = true;
            self.resume_follow(pane, now)
        } else {
            vec![]
        }
    }

    pub fn blocked(&self, pane: PaneId, now: Duration) -> Option<RefreshBlock> {
        use RefreshBlock::*;
        let page = self.pages.get(&pane)?;
        if self.visible != Some(pane) {
            return Some(Hidden);
        }
        if page.binding.unavailable().is_some() {
            return Some(Disconnected);
        }
        if self.switch_at.is_some() {
            return Some(Switching);
        }
        if page.loading {
            return Some(Reading);
        }
        for (held, reason) in [
            (Interaction::Edit, Editing),
            (Interaction::Question, Question),
            (Interaction::Change, Changing),
            (Interaction::Drag, Dragging),
        ] {
            if page.held.contains(&held) {
                return Some(reason);
            }
        }
        (now < page.next_refresh).then_some(Cooldown)
    }

    /// Explicit refresh restarts the requested path, never the folder that
    /// is still on screen behind an in-flight navigation.
    pub fn refresh_now(&mut self, pane: PaneId, now: Duration) -> Vec<Event> {
        let mut out = vec![];
        if self.visible != Some(pane) {
            return self.refresh(pane, now);
        }
        let Some(page) = self.pages.get(&pane) else {
            return out;
        };
        let (intent, path) = self
            .read
            .as_ref()
            .filter(|r| !r.listed)
            .map(|r| (r.intent, r.path.clone()))
            .unwrap_or_else(|| (Intent::Refresh, page.path()));
        self.start(intent, path, now, false, &mut out);
        out
    }
    pub fn follow(&mut self, now: Duration) -> Vec<Event> {
        let mut out = vec![];
        if let Some(pane) = self.visible
            && let Some(page) = self.pages.get_mut(&pane)
        {
            page.following = true;
            page.follow_pending = true;
            if page.follows() {
                self.load_current(now, false, &mut out);
            }
        }
        out
    }
    pub fn terminal(
        &mut self,
        pane: PaneId,
        source: &Binding,
        path: Option<Path>,
        now: Duration,
    ) -> Vec<Event> {
        let Some(page) = self.pages.get_mut(&pane) else {
            return vec![];
        };
        if source != &page.binding
            || path.as_ref().is_some_and(|p| !source.accepts(p))
            || page.terminal == path
        {
            return vec![];
        }
        let was_here = page.at_terminal();
        page.terminal = path;
        page.follow_pending = page.following;
        let header = (!page.following
            && self.visible == Some(pane)
            && was_here != page.at_terminal())
        .then(|| {
            page.header(Scope {
                pane,
                revision: page.revision,
            })
        });
        let mut events = self.resume_follow(pane, now);
        if events.is_empty() {
            events.extend(header);
        }
        events
    }
    fn resume_follow(&mut self, pane: PaneId, now: Duration) -> Vec<Event> {
        let mut out = vec![];
        let Some(page) = self.pages.get(&pane) else {
            return out;
        };
        if self.visible == Some(pane)
            && self.switch_at.is_none()
            && page.follows()
            && page.follow_pending
            && !self
                .read
                .as_ref()
                .is_some_and(|r| matches!(r.intent, Intent::Manual { .. }) && !r.listed)
        {
            self.load_current(now, true, &mut out);
        } else if page.pending_refresh && self.blocked(pane, now).is_none() {
            return self.refresh_now(pane, now);
        }
        out
    }
    pub fn interaction(
        &mut self,
        pane: PaneId,
        why: Interaction,
        active: bool,
        now: Duration,
    ) -> Vec<Event> {
        let Some(page) = self.pages.get_mut(&pane) else {
            return vec![];
        };
        if active {
            page.held.insert(why);
            vec![]
        } else {
            page.held.remove(&why);
            self.resume_follow(pane, now)
        }
    }
    pub fn configure(&mut self, scope: Scope, view: View, now: Duration) -> Vec<Event> {
        if self.visible() != Some(scope) {
            return vec![];
        }
        let page = &self.pages[&scope.pane];
        let mut out = vec![Event::Location {
            view: view.clone(),
            scope,
            binding: page.binding.clone(),
            path: page.path(),
            following: page.following,
            at_terminal: page.at_terminal(),
            writable: self.can_change(scope),
        }];
        let page = self.pages.get_mut(&scope.pane).unwrap();
        out.extend(
            page.list
                .configure(view.clone())
                .into_iter()
                .map(|b| Event::Rows(scope, b)),
        );
        if let Some(r) = &mut self.read
            && let Some((_, staged)) = &mut r.staging
        {
            staged.configure(view);
        }
        out.push(Event::Status(scope, page.status()));
        let next = self.resume_follow(scope.pane, now);
        if next.is_empty() { out } else { next }
    }
    pub fn select(
        &mut self,
        scope: Scope,
        names: impl IntoIterator<Item = Key>,
        selected: bool,
    ) -> Vec<Event> {
        if self.visible() != Some(scope) {
            return vec![];
        }
        self.pages
            .get_mut(&scope.pane)
            .unwrap()
            .list
            .select(names, selected)
            .into_iter()
            .map(|b| Event::Rows(scope, b))
            .collect()
    }
    pub fn anchor(&mut self, scope: Scope, value: Option<Anchor>) {
        if self.visible() == Some(scope) {
            self.pages
                .get_mut(&scope.pane)
                .unwrap()
                .list
                .set_anchor(value);
        }
    }

    pub fn update(&mut self, scope: Scope, update: Update<D, I>, now: Duration) -> Vec<Event>
    where
        I: super::SameFile,
    {
        if self.visible() != Some(scope) || self.read.as_ref().is_none_or(|r| r.scope != scope) {
            return vec![];
        }
        let read = self.read.as_mut().unwrap();
        let page = self.pages.get_mut(&scope.pane).unwrap();
        let mut out = vec![];
        match update {
            Update::Opened(directory) if !read.opened => {
                if !page.binding.accepts(&directory.path()) {
                    return vec![];
                }
                let same = page.directory.as_ref() == Some(&directory);
                if matches!(read.intent, Intent::Manual { .. }) {
                    page.following = false;
                    page.follow_pending = false;
                }
                if same {
                    read.staging = Some((
                        directory,
                        Listing::new(page.binding.system(), page.list.view().clone()),
                    ));
                } else {
                    let mut view = page.list.view().clone();
                    if page
                        .directory
                        .as_ref()
                        .is_some_and(|d| d.path() != directory.path())
                    {
                        view.filter.clear();
                    }
                    page.uncertain = false;
                    page.arrived = scope.revision;
                    page.displayed = scope.revision;
                    page.list = Listing::new(page.binding.system(), view);
                    page.directory = Some(directory);
                    page.dirty = false;
                    out.push(Event::Reset(scope));
                }
                read.opened = true;
                out.push(page.header(scope));
            }
            Update::Names(names) if read.opened && !read.listed => {
                if let Some((_, stage)) = &mut read.staging {
                    stage.append_names(names);
                } else {
                    if read.busy_at.take().is_none() && page.list.rows().len() == 0 {
                        out.push(Event::Status(scope, page.status()));
                    }
                    out.extend(
                        page.list
                            .names(names)
                            .into_iter()
                            .map(|b| Event::Rows(scope, b)),
                    );
                }
            }
            Update::Details(details) if read.opened && !read.listed => {
                if let Some((_, stage)) = &mut read.staging {
                    stage.append_details(details);
                } else {
                    out.extend(
                        page.list
                            .details(details)
                            .into_iter()
                            .map(|b| Event::Rows(scope, b)),
                    );
                }
            }
            Update::Listed { watching } if read.opened && !read.listed => {
                read.busy_at = None;
                read.listed = true;
                page.displayed = scope.revision;
                page.loading = false;
                page.next_refresh = now.saturating_add(Duration::from_secs(1));
                page.dirty = false;
                page.notice = if std::mem::take(&mut page.uncertain) {
                    Some("files.unknownReloaded")
                } else if matches!(
                    page.directory,
                    Some(Directory::Local {
                        writable: false,
                        ..
                    })
                ) {
                    Some("files.unsupportedLocation")
                } else if read.intent == Intent::Follow && read.path == Path::Home {
                    Some("files.homeFallback")
                } else {
                    None
                };
                if let Some((directory, mut staged)) = read.staging.take() {
                    let delta = staged.finish_refresh(&page.list, scope.revision);
                    page.list = staged;
                    page.directory = Some(directory);
                    if let Some(blocks) = delta {
                        out.push(page.header(scope));
                        out.extend(blocks.into_iter().map(|b| Event::Rows(scope, b)));
                        out.push(Event::End(scope, page.list.anchor().cloned()));
                        out.push(Event::Status(scope, page.status()));
                    } else {
                        out.extend(page.show(scope));
                    }
                } else {
                    out.extend(
                        page.list
                            .finish()
                            .into_iter()
                            .map(|b| Event::Rows(scope, b)),
                    );
                    out.push(page.header(scope));
                    out.push(Event::End(scope, page.list.anchor().cloned()));
                    out.push(Event::Status(scope, page.status()));
                }
                if !watching {
                    self.read = None;
                }
            }
            Update::Changed | Update::Finished(Err(_)) if read.listed => {
                // A detached share can terminate the watch instead of signaling a change.
                self.read = None;
                return self.refresh(scope.pane, now);
            }
            Update::Finished(result) => {
                page.loading = false;
                page.next_refresh = now.saturating_add(Duration::from_secs(1));
                if let Err(code) = result {
                    if !read.opened
                        && read.intent == Intent::Follow
                        && read.path != Path::Home
                        && matches!(
                            code,
                            "files.folderMissing"
                                | "files.notDirectory"
                                | "files.remoteDenied"
                                | "files.localDenied"
                        )
                    {
                        self.start(Intent::Follow, Path::Home, now, false, &mut out);
                        return out;
                    }
                    // A failed visit can leave the previous rows on screen.
                    // Give those rows a usable revision without reviving old clicks.
                    if page.displayed < page.arrived {
                        page.displayed = scope.revision;
                    }
                    if !read.opened
                        && let Intent::Manual { typed } = read.intent
                    {
                        let code = if typed && code == "files.folderMissing" {
                            "files.pathNotFound"
                        } else {
                            code
                        };
                        out.push(Event::NavigationError(scope, read.path.clone(), code));
                        page.pending_refresh = page.directory.is_some();
                        out.push(page.header(scope));
                        self.read = None;
                        out.extend(self.resume_follow(scope.pane, now));
                        return out;
                    }
                    page.notice = Some(if page.uncertain {
                        "files.unknownPending"
                    } else {
                        code
                    });
                    page.dirty = true;
                    out.push(page.header(scope));
                    out.push(Event::Status(scope, page.notice));
                }
                self.read = None;
            }
            _ => (),
        }
        out
    }
}
