// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use command::{Command, Name};
use moke_domain::files::Sort;

struct Session {
    label: String,
    home: Option<String>,
    shell: Option<PasteShell>,
}
pub(super) struct Window {
    pub(super) app: Arc<Application>,
    pub(super) browser: Model,
    pub(super) out: Delivery,
    pub(super) zh: bool,
    pub(super) now: Duration,
    sessions: HashMap<PaneId, Session>,
    retiring: HashMap<PaneId, usize>,
    pub(super) connections: HashMap<PaneId, Connection>,
    pub(super) pending: HashMap<u64, (PaneId, Pending)>,
    pub(super) expired_trash: HashMap<u64, PaneId>,
    pub(super) recycled: HashMap<PaneId, String>,
    pub(super) batches: HashMap<PaneId, changes::Active>,
    pub(super) edits: HashMap<PaneId, Edit<Directory, Identity<Item>>>,
    pub(super) viewers: HashMap<PaneId, Viewer<Directory, Identity<Item>>>,
    pub(super) copies: Copies<Directory, Identity<Item>>,
}

impl Window {
    pub(super) fn retire_all(&mut self) -> Delivery {
        let mut d = Delivery::default();
        let mut panes: std::collections::BTreeSet<_> = self
            .sessions
            .keys()
            .chain(self.retiring.keys())
            .chain(self.batches.keys())
            .copied()
            .collect();
        panes.extend(self.pending.values().map(|(pane, _)| *pane));
        for pane in panes {
            self.app.clear_content(pane);
            d.work.push(Work::Retired(pane));
        }
        d.work.push(Work::Unavailable);
        d
    }

