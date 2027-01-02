// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! From the request for a session to its pane. The host or the shell is looked up away from the
//! window. Until a session that is opened again can be used, the one before it is kept whole.
use super::{
    work::{blocking, guarded},
    *,
};
use crate::{local_shell::Start, preferences::default_id, remote};

/// A request that still looks up what it opens.
pub(super) struct Starting {
    pub size: Size,
    pub id: u64,
    pub op: Op,
    pub cancel: Flag,
    /// The host card, a local shell ID or null before the default is resolved.
    pub reference: Value,
    /// The attempt that this one is to follow in the same view.
    pub after: Option<u64>,
    pub retry: remote::Retry,
}

pub(super) enum Found {
    Shell(Launch),
    Host(Box<remote::Host>),
    /// A session of a host that was already connected for the choice.
    Staged(Arc<Link>),
}

impl Found {
    /// All routes, including a default and the first selection of a restored
    /// tab, use the same lazy network binding. Recheck revocation at delivery.
    pub(super) async fn remote(
        host: remote::Host,
        networks: &crate::network::Networks,
        data: Access,
    ) -> Result<Self> {
        networks
            .prepare_host(&host.target, move || data.options())
            .await?;
        Ok(Self::Host(Box::new(host)))
    }
}

/// Why no pane came of it. A login that got as far as an attempt can be asked about later.
pub(super) struct Refused {
    pub code: &'static str,
    pub login: Option<(Arc<Login>, Arc<Link>)>,
}
impl From<&'static str> for Refused {
    fn from(code: &'static str) -> Self {
        Self { code, login: None }
    }
}

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    pub(super) async fn begin(&mut self, mut c: Command) -> Result<()> {
        let view = c.view;
        let mut old = None;
        let edited = c.op == Op::Restart && c.args.get("host").is_some();
        let busy = if edited { "stale" } else { "busy" };
        if c.op == Op::Open {
            if view <= self.high || view >= 1 << 62 {
                return Err("already_open");
            }
            self.high = view;
            if c.args.get("duplicate").is_some() {
                self.copy_shell(&mut c.args)?;
            }
        } else if self.starting.contains_key(&view) || self.chosen_for(view) {
            return Err(busy);
        } else if let Some(p) = self.panes.get(&view) {
            if !p.stage.terminal() || p.opening.is_some() {
                return Err(busy);
            }
            old = p.remote.as_ref().map(|(login, _)| &login.host);
        } else if !self.failed.contains_key(&view) {
            return Err("missing");
        }
        if c.op == Op::Restart
            && !edited
            && !self.panes.contains_key(&view)
            && let Some(shell) = self.deferred_shell(view)
        {
            c.args["shell"] = shell.into();
        }
        let pane = self.panes.get(&view);
        let (retry, reference) = if edited {
            let prior = old.map(|h| &h.card).or_else(|| self.failed.get(&view));
            let retry = remote::Retry::edited(
                &c.args,
                prior.unwrap_or(&Value::Null),
                pane.map_or(0, |p| p.attempt),
                true,
            )?;
            (retry, c.args["host"].take())
        } else {
            let retry = remote::Retry::requested(
                &c.args,
                pane.and_then(|p| p.remote.as_ref().map(|(login, _)| login.as_ref())),
                pane.and_then(|p| p.link()).map(AsRef::as_ref),
                pane.and_then(|p| p.reason).unwrap_or_default(),
            )?;
            let reference = match c.op {
                Op::Open => c.args.get("host").cloned(),
                _ => old
                    .map(|host| host.card.clone())
                    .or_else(|| self.failed.get(&view).filter(|v| v.is_object()).cloned()),
            };
            (retry, reference.unwrap_or_default())
        };
        let old = old.cloned();
        let mut size = self.initial_size(view);
        if c.op == Op::Open {
            if let Some(split) = c.args.get("split") {
                match self.split(view, split) {
                    Ok(first) => {
                        size = first;
                        if let Some(surface) =
                            self.surfaces.iter_mut().find(|s| s.focus.view == view)
                        {
                            surface.size = first;
                        }
                    }
                    Err(error) => {
                        self.shared.events.layout_error(c.id, error);
                        if self.workspace.tab(view).is_some() {
                            self.remove(view, "cancelled").await;
                        } else {
                            self.hide(view).await;
                            self.shared.events.notify(view, "exit", Value::Null);
                        }
                        return Ok(());
                    }
                }
            } else {
                self.change(
                    crate::layout::Change::Open {
                        view,
                        after: c.args["after"].as_u64(),
                    },
                    &Value::Null,
                )?;
            }
        }
        let (id, tx) = (c.id, self.tx.clone());
        if c.op == Op::Open
            && reference.is_null()
            && c.args.get("shell").is_none()
            && c.args["local"] != true
        {
            self.open_default(&c);
        } else if reference.is_null() {
            // Behind a change of the settings that was asked for before.
            let mut args = c.args.clone();
            if c.op == Op::Restart
                && args.get("shell").is_none()
                && let Some(shell) = self.panes.get(&view).and_then(|p| p.shell.as_ref())
            {
                args["shell"] = shell.clone().into();
            }
            let launch = self.launch(&args);
            self.settings.push(async move {
                let found = guarded(launch).await.map(Found::Shell);
                let _ = tx.send(Work::Found(view, id, found)).await;
            });
        } else {
            let catalog = self.desktop.catalog.clone();
            let networks = self.desktop.networks.clone();
            let data = self.data.clone();
            let reference = reference.clone();
            let restored = self.restore_target(view).filter(|_| old.is_none()).cloned();
            tokio::spawn(async move {
                let found = guarded(async move {
                    let host = if edited {
                        catalog.opening(&reference, old.as_ref(), retry).await?
                    } else if let Some(remote) = restored {
                        remote.resolve(&catalog).await?
                    } else if let Some(target) = reference.get("default") {
                        catalog.resolve_default(target).await?
                    } else {
                        catalog.opening(&reference, old.as_ref(), retry).await?
                    };
                    Found::remote(host, &networks, data).await
                })
                .await;
                let _ = tx.send(Work::Found(view, id, found)).await;
            });
        }
        let starting = Starting {
            size,
            id,
            op: c.op,
            cancel: c.cancel,
            reference: if reference.is_null() {
                c.args["shell"].clone()
            } else {
                reference
            },
            after: self.panes.get(&view).map(|p| p.attempt),
            retry,
        };
        self.starting.insert(view, starting);
        Ok(())
    }

    pub(super) async fn found(&mut self, view: u64, id: u64, found: Result<Found>) {
        if self.look.is_none() {
            self.prepared.push((view, id, found));
            return;
        }
        // Its tab can be closed by now. One that was given up is answered as such.
        let waiting = |s: &Starting| s.id == id && !s.cancel.load(Ordering::Acquire);
        if !self.starting.get(&view).is_some_and(waiting) {
            return;
        }
        let mut s = self.starting.remove(&view).unwrap();
        if self.panes.get(&view).map(|p| p.attempt) != s.after {
            if !self.panes.contains_key(&view) && !self.failed.contains_key(&view) {
                self.remove(view, "cancelled").await;
            }
            // Something else stands there now, which this says nothing about.
            return self.shared.events.complete_open(view, id, Err("cancelled"));
        }
        // A revocation may have reached the window before this lookup.
        let found = match found {
            Ok(Found::Host(host)) if self.desktop.networks.revoked(&host) => Err("ROUTE_CHANGED"),
            other => other,
        };
        let found = match found {
            Ok(found) => found,
            Err(code) => {
                return self
                    .refused(view, s.id, s.op, s.reference, code.into())
                    .await;
            }
        };
        if let Found::Host(host) = &found {
            self.shared
                .events
                .notify(view, "resolvedHost", host.card.clone());
        }
        let existing = match &found {
            Found::Host(host) if s.op == Op::Open && host.card["tmux"] == true => self
                .visible_panes()
                .find(|p| {
                    !p.cancelled()
                        && p.link()
                            .is_some_and(|l| l.pending() && !l.changed() && l.host.same_route(host))
                })
                .map(|p| p.view),
            _ => None,
        };
        if let Some(existing) = existing {
            // It still asks for the session of that server, once is enough.
            let actual = json!({"view":existing});
            self.redirect(view, existing);
            self.shared.events.complete(id, Ok(Some(actual)));
            self.remove(view, "cancelled").await;
            return;
        }
        if let Found::Shell(shell) = &found {
            s.reference = shell.shell.clone().into();
        }
        if let Found::Shell(shell) = &found
            && let Some(saved) = self.layout.kept.get_mut(&view)
            && let crate::window::Open::Shell(id) = &mut saved.open
            && *id != shell.shell
        {
            self.shared.events.notify(
                view,
                "fallback",
                json!({"name":shell.name,"remote":false,"missing":defaults::shell_name(id)}),
            );
            id.clone_from(&shell.shell);
        }
        let again = (s.op == Op::Restart).then_some(s.retry);
        let size = self.surface(view).map_or(s.size, |s| s.size);
        match Pane::open(self, view, size, (id, s.cancel), found, again).await {
            Ok(pane) => self.install(pane).await,
            Err(refused) => self.refused(view, id, s.op, s.reference, refused).await,
        }
    }

    /// Nothing came of a request. What was there before stays.
    pub(super) async fn refused(
        &mut self,
        view: u64,
        id: u64,
        op: Op,
        reference: Value,
        refused: Refused,
    ) {
        let code = refused.code;
        let events = &self.shared.events;
        let another = self.starting.contains_key(&view) || self.chosen_for(view);
        if let Some(pane) = self.panes.get_mut(&view) {
            let over = pane.stage.terminal() && pane.opening.is_none() && !another;
            if op == Op::Restart
                && let Some(remote) = refused.login
            {
                // The attempt was already told, so what is said of it belongs to that one.
                self.desktop.unregister(pane.attempt);
                let attempt = remote.0.attempt;
                if let Some((_, link)) = pane.fail(attempt, Some(remote), Some(code)) {
                    self.desktop.sessions.close(&link).await;
                }
                pane.publish(events);
            } else if op == Op::Restart && over {
                // The window listens to the attempt before again once it knows that there is no other.
                events.complete_open(view, id, Err(code));
                pane.untried(code);
                return pane.publish(events);
            }
        } else if op == Op::Open && code != "already_open" {
            if self.workspace.tab(view).is_none() {
                self.hide(view).await;
                events.notify(view, "exit", Value::Null);
            } else if code == "cancelled" {
                self.remove(view, "cancelled").await;
            } else {
                self.failed.insert(view, reference);
            }
        }
        events.complete_open(view, id, Err(code));
    }

    /// Puts a pane in its place. One that has ended is kept behind it until it can be used.
    pub(super) async fn install(&mut self, mut pane: Pane) {
        let view = pane.view;
        if self.panes.get(&view).is_some_and(|p| !p.stage.terminal())
            && let Some(slot) = self.uploads.get(&view)
        {
            slot.uploads.interrupt().await;
        }
        self.check_upload_target(&pane);
        pane.foreground_window(self.shared).await;
        self.failed.remove(&view);
        if let Some(saved) = self.layout.kept.get(&view) {
            pane.row.custom.clone_from(&saved.title);
        }
        self.finish_input(view, paste::End::Stop).await;
        let previous = self.panes.remove(&view);
        if let Some(s) = self.surfaces.iter_mut().find(|s| s.focus.view == view) {
            s.discard(self.shared);
            pane.show(true, s.focus.binding, s.size).await;
        }
        pane.status.changed = true;
        if let Some(mut previous) = previous {
            pane.row.custom.clone_from(&previous.row.custom);
            pane.last_directory.clone_from(&previous.last_directory);
            if let Some(s) = self.surface(view) {
                previous
                    .close_find(s.focus.binding, &self.shared.events)
                    .await;
                previous.show(false, s.focus.binding, s.size).await;
            }
            if previous.stage.terminal() {
                pane.previous = Some(Box::new(previous));
            } else {
                self.retire(previous, None);
            }
        }
        self.panes.insert(view, pane);
    }

    /// Once an attempt has its result, one of the two sessions goes.
    pub(super) async fn settle(&mut self) {
        let settled = |p: &&mut Pane| p.previous.is_some() && p.opening.is_none();
        while let Some(pane) = self.panes.values_mut().find(settled) {
            let mut previous = *pane.previous.take().unwrap();
            if !pane.stage.terminal() || pane.reason.is_none() && pane.stage != Stage::Failed {
                self.retire(previous, None);
                continue;
            }
            // It never got to be used. Its reason goes below what was on the screen before.
            let mut pane = self.panes.remove(&previous.view).unwrap();
            self.desktop.unregister(previous.attempt);
            let link = previous.fail(pane.attempt, pane.remote.take(), pane.reason);
            if let Some((_, link)) = link {
                self.desktop.sessions.close(&link).await;
            }
            // Its login goes on with the pane.
            pane.attempt = 0;
            previous.last = pane.last.take();
            self.back(previous, &pane).await;
            self.retire(pane, None);
        }
    }

    /// Requests that were given up before they had a result.
    pub(super) async fn give_up(&mut self) {
        for pane in self.panes.values() {
            if let Some((login, _)) = &pane.remote
                && login.host.uses_mosh()
            {
                login.cancel_control();
            }
        }
        let cancelled = |s: &Starting| s.cancel.load(Ordering::Acquire);
        while let Some((&view, _)) = self.starting.iter().find(|(_, s)| cancelled(s)) {
            let s = self.starting.remove(&view).unwrap();
            let events = &self.shared.events;
            if s.op == Op::Open {
                self.remove(view, "cancelled").await;
            }
            events.complete_open(view, s.id, Err("cancelled"));
            if let Some(pane) = self.panes.get_mut(&view) {
                pane.last = Value::Null;
                pane.publish(events);
            }
        }
        while let Some(view) = self.panes.values().find(|p| p.cancelled()).map(|p| p.view) {
            let pane = self.panes.get_mut(&view).unwrap();
            if !pane.again && pane.previous.is_none() {
                self.remove(view, "cancelled").await;
                continue;
            }
            let (id, _) = pane.opening.take().unwrap();
            self.shared.events.finish(id, Err("cancelled"));
            if let Some(mut previous) = pane.previous.take() {
                let pane = self.panes.remove(&view).unwrap();
                previous.rolled_back = pane.attempt;
                previous.last = Value::Null;
                self.back(*previous, &pane).await;
                self.retire(pane, None);
            } else {
                pane.abandon("cancelled");
                pane.publish(&self.shared.events);
            }
        }
    }

    /// Shows a session again in the place of the one that was to follow it.
    async fn back(&mut self, mut previous: Pane, pane: &Pane) {
        let view = previous.view;
        previous.row.custom.clone_from(&pane.row.custom);
        previous.status.changed = true;
        previous.foreground_window(self.shared).await;
        if let Some(s) = self.surfaces.iter_mut().find(|s| s.focus.view == view) {
            s.discard(self.shared);
            previous.show(true, s.focus.binding, s.size).await;
        }
        previous.publish(&self.shared.events);
        self.panes.insert(view, previous);
    }

    /// Finds the shell and the folder it starts in. The settings are read when its turn comes.
    pub(super) fn launch(
        &self,
        args: &Value,
    ) -> impl Future<Output = Result<Launch>> + Send + use<W> {
        let prepare = self.prepare_shell(args);
        let prefs = self.options.files.clone();
        let known = self.options.data.clone();
        async move {
            let data = blocking(move || prefs.settings()).await.unwrap_or(known);
            prepare(data).await
        }
    }

    pub(super) fn prepare_shell(
        &self,
        args: &Value,
    ) -> impl FnOnce(Value) -> std::pin::Pin<Box<dyn Future<Output = Result<Launch>> + Send>>
    + Send
    + use<W> {
        let version = crate::app_version();
        let files = self.options.files.clone();
        let external = args["directory"].as_str().map(PathBuf::from);
        let source = args["after"].as_u64().and_then(|id| self.visible_pane(id));
        let source = source
            .filter(|p| {
                p.stage == Stage::Ready
                    && p.remote.is_none()
                    && args.get("sourceAttempt").is_none_or(|a| *a == p.attempt)
            })
            .and_then(|p| p.process.clone());
        let restart = args["view"].as_u64().filter(|_| args["op"] == "restart");
        let saved = restart.and_then(|view| self.layout.kept.get(&view));
        let restoring = saved.is_some();
        let restored_dir = restart
            .and_then(|view| self.panes.get(&view))
            .and_then(|p| p.last_directory.as_deref())
            .or_else(|| saved.map(|s| s.dir.as_str()))
            .map(PathBuf::from);
        let duplicate = args["duplicate"].is_u64() || restored_dir.is_some();
        let clean = args["clean"] == true;
        let local = args["local"] == true;
        let explicit = args.get("shell").map(|s| s.as_str().map(str::to_owned));
        let isolated = self.isolated_home.clone();
        let locale = self.locale.clone();
        move |data| {
            Box::pin(async move {
                let explicit = explicit.map(|s| s.ok_or("invalid")).transpose()?;
                let directory = match (&external, &source) {
                    (Some(path), _) => Some(path.clone()),
                    (_, Some(process)) => process.directory().await,
                    _ => restored_dir,
                };
                blocking(move || {
                    let at_home = external.is_none() && !duplicate && data["newTabAtHome"] == true;
                    let directory = directory.filter(|_| !at_home);
                    if let Some(home) = &isolated {
                        let shell = profile::TEST_SHELL;
                        if !restoring && explicit.is_some_and(|id| id != format!("unix:{shell}")) {
                            return Err("launch.missing");
                        }
                        #[cfg(target_os = "macos")]
                        let switches = vec!["-f".into()];
                        #[cfg(target_os = "linux")]
                        let switches = vec!["--noprofile".into(), "--norc".into()];
                        let root = home.canonicalize().ok();
                        let checked = directory.and_then(|p| p.canonicalize().ok());
                        let cwd = checked
                            .as_deref()
                            .filter(|p| root.as_ref().is_some_and(|r| p.starts_with(r)))
                            .filter(|p| crate::unix::discover::directory_exists(p))
                            .unwrap_or(home);
                        return Launch::isolated(home, cwd, shell.as_ref(), switches, version)
                            .map_err(|_| "launch.start");
                    }
                    let catalog = files.shells(false)?;
                    let chosen = if let Some(id) = explicit {
                        match default_id(Some(&catalog), &id) {
                            Ok(shell) => Some(shell),
                            Err(_) if restoring => None,
                            Err(_) => return Err("launch.missing"),
                        }
                    } else if local {
                        None
                    } else {
                        data["defaultShell"]
                            .as_str()
                            .and_then(|s| default_id(Some(&catalog), s).ok())
                    };
                    let id = chosen
                        .as_ref()
                        .or(catalog.automatic.as_ref())
                        .ok_or("launch.start")?;
                    let shell = catalog.shells.iter().find(|s| &s.id == id);
                    let shell = shell.ok_or("launch.start")?;
                    let current = directory.as_deref().and_then(|p| p.to_str());
                    let start = if let Some(path) = external.as_deref() {
                        Start::External(path.to_str().ok_or("invalid")?)
                    } else if duplicate {
                        Start::Split(current)
                    } else {
                        Start::Tab { at_home, current }
                    };
                    Launch::selected(shell, start, clean, version, &locale)
                        .map_err(|_| "launch.start")
                })
                .await
            })
        }
    }
}