    pub(super) fn new(app: Arc<Application>, zh: bool) -> Self {
        Self {
            app,
            zh,
            now: Duration::ZERO,
            browser: Model::default(),
            out: Delivery::default(),
            sessions: HashMap::new(),
            retiring: Default::default(),
            connections: HashMap::new(),
            pending: HashMap::new(),
            expired_trash: HashMap::new(),
            recycled: HashMap::new(),
            batches: HashMap::new(),
            edits: HashMap::new(),
            viewers: HashMap::new(),
            copies: Copies::start().0,
        }
    }
    pub(super) fn home(&self, pane: PaneId) -> Option<&str> {
        self.sessions.get(&pane)?.home.as_deref()
    }
    pub(super) fn insertable(&self, scope: Scope) -> bool {
        self.sessions
            .get(&scope.pane)
            .and_then(|s| s.shell.as_ref())
            .is_some_and(|shell| {
                self.browser
                    .path_text(scope, &[], Some(shell), true)
                    .is_ok()
            })
    }
    pub(super) fn can_insert_row(&self, scope: Scope, key: &Key) -> bool {
        // Check the same quoting rules as the action. If a pane temporarily
        // has no input target its header disables insertion for every row.
        let shell = self
            .sessions
            .get(&scope.pane)
            .and_then(|s| s.shell.as_ref())
            .unwrap_or(&PasteShell::Posix);
        self.browser
            .path_text(scope, std::slice::from_ref(key), Some(shell), true)
            .is_ok()
    }
    pub(super) fn label(&self, pane: PaneId) -> &str {
        self.sessions.get(&pane).map_or("", |v| &v.label)
    }
    pub(super) fn work(&mut self, work: Work) {
        self.out.work.push(work);
    }
    pub(super) fn register(&mut self, pane: PaneId, kind: Pending) -> u64 {
        let id = self.browser.request();
        self.pending.insert(id, (pane, kind));
        id
    }
    pub(super) fn native(&mut self, pane: PaneId, action: Native, pending: Pending) -> Result<()> {
        let binding = self.browser.binding(pane).ok_or(STALE)?.clone();
        let id = self.register(pane, pending);
        self.work(Work::Native {
            id,
            pane,
            binding,
            action,
        });
        Ok(())
    }
    pub(super) fn apply(&mut self, input: Input, now: Duration) -> Delivery {
        self.now = now;
        match input {
            Input::Session {
                pane,
                binding,
                label,
                home,
                shell,
                connection,
            } => {
                self.retiring.remove(&pane);
                let changed = self
                    .browser
                    .binding(pane)
                    .is_some_and(|old| *old != binding);
                let same_host = matches!((self.browser.binding(pane),&binding),
                    (Some(Binding::Remote{host:a,..}),Binding::Remote{host:b,..}) if a==b);
                let mut events = self.browser.session(pane, binding, now);
                if !changed
                    && self
                        .sessions
                        .get(&pane)
                        .is_some_and(|s| s.home != home || s.shell != shell || s.label != label)
                {
                    events.extend(self.browser.location(pane));
                }
                if changed {
                    self.detach(pane, !same_host);
                }
                self.connections.remove(&pane);
                if let Some(conn) = connection
                    && conn.pane == pane
                    && matches!(self.browser.binding(pane),Some(Binding::Remote{host,link:Link::Ready(id)}) if host==&conn.target.host.id && conn.link==Link::Ready(*id))
                {
                    self.connections.insert(pane, *conn);
                }
                self.sessions.insert(pane, Session { label, home, shell });
                self.display(events);
                if changed && self.browser.visible().is_some_and(|s| s.pane == pane) {
                    self.show_transfers();
                }
            }
            Input::Drop {
                scope,
                into,
                sources,
            } => {
                if let Err(code) = self.drop_files(scope, into, sources) {
                    self.notice(scope.pane, code);
                }
            }
            Input::Show(pane) => self.show(pane),
            Input::Language(zh) => {
                self.zh = zh;
                self.show(self.browser.visible().map(|s| s.pane));
            }
            Input::Remove(pane) => {
                let events = self.browser.remove(pane);
                self.display(events);
                *self.retiring.entry(pane).or_default() += 1;
                if self.sessions.remove(&pane).is_some() {
                    self.detach(pane, true);
                }
            }
            Input::Terminal {
                pane,
                binding,
                path,
            } => {
                let events = self.browser.terminal(pane, &binding, path, now);
                self.display(events);
            }
            Input::Refresh(pane) => self.refresh(pane),
            Input::Wake => {
                let expired = self
                    .pending
                    .iter()
                    .filter_map(|(&id, (_, k))| {
                        k.deadline().is_some_and(|at| at <= now).then_some(id)
                    })
                    .collect::<Vec<_>>();
                for id in expired {
                    self.work(Work::Cancel(id));
                    self.receive(id, None);
                }
                let events = self.browser.wake(now);
                self.display(events);
            }
            Input::Command { id, view, args } => {
                let result = Command::parse(view, args).and_then(|(cmd, revision)| {
                    // A late scroll or selection report isn't a failed user operation.
                    let passive = matches!(
                        cmd,
                        Command::Select { .. }
                            | Command::SelectAll { .. }
                            | Command::Anchor { .. }
                            | Command::Interaction { .. }
                    );
                    let result = self.command(view, revision, cmd);
                    if !passive && let Err(code @ (STALE | "files.itemChanged")) = result {
                        self.notice(view, code);
                    }
                    result
                });
                self.out.completed = Some((id, result));
            }
            Input::Local(scope, update)
                if self.browser.visible() == Some(scope)
                    && matches!(self.browser.binding(scope.pane), Some(Binding::Local(_))) =>
            {
                if let disk::Update::Roots(roots) = update {
                    let roots=roots.iter().map(|root|json!({"path":events::key(root.as_os_str()),"display":events::label(root.as_os_str())})).collect::<Vec<_>>();
                    let events =
                        self.browser
                            .update(scope, Update::Opened(files::Directory::Roots), now);
                    self.display(events);
                    let events =
                        self.browser
                            .update(scope, Update::Listed { watching: false }, now);
                    self.display(events);
                    self.emit(
                        scope.pane,
                        json!({"kind":"roots","roots":roots,"revision":scope.revision}),
                    );
                } else if let Some(update) = disk::panel::listed(update) {
                    let events = self.browser.update(scope, update, now);
                    self.listed(scope, events);
                }
            }
            Input::Local(..) => (),
            Input::Remote(scope, result) => {
                if matches!(
                    self.browser.binding(scope.pane),
                    Some(Binding::Remote { .. })
                ) {
                    match result {
                        Ok(listing) => {
                            let events = self.browser.remote_listing(scope, listing, now);
                            self.listed(scope, events);
                        }
                        Err(error) => self.failed(scope, remote_error(Context::List, &error)),
                    }
                }
            }
            Input::FailedRead(scope, code) => self.failed(scope, code),
            Input::Reply(id, reply) => self.receive(id, Some(reply)),
            Input::Timeout(id) => self.receive(id, None),
            Input::Transfers(events) => self.transfers(&events),
            Input::FolderQuestion {
                pane,
                id,
                question,
                answer,
            } => {
                if self.connections.contains_key(&pane) && !answer.is_closed() {
                    let _ = self.question(pane, transfers::Admission::Folder(id, question, answer));
                }
            }
            Input::EndFolderQuestion(id) => self.dismiss_folder(&id),
        }
        self.retiring.retain(|pane, count| {
            if self.batches.contains_key(pane) {
                return true;
            }
            self.out
                .work
                .extend((0..*count).map(|_| Work::Retired(*pane)));
            false
        });
        self.out.deadline = self
            .pending
            .values()
            .filter_map(|(_, k)| k.deadline())
            .chain(self.browser.deadline())
            .min()
            .and_then(|d| self.app.start.checked_add(d));
        std::mem::take(&mut self.out)
    }
    fn listed(&mut self, scope: Scope, events: Vec<Event>) {
        let end = events
            .iter()
            .any(|e| matches!(e,Event::End(s,_) if *s==scope));
        self.display(events);
        if end
            && let Some(v) = self.viewers.get_mut(&scope.pane)
            && let Some(effect) = v.observe(&self.browser)
        {
            self.preview_effect(scope.pane, effect);
        }
    }
    fn failed(&mut self, scope: Scope, code: &'static str) {
        let events = self
            .browser
            .update(scope, Update::Finished(Err(code)), self.now);
        self.display(events);
    }
    pub(super) fn refresh(&mut self, pane: PaneId) {
        let events = self.browser.refresh(pane, self.now);
        self.display(events);
    }
    fn show(&mut self, pane: Option<PaneId>) {
        let events = self.browser.show(pane, self.now);
        self.display(events);
        if let Some(pane) = pane {
            if self.edits.contains_key(&pane) {
                self.field(pane);
            }
            if let Some(active) = self.batches.get_mut(&pane)
                && let Some(step) = active.batch.question().or_else(|| active.batch.progress())
            {
                active.next = self.now;
                self.steps(pane, vec![step]);
            }
            if let Some(v) = self.viewers.get(&pane)
                && let Some(effect) = v.show()
            {
                self.preview_effect(pane, effect);
            }
            self.show_questions(pane);
        }
        self.show_transfers();
    }
    fn detach(&mut self, pane: PaneId, removed: bool) {
        self.app.interrupt(pane);
        self.connections.remove(&pane);
        if self.edits.remove(&pane).is_some() {
            self.field(pane);
        }
        let dismiss = self
            .pending
            .iter()
            .filter_map(|(&id, (p, k))| (*p == pane && k.question()).then_some(id))
            .collect::<Vec<_>>();
        for id in dismiss {
            self.emit(pane, json!({"kind":"dismiss","request":id}));
        }
        if removed {
            self.expired_trash.retain(|_, owner| *owner != pane);
            self.close_preview(pane);
        } else if let Some(viewer) = self.viewers.get_mut(&pane) {
            let cancel = viewer.disconnect();
            let shown = viewer.show();
            if let Some(cancel) = cancel {
                self.preview_effect(pane, cancel);
            }
            if let Some(shown) = shown {
                self.preview_effect(pane, shown);
            }
        }
        let copies = if removed {
            self.copies.close(Some(pane))
        } else {
            self.copies.disconnect(pane)
        };
        for effect in copies {
            self.copy_effect(pane, effect, None);
        }
        if let Some(active) = self.batches.get_mut(&pane) {
            let steps = active.batch.stop(&mut self.browser, self.now);
            self.steps(pane, steps);
        }
        let ids = self
            .pending
            .iter()
            .filter_map(|(&id, (p, k))| {
                (*p == pane && !k.changing() && (removed || !matches!(k, Pending::Launch(_))))
                    .then_some(id)
            })
            .collect::<Vec<_>>();
        for id in ids {
            if let Some((_, k)) = self.pending.remove(&id)
                && !k.question()
            {
                self.work(Work::Cancel(id));
            }
        }
    }

    fn command(&mut self, pane: PaneId, revision: Option<u64>, cmd: Command) -> Result<()> {
        use Command::*;
        if let Answer { request, choice } = cmd {
            return self.answer(pane, request, &choice);
        }
        if let Stop { request } = cmd {
            return self.stop(pane, request);
        }
        if let Interaction { reason, active } = &cmd {
            let why = match reason.as_str() {
                "menu" => files::Interaction::Menu,
                "drag" => files::Interaction::Drag,
                _ => return Err(INVALID),
            };
            // An interaction can outlive both its rows and the visible pane.
            if *active {
                self.browser.command_scope(Scope {
                    pane,
                    revision: revision.ok_or(STALE)?,
                })?;
            }
            let events = self.browser.interaction(pane, why, *active, self.now);
            self.display(events);
            return Ok(());
        }
        let scope = self
            .browser
            .visible()
            .filter(|s| s.pane == pane)
            .ok_or(STALE)?;
        if let Show = cmd {
            self.show(Some(pane));
            return Ok(());
        }
        if let Transfer { task, operation } = cmd {
            return self.transfer(pane, &task, &operation);
        }
        if matches!(cmd, Back | Reload) {
            return self.viewer_command(pane, cmd);
        }
        // Navigation remains possible even when the requested directory
        // never opened. Parent belongs to the rows on screen, not the path
        // of a read still in flight.
        let shown = Scope {
            pane,
            revision: revision.unwrap_or(0),
        };
        match cmd {
            Refresh | Follow | Home | Roots | Navigate { .. } => (),
            Parent if self.browser.displayed(pane) == Some(shown) => (),
            _ => {
                self.browser.command_scope(shown)?;
            }
        }
        if self.edits.contains_key(&pane)
            && matches!(cmd, Draft { .. } | Submit { .. } | CancelEdit)
        {
            return self.edit_command(pane, cmd);
        }
        let now = self.now;
        let binding = self.browser.binding(pane).ok_or(STALE)?;
        let checked = |name: Name, change: bool| {
            let key = name.key();
            self.browser.check_entry(shown, &key, change)?;
            Ok(key)
        };
        let keys = |names: Vec<Name>, change: bool| {
            names
                .into_iter()
                .map(|name| checked(name, change))
                .collect::<Result<Vec<_>>>()
        };
        let events = match cmd {
            Refresh => self.browser.refresh_now(pane, now),
            Follow => self.browser.follow(now),
            Home => self.browser.navigate(Path::Home, now),
            Roots if matches!(binding, Binding::Local(_)) => {
                self.browser.navigate(Path::Roots, now)
            }
            Parent => self
                .browser
                .navigate(self.browser.parent(scope).ok_or(INVALID)?, now),
            Navigate { path, typed } => {
                let home = self.sessions[&pane].home.as_deref();
                let path = match path {
                    Name::Text(path) => Path::typed(
                        binding.system(),
                        matches!(binding, Binding::Remote { .. }),
                        &path,
                        home,
                    )
                    .ok_or("files.invalidPath")?,
                    #[cfg(unix)]
                    Name::Raw(bytes)
                        if matches!(binding, Binding::Local(_))
                            && bytes.starts_with(b"/")
                            && !bytes.contains(&0) =>
                    {
                        use std::os::unix::ffi::OsStringExt;
                        Path::Local(std::ffi::OsString::from_vec(bytes).into())
                    }
                    #[cfg(windows)]
                    Name::Raw(units)
                        if matches!(binding, Binding::Local(_))
                            && !typed
                            && !units.contains(&0) =>
                    {
                        use std::os::windows::ffi::OsStringExt;
                        use std::path::{Component, Prefix};
                        let path = PathBuf::from(std::ffi::OsString::from_wide(&units));
                        if !path.is_absolute()
                            || !matches!(path.components().next(),
                            Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_) | Prefix::UNC(..)))
                        {
                            return Err("files.invalidPath");
                        }
                        Path::Local(path)
                    }
                    _ => return Err("files.invalidPath"),
                };
                if typed {
                    self.browser.navigate_input(path, now)
                } else {
                    self.browser.navigate(path, now)
                }
            }
            Enter { key } => {
                let key = checked(key, false)?;
                let row = &self
                    .browser
                    .listing(scope)
                    .and_then(|l| l.get(&key))
                    .ok_or(STALE)?
                    .row;
                if !row.directory()
                    || row
                        .detail
                        .as_ref()
                        .is_some_and(|v| v.as_ref().is_ok_and(|d| d.package))
                {
                    return self.preview(scope, key);
                }
                let path = self.browser.paths(scope, &[key])?.pop().ok_or(STALE)?;
                self.browser.navigate(path, now)
            }
            View {
                sort,
                reverse,
                hidden,
                filter,
            } => {
                let sort = match sort.as_str() {
                    "name" => Sort::Name,
                    "time" => Sort::Time,
                    "size" => Sort::Size,
                    _ => return Err(INVALID),
                };
                self.browser.configure(
                    scope,
                    files::View {
                        sort,
                        reverse,
                        hidden,
                        filter,
                    },
                    now,
                )
            }
            Select {
                keys: names,
                selected,
            } => self
                .browser
                .select(scope, names.into_iter().map(Name::key), selected),
            SelectAll {
                selected,
                count,
                hidden,
                filter,
            } => {
                let list = self.browser.listing(scope).ok_or(STALE)?;
                // Filtering can change the visible set without a new directory revision.
                if !list.complete()
                    || list.view().hidden != hidden
                    || list.view().filter != filter
                    || list.rows().len() != count
                    || self.browser.displayed(pane) != Some(shown)
                {
                    return Err(STALE);
                }
                let names: Vec<_> = list.rows().map(|r| r.key.clone()).collect();
                self.browser.select(scope, names, selected);
                // Only clients that request this shortcut receive its compact echo.
                self.emit(
                    pane,
                    json!({"kind":"rows","revision":shown.revision,"block":{"all":selected}}),
                );
                return Ok(());
            }
            CopySelection { count } => {
                let list = self.browser.listing(scope).ok_or(STALE)?;
                let names: Vec<_> = list
                    .rows()
                    .filter(|row| list.selection().contains(&row.key))
                    .map(|row| row.key.clone())
                    .collect();
                if names.is_empty() || names.len() != count {
                    return Err("files.itemChanged");
                }
                for key in &names {
                    self.browser.check_entry(shown, key, false)?;
                }
                let text = self.browser.path_text(scope, &names, None, false)?;
                return self.native(pane, Native::Copy(text), Pending::Native);
            }
            Anchor { key, offset } => {
                self.browser.anchor(
                    scope,
                    key.map(|k| files::Anchor {
                        name: k.key(),
                        offset,
                    }),
                );
                vec![]
            }
            Create { folder } => return self.begin_edit(scope, None, folder),
            Rename { key } => return self.begin_edit(scope, Some(checked(key, true)?), false),
            Delete { keys: names } => {
                return self.change(scope, Change::Delete(keys(names, true)?));
            }
            Preview { key } => return self.preview(scope, checked(key, false)?),
            Open { key, handler } => return self.open_file(scope, checked(key, false)?, handler),
            Reveal { key } => {
                let names = key
                    .map(|name| checked(name, false))
                    .transpose()?
                    .into_iter()
                    .collect::<Vec<_>>();
                let Some(Path::Local(path)) = self.browser.paths(scope, &names)?.pop() else {
                    return Err(INVALID);
                };
                return self.native(pane, Native::Reveal(path), Pending::Native);
            }
            CopyPath { keys: names } => {
                let text = self
                    .browser
                    .path_text(scope, &keys(names, false)?, None, false)?;
                return self.native(pane, Native::Copy(text), Pending::Native);
            }
            InsertPath { keys: names } => {
                let shell = self.sessions[&pane]
                    .shell
                    .as_ref()
                    .ok_or("files.inputUnavailable")?;
                let text =
                    self.browser
                        .path_text(scope, &keys(names, false)?, Some(shell), true)?;
                return self.native(pane, Native::Insert(text), Pending::Native);
            }
            Import { into, folders } => {
                return self.import(
                    scope,
                    into.map(|name| checked(name, true)).transpose()?,
                    folders,
                );
            }
            Download {
                keys: names,
                choose,
            } => return self.download(scope, keys(names, false)?, choose),
            _ => return Err(INVALID),
        };
        self.display(events);
        Ok(())
    }
}
