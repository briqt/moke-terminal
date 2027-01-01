// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! A remote choice can need a management login while a second pane is
//! still interactive. A staged link is adopted only by its original target.
use super::{open::Found, *};
use crate::remote::{
    Login,
    sessions::{Answer, Link, Operation, Request, desktop::Attachment},
};
use moke_domain::{Destination, TmuxSessionRef};
use tokio::time::Instant;

fn management_event(event: &'static str) -> &'static str {
    match event {
        "ask" => "manageAsk",
        "dismiss" => "manageDismiss",
        other => other,
    }
}

pub(super) struct Choice {
    size: Size,
    request: Arc<Request>,
    command: Command,
    source: u64,
    original: Option<u64>,
    target: Option<TmuxSessionRef>,
    login: Option<Arc<Login>>,
}

impl Choice {
    pub(super) fn provisional(&self) -> Option<u64> {
        self.original.is_none().then_some(self.command.view)
    }

    fn current<W>(&self, window: &Window<'_, W>) -> bool {
        let source = window.visible_pane(self.source);
        window.workspace.tab(self.command.view).is_some()
            && !self.request.cancelled()
            && !self.request.source().changed()
            && source.is_some_and(|p| {
                p.link()
                    .is_some_and(|l| Arc::ptr_eq(l, self.request.source()))
                    && (p.stage == Stage::Ready
                        || self.request.writing() && p.stage == Stage::Ended)
            })
            && self.original == window.visible_pane(self.command.view).map(|p| p.attempt)
    }
}

impl Pane {
    pub fn link(&self) -> Option<&Arc<Link>> {
        self.remote.as_ref().map(|r| &r.1)
    }
    pub fn selectable(&self) -> bool {
        self.stage == Stage::Ready
            && self.opening.is_none()
            && self.link().is_some_and(|l| l.enabled && !l.changed())
    }
}

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    pub(super) fn management(&self, view: u64, attempt: u64) -> Option<&Arc<Login>> {
        self.choices
            .values()
            .filter(|c| c.command.view == view && c.current(self))
            .filter_map(|c| c.login.as_ref())
            .find(|login| login.attempt == attempt)
    }

    /// Whether a remote session that was chosen is on its way to this view.
    pub(super) fn chosen_for(&self, view: u64) -> bool {
        let landing = |c: &Choice| c.command.view == view && !c.request.refreshing();
        self.choices.values().any(landing)
    }

    /// The host of a session that is still being chosen for a new view.
    pub(super) fn chosen_host(&self, view: u64) -> Option<String> {
        let choice = self.choices.values().find(|c| c.command.view == view)?;
        Some(choice.request.source().host.target.host.id.clone())
    }

    pub(super) async fn choose(&mut self, c: Command) -> Result<Option<Value>> {
        let source = if matches!(c.op, Op::RemoteSelect | Op::RemoteCreate) {
            c.args["sourceView"].as_u64().ok_or("invalid")?
        } else {
            c.view
        };
        let p = self
            .visible_pane(source)
            .filter(|p| p.selectable() && c.args["attempt"] == p.attempt)
            .ok_or("stale")?;
        let link = p.link().ok_or("stale")?.clone();
        if self.desktop.networks.revoked(&link.host) {
            return Err("stale");
        }
        if self.choices.values().any(|other| {
            (!other.request.refreshing() || c.op == Op::RemoteRefresh)
                && [source, c.view]
                    .iter()
                    .any(|&v| v == other.source || v == other.command.view)
        }) {
            return Err("busy");
        }
        // A pane that is about to follow this one was already chosen in it.
        if self.visible_panes().any(|p| {
            let picked = p.picker.as_ref().filter(|_| p.opening.is_some());
            picked.is_some_and(|(view, l)| *view == source && Arc::ptr_eq(l, &link))
        }) {
            return Err("busy");
        }
        if c.op == Op::RemoteShell {
            link.choose_shell(
                &self.desktop.port,
                &p.session,
                c.args["generation"].as_i64().ok_or("invalid")?,
            )
            .await?;
            return Ok(Some(json!({"view":source})));
        }
        let operation = link.operation(c.op, &c.args)?;
        let mut replace = false;
        let mut original = Some(p.attempt);
        if matches!(operation, Operation::Select(_) | Operation::Create(_)) {
            let (suggested, reuse) = operation.landing(&p.list, &c.args)?;
            let expected = c.args["targetAttempt"].as_u64().ok_or("stale")?;
            if suggested == 0 {
                if reuse || expected != 0 || c.view <= self.high || c.view >= 1 << 62 {
                    return Err("stale");
                }
                self.high = c.view;
                replace = true;
                original = None;
            } else {
                let prior = self
                    .visible_pane(suggested)
                    .filter(|p| p.view == c.view && p.attempt == expected && p.opening.is_none())
                    .filter(|p| !self.starting.contains_key(&p.view))
                    .ok_or("stale")?;
                let old = prior
                    .link()
                    .filter(|l| l.enabled && !l.changed() && l.host.target == link.host.target)
                    .ok_or("stale")?;
                if reuse && (prior.stage != Stage::Ready || old.pending())
                    || c.op == Op::RemoteCreate && !old.pending()
                {
                    return Err("stale");
                }
                replace = !reuse && (old.pending() || prior.stage.terminal());
                original = Some(prior.attempt);
            }
        }
        self.attempt += 1;
        let id = c.id;
        let view = c.view;
        let target = operation.selection().map(|s| s.session.clone());
        let login = if matches!(operation, Operation::Create(_) | Operation::Rename(..)) {
            let shared = self.shared.clone();
            let login = Login::new(
                self.desktop.port.clone(),
                link.host.clone(),
                self.attempt,
                self.desktop.catalog.clone(),
                c.cancel.clone(),
                move |event, mut body| {
                    body["ownerAttempt"] = original.unwrap_or_default().into();
                    body["command"] = id.into();
                    shared.events.notify(view, management_event(event), body)
                },
            );
            self.desktop.register(login.clone());
            Some(login)
        } else {
            None
        };
        let manager = self.desktop.sessions.clone();
        let request = match manager
            .issue(self.attempt, link, operation, replace, c.cancel.clone())
            .await
        {
            Ok(r) => r,
            Err(e) => {
                if let Some(l) = login {
                    self.desktop.unregister(l.attempt)
                }
                return Err(e);
            }
        };
        if original.is_none()
            && let Err(e) = self.change(
                crate::layout::Change::Open {
                    view,
                    after: Some(source),
                },
                &Value::Null,
            )
        {
            manager.cancel(&request).await;
            if let Some(login) = login {
                self.desktop.unregister(login.attempt);
            }
            return Err(e);
        }
        self.choices.insert(
            id,
            Choice {
                size: self.initial_size(view),
                request: request.clone(),
                command: c,
                source,
                original,
                target,
                login,
            },
        );
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let outcome = manager.answer(&request).await;
            if let Err(e) = tx.send(Work::Chosen(id, outcome)).await
                && let Work::Chosen(_, Ok(Answer::Staged(l))) = e.0
            {
                manager.close(&l).await
            }
        });
        Ok(None)
    }

    pub(super) async fn cancel_choices(&mut self, all: bool) {
        let stale = self
            .choices
            .iter()
            .filter(|(_, c)| all || !c.current(self))
            .map(|(id, _)| *id)
            .collect::<Vec<_>>();
        for id in stale {
            let c = self.choices.remove(&id).unwrap();
            self.desktop.sessions.cancel(&c.request).await;
            if let Some(login) = c.login {
                self.desktop.unregister(login.attempt)
            }
            self.shared
                .events
                .finish(id, Err(if all { "closed" } else { "cancelled" }));
            if c.original.is_none() && self.workspace.tab(c.command.view).is_some() {
                self.remove(c.command.view, "cancelled").await;
            }
        }
    }

    pub(super) async fn chosen(&mut self, id: u64, result: Result<Answer>) {
        let Some(c) = self.choices.remove(&id) else {
            if let Ok(Answer::Staged(l)) = result {
                self.desktop.sessions.close(&l).await
            }
            return;
        };
        if let Some(login) = &c.login {
            self.desktop.finish_login(login.attempt)
        }
        let view = c.command.view;
        let valid = c.current(self);
        let reply = match result {
            Ok(Answer::Staged(link)) => {
                let compatible = self.panes.get(&view).is_none_or(|pane| {
                    let Some(old) = pane.link() else { return false };
                    if pane.opening.is_some() || old.changed() {
                        return false;
                    }
                    if old.pending() {
                        return true;
                    }
                    if !pane.stage.terminal() {
                        return false;
                    }
                    let Destination::Remote { key } = old.project(false, false).destination else {
                        return false;
                    };
                    c.target
                        .as_ref()
                        .is_some_and(|t| key == crate::remote::sessions::projection::key(t))
                });
                if valid
                    && compatible
                    && !link.changed()
                    && !self.desktop.networks.revoked(&link.host)
                {
                    let command = (id, c.command.cancel.clone());
                    let found = Found::Staged(link.clone());
                    let size = self.surface(view).map_or(c.size, |s| s.size);
                    match Pane::open(self, view, size, command, found, None).await {
                        Ok(mut pane) => {
                            if c.source != view
                                && c.target.is_some()
                                && c.request.source().pending()
                            {
                                pane.picker = Some((c.source, c.request.source().clone()));
                            }
                            self.install(pane).await;
                            return;
                        }
                        Err(refused) => {
                            self.desktop.sessions.close(&link).await;
                            Err(refused.code)
                        }
                    }
                } else {
                    self.desktop.sessions.close(&link).await;
                    Err("stale")
                }
            }
            Ok(Answer::Reuse(link)) if valid && !self.desktop.networks.revoked(&link.host) => {
                let reuse = self
                    .panes
                    .values()
                    .find(|p| p.selectable() && p.link().is_some_and(|l| Arc::ptr_eq(l, &link)))
                    .map(|p| p.view);
                // A tab that was closed a moment ago still has the session. Choosing it brings that one back.
                let back =
                    |w: &mut Self, view| !w.hidden.contains_key(&view) || w.undo_close(view).is_ok();
                match (reuse, c.target.as_ref()) {
                    (Some(actual), Some(t)) if link.reuse(t).is_ok() && back(self, actual) => {
                        self.desktop
                            .sessions
                            .track(&link, self.options.data["tmuxScroll"] == true)
                            .await;
                        Ok(actual)
                    }
                    _ => Err("stale"),
                }
            }
            Ok(Answer::Refreshed | Answer::Updated) if valid => Ok(c.source),
            Err(code) => Err(code),
            _ => Err("stale"),
        };
        self.shared
            .events
            .complete(id, reply.map(|view| Some(json!({"view":view}))));
        if let Ok(actual) = reply
            && c.target.is_some()
        {
            self.redirect(view, actual);
            self.redirect(c.source, actual);
        }
        if c.original.is_none() {
            self.remove(view, "cancelled").await;
        }
        if reply.is_ok_and(|actual| actual != c.source) && c.target.is_some() {
            self.retire_picker(c.source, c.request.source()).await;
        }
    }

    async fn retire_picker(&mut self, view: u64, link: &Arc<Link>) {
        if self.panes.get(&view).is_some_and(|p| {
            p.selectable() && link.pending() && p.link().is_some_and(|l| Arc::ptr_eq(l, link))
        }) {
            self.remove(view, "closed").await;
        }
    }

    pub(super) async fn sync_remote(&mut self) {
        self.cancel_choices(false).await;
        let mut views = self.visible_panes().map(|p| p.view).collect::<Vec<_>>();
        views.sort_unstable();
        let mut ids = Vec::new();
        let mut remote = Vec::new();
        let mut completed = Vec::new();
        let mut retire = Vec::new();
        for id in views {
            let p = self.panes.get_mut(&id).unwrap();
            let Some(link) = p.link().cloned() else {
                continue;
            };
            ids.push(link.scope.connection_id.clone());
            // One that may come back keeps its place.
            let behind = p.previous.as_ref().and_then(|p| p.link());
            ids.extend(behind.map(|l| l.scope.connection_id.clone()));
            if !link.enabled {
                continue;
            }
            let sample = link.pane_sample();
            if p.context.sample != sample {
                let mut context = p.context;
                context.sample = sample;
                if p.session
                    .turn(move |d| d.context(context, context.epoch as u64))
                    .await
                    .is_ok_and(|r| r.is_ok())
                {
                    p.context = context;
                    p.mouse.reset();
                    p.dirty = true;
                    if let Some(s) = self.surfaces.iter_mut().find(|s| s.focus.view == id) {
                        s.discard(self.shared);
                    }
                    self.finish_input(id, paste::End::Stop).await;
                }
            }
            let p = self.panes.get_mut(&id).unwrap();
            let attaching = p.stage == Stage::Ready && link.ready_stage() == "opening";
            link.visibility(
                &self.desktop.port,
                (p.context.visible && !self.shared.covered()) || attaching,
                link.pending(),
            )
            .await;
            let mut refresh = link.take_refresh();
            if p.stage == Stage::Ready && p.opening.is_some() {
                link.remember_server(&p.session).await;
                let state = if attaching {
                    link.attachment()
                } else {
                    Ok(true)
                };
                let state = if state == Ok(false) {
                    let now = Instant::now();
                    p.wait
                        .get_or_insert_with(|| Attachment::new(now))
                        .due(now)
                        .map(|read| {
                            refresh |= read;
                            false
                        })
                } else {
                    state
                };
                if state != Ok(false) {
                    p.wait = None;
                    let (command, _) = p.opening.take().unwrap();
                    if let Err(code) = state {
                        p.stage = Stage::Failed;
                        p.reason = Some(code);
                        p.session.stop();
                        completed.push((id, command, Err(code)));
                    } else {
                        self.desktop
                            .sessions
                            .track(&link, self.options.data["tmuxScroll"] == true)
                            .await;
                        completed.push((id, command, Ok(Some(json!({"view":id})))));
                        if link.ready_stage() == "ready"
                            && let Some(old) = p.picker.take()
                        {
                            retire.push(old)
                        }
                    }
                }
            }
            if refresh && p.stage == Stage::Ready && !link.changed() {
                self.attempt += 1;
                self.desktop
                    .sessions
                    .refresh_open(self.attempt, link.clone())
                    .await;
            }
            remote.push(id);
        }
        // Removing a connection from the order would close it before Undo expires.
        ids.extend(
            self.hidden
                .keys()
                .filter_map(|id| self.panes.get(id)?.link())
                .map(|l| l.scope.connection_id.clone()),
        );
        self.desktop.sessions.order(ids).await;
        self.arrange();
        for id in remote {
            let p = self.panes.get_mut(&id).unwrap();
            p.publish(&self.shared.events);
        }
        for (id, command, result) in completed {
            self.shared.events.complete_open(id, command, result);
        }
        if !retire.is_empty() {
            for (view, link) in retire {
                self.retire_picker(view, &link).await;
            }
            self.arrange();
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::unix::storage::temporary;

    #[test]
    fn management_keeps_independent_login_notices() {
        assert_eq!(management_event("ask"), "manageAsk");
        assert_eq!(management_event("dismiss"), "manageDismiss");
        assert_eq!(management_event("trustNotSaved"), "trustNotSaved");
    }

    pub struct Bell;
    impl Wake for Bell {
        fn signal(&self) {}
    }

    /// Does something with a window whose loop does not run.
    pub fn alone(act: impl AsyncFnOnce(&mut Window<'_, Bell>)) {
        let home = std::env::temp_dir().join(crate::new_id().unwrap());
        std::fs::create_dir(&home).unwrap();
        let profile = Some(home.clone());
        let desktop = Desktop::new(
            |kernel| Catalog::open_with_profile(kernel, profile),
            || Some(temporary()),
        );
        let shared = Arc::new(Shared::new(Bell));
        let (tx, _rx) = mpsc::channel(256);
        desktop.handle().block_on(async {
            desktop.port.tmux_start().await.unwrap();
            let mut w = Window::new(
                &desktop,
                &shared,
                tx,
                profile::Options::open(None),
                Access::new(|| None),
            );
            w.isolated_home = Some(home.clone());
            w.look = Some((true, false));
            act(&mut w).await;
            w.close().await;
        });
        std::fs::remove_dir_all(home).unwrap();
    }

    /// The answer to a command, if it has one.
    pub fn answer(shared: &Shared<Bell>, id: u64) -> Option<Value> {
        let (mut bytes, mut n) = (vec![0; 1 << 16], 0);
        let mut found = None;
        while shared.events.poll(&mut bytes, &mut n) == OK {
            let event: Value = serde_json::from_slice(&bytes[..n]).unwrap();
            if event["id"] == id {
                found = Some(event);
            }
        }
        found
    }

    pub fn command(shared: &Shared<Bell>, id: u64, op: Op, view: u64, args: Value) -> Command {
        Command {
            id,
            op,
            view,
            args,
            prompt: None,
            password: None,
            key: None,
            cancel: shared.events.accept(id).unwrap(),
        }
    }

    #[test]
    fn default_host_opens_its_network_and_rejects_late_revocation() {
        cold_network(Entry::Default);
    }

    #[test]
    fn restored_tab_opens_its_network_and_rejects_late_revocation() {
        cold_network(Entry::Restore);
    }

    #[test]
    fn saved_form_opens_its_network_and_rejects_late_revocation() {
        cold_network(Entry::Form);
    }

    enum Entry {
        Default,
        Restore,
        Form,
    }

    fn cold_network(entry: Entry) {
        use crate::window::{Open, Pane as Tab, Remote};
        let _binding = crate::network::TEST_BINDING.lock().unwrap();
        alone(async |w| {
            let d = w.desktop;
            let cancel = AtomicBool::new(false);
            let proxy = json!({"kind":"PROXY","name":"relay","proxyHost":"relay.invalid",
                "proxyPort":1080,"proxyType":"SOCKS5","username":""});
            let saved = d
                .catalog
                .save_network(&d.network, &proxy, Default::default(), &cancel)
                .await
                .unwrap();
            let mut fields = json!({"user":"guest","address":"peer.invalid","tmux":false,"loginCommand":"login"});
            let mut args = json!({"view":1});
            if matches!(entry, Entry::Form) {
                // Change a saved route before signing in to choose a session.
                let prior = d.catalog.save(&fields, &cancel).await.unwrap();
                for key in ["source", "id", "revision"] {
                    fields[key] = prior[key].clone();
                }
                fields["tmux"] = true.into();
            }
            fields["networkId"] = saved["id"].clone();
            let card = d.catalog.save(&fields, &cancel).await.unwrap();
            w.data = Access::new(|| Some(ProfileData::Temporary(temporary())));
            let op = if matches!(entry, Entry::Restore) {
                let host = d.catalog.resolve(&card).await.unwrap();
                let link = d.sessions.first(host).await.unwrap();
                let tab = Tab {
                    open: Open::Host(Remote::capture(&link)),
                    title: String::new(),
                    dir: String::new(),
                };
                d.sessions.close(&link).await;
                w.layout.kept.insert(1, tab);
                w.failed.insert(1, card.clone());
                w.change(
                    crate::layout::Change::Open {
                        view: 1,
                        after: None,
                    },
                    &Value::Null,
                )
                .unwrap();
                w.high = 1;
                Op::Restart
            } else {
                if matches!(entry, Entry::Form) {
                    args["host"] = card.clone();
                } else {
                    w.options.data["defaultShell"] = json!({"host":card["id"]});
                }
                Op::Open
            };
            assert!(matches!(d.networks.active(), Err("NOT_INITIALIZED")));
            let (tx, mut rx) = mpsc::channel(2);
            w.tx = tx;
            w.begin(command(w.shared, 1, op, 1, args)).await.unwrap();
            let result = tokio::time::timeout(LIMIT, rx.recv())
                .await
                .unwrap()
                .unwrap();
            let found = match &result {
                Work::Default(_, _, _, found) | Work::Found(_, _, found) => found,
                _ => panic!("expected a lookup"),
            };
            let Found::Host(host) = found.as_ref().unwrap() else {
                panic!("expected a remote host")
            };
            // Only a restored tab suppresses the saved login command.
            use moke_kernel::{
                control::{OperationId, ReplyKind, RequestId},
                platform::{HostAnswer, HostRequest},
            };
            let login = Login::new(
                d.port.clone(),
                (**host).clone(),
                9,
                d.catalog.clone(),
                Default::default(),
                |_, _| {},
            );
            let request = RequestId {
                owner: OperationId {
                    instance: d.port.instance(),
                    serial: 9,
                },
                generation: 1,
                expected: ReplyKind::Handle,
            };
            let HostAnswer::Commands { login, .. } =
                login.reply(request, HostRequest::Prepare, u64::MAX).await
            else {
                panic!("expected a prepared login")
            };
            assert_eq!(login, if op == Op::Restart { "" } else { "login" });
            assert_eq!(host.card["id"], card["id"]);
            assert_eq!(host.card["networkId"], saved["id"]);
            assert_eq!(host.card["tmux"], matches!(entry, Entry::Form));
            assert!(d.networks.active().is_ok());
            // The catalog changes between the successful lookup and its delivery.
            let list = d.catalog.network_list().await.unwrap();
            d.catalog
                .retire_network(&list["items"][0], false, &cancel)
                .await
                .unwrap();
            assert!(d.networks.revoked(host));
            w.handle(result).await;
            assert!(w.panes.is_empty(), "installed a pane on a revoked network");
            assert_eq!(answer(w.shared, 1).unwrap()["code"], "ROUTE_CHANGED");
        });
    }

    /// A shell in `view`, as it stands before anything was typed.
    pub async fn open(w: &mut Window<'_, Bell>, view: u64) {
        let launch = w.launch(&json!({})).await.unwrap();
        let opened = Pane::open(
            w,
            view,
            w.initial_size(view),
            (0, Flag::default()),
            Found::Shell(launch),
            None,
        )
        .await;
        let Ok(mut pane) = opened else {
            panic!("no shell")
        };
        let mut through = 0;
        while pane.stage != Stage::Ready {
            let snapshot = pane.session.next(through).await.unwrap();
            (through, pane.stage) = (snapshot.through, snapshot.stage);
        }
        pane.opening = None;
        if w.workspace.tab(view).is_none() {
            w.change(
                crate::layout::Change::Open { view, after: None },
                &Value::Null,
            )
            .unwrap();
        }
        w.high = w.high.max(view);
        w.panes.insert(view, pane);
    }

    #[test]
    fn a_control_request_for_the_previous_mosh_login_is_rejected_before_dispatch() {
        alone(async |w| {
            // Keep the terminal transport local. The mosh login and link
            // are real, and admission precedes the network operation.
            w.attempt = 1;
            open(w, 1).await;
            let d = w.desktop;
            let saved = json!({"address":"127.0.0.1","user":"u","protocol":"mosh","tmux":false});
            let card = d
                .catalog
                .save(&saved, &AtomicBool::new(false))
                .await
                .unwrap();
            let host = d.catalog.resolve(&card).await.unwrap();
            assert!(host.uses_mosh());
            let link = d.sessions.first(host.clone()).await.unwrap();
            let pane = w.panes.get_mut(&1).unwrap();
            let attempt = pane.attempt;
            let login = Login::new(
                d.port.clone(),
                host,
                attempt,
                d.catalog.clone(),
                Flag::default(),
                |_, _| panic!("unexpected prompt"),
            );
            pane.remote = Some((login, link));
            let old = command(
                w.shared,
                1,
                Op::ControlLogin,
                1,
                json!({"attempt":attempt-1}),
            );
            assert!(matches!(w.login_control(old), Err("stale")));
            let current = command(w.shared, 2, Op::ControlLogin, 1, json!({"attempt":attempt}));
            assert!(matches!(w.login_control(current), Ok(Reply::Later)));
        });
    }

    #[test]
    fn one_view_waits_for_one_thing_at_a_time() {
        alone(async |w| {
            let (desktop, shared) = (w.desktop, w.shared.clone());
            open(w, 1).await;
            open(w, 2).await;

            // The first one is a session of a host that still asks which remote session to use.
            let link = remote(w, 1).await;
            let attempt = w.panes[&1].attempt;
            let shell = json!({"attempt":attempt,"generation":0});

            // One was chosen in it and still logs in. Until that is over it takes no other choice.
            let next = w.panes.get_mut(&2).unwrap();
            next.picker = Some((1, link.clone()));
            next.opening = Some((0, Flag::default()));
            let again = command(&shared, 1, Op::RemoteShell, 1, shell.clone());
            assert_eq!(w.choose(again).await.err(), Some("busy"));
            w.panes.get_mut(&2).unwrap().opening = None;
            let again = command(&shared, 2, Op::RemoteShell, 1, shell);
            assert_ne!(w.choose(again).await.err(), Some("busy"));

            // A session on its way to a view that has ended keeps that from being opened again.
            w.panes.get_mut(&2).unwrap().stage = Stage::Ended;
            let create = Operation::Create("name".into());
            let manager = &desktop.sessions;
            let request = manager.issue(91, link, create, true, Flag::default()).await;
            let choice = Choice {
                size: INITIAL_SIZE,
                request: request.unwrap(),
                command: command(&shared, 3, Op::RemoteCreate, 2, Value::Null),
                source: 1,
                original: None,
                target: None,
                login: None,
            };
            w.choices.insert(3, choice);
            w.hidden.insert(1, crate::operations::deadline());
            assert!(!w.choices[&3].current(w));
            assert!(w.visible_panes().all(|p| p.view != 1));
            w.hidden.remove(&1);
            let restart = |id| command(&shared, id, Op::Restart, 2, json!({}));
            assert_eq!(w.begin(restart(4)).await.err(), Some("busy"));
            w.choices.clear();
            w.begin(restart(5)).await.unwrap();
            assert_eq!(w.begin(restart(6)).await.err(), Some("busy"));

            // What was looked up for a pane says nothing of the one that stands there by then.
            let own = w.panes[&2].attempt;
            for (id, after, found, code) in [
                (7, Some(own + 100), Err("conflict"), json!(null)),
                (8, Some(own), Err("conflict"), json!("conflict")),
                (9, Some(own + 100), Ok(()), json!(null)),
            ] {
                let c = restart(id);
                let starting = open::Starting {
                    size: INITIAL_SIZE,
                    id,
                    op: c.op,
                    cancel: c.cancel,
                    reference: Value::Null,
                    after,
                    retry: Default::default(),
                };
                w.starting.insert(2, starting);
                let found = match found {
                    Ok(()) => Ok(Found::Shell(w.launch(&json!({})).await.unwrap())),
                    Err(code) => Err(code),
                };
                w.found(2, id, found).await;
                let answer = answer(&shared, id).unwrap();
                assert_ne!(answer["status"], "ok");
                assert_eq!(answer["code"], code, "{answer}");
                assert_eq!(w.panes[&2].attempt, own);
            }
        });
    }

    /// `view` shows a session of a host with remote sessions from now on.
    pub async fn remote(w: &mut Window<'_, Bell>, view: u64) -> Arc<Link> {
        let desktop = w.desktop;
        let saved = json!({"address":"127.0.0.1","user":"u","port":9,"tmux":true});
        let flag = AtomicBool::new(false);
        let card = desktop.catalog.save_with(&saved, None, &flag).await;
        let host = desktop.catalog.resolve(&card.unwrap()).await.unwrap();
        let link = desktop.sessions.first(host.clone()).await.unwrap();
        let (port, catalog) = (desktop.port.clone(), desktop.catalog.clone());
        let login = Login::new(port, host, 90, catalog, Flag::default(), |_, _| {});
        w.panes.get_mut(&view).unwrap().remote = Some((login, link.clone()));
        link
    }

    #[test]
    fn a_pending_tab_uses_its_current_name_and_group_until_the_picker_opens() {
        alone(async |w| {
            for id in 1..=3 {
                open(w, id).await;
            }
            let link = remote(w, 1).await;
            let login = w.panes[&1].remote.as_ref().unwrap().0.clone();
            for p in w.panes.values_mut() {
                p.remote = Some((login.clone(), link.clone()));
                p.stage = Stage::Connecting;
                p.destination = "remote";
                p.rename(&json!({"title":"work"})).unwrap();
            }
            w.labels();
            assert_eq!(w.panes[&2].row.text.title, "work (2)");
            w.panes.get_mut(&2).unwrap().destination = "pending";
            let rename = |w: &mut Window<'_, Bell>, id, name: &str| {
                w.panes
                    .get_mut(&id)
                    .unwrap()
                    .rename(&json!({"title":name}))
                    .unwrap();
                w.labels();
            };
            rename(w, 2, "deploy");
            assert_eq!(w.panes[&2].row.text.title, "deploy");
            rename(w, 2, "");
            let mut edit =
                json!({"user":"u","address":"127.0.0.1","port":9,"tmux":true,"name":"Oak"});
            for k in ["id", "source", "revision"] {
                edit[k] = login.host.card[k].clone();
            }
            w.desktop
                .catalog
                .save(&edit, &AtomicBool::new(false))
                .await
                .unwrap();
            w.panes.get_mut(&2).unwrap().status.changed = true;
            w.labels();
            assert_eq!(w.panes[&2].row.text.title, "Oak");
            rename(w, 2, "work");
            let p = w.panes.get_mut(&2).unwrap();
            p.stage = Stage::Ready;
            p.status.changed = true;
            w.labels();
            assert_eq!(w.panes[&2].last["stage"], "selecting");
            assert_eq!(w.panes[&2].row.text.title, "work");
            open(w, 4).await;
            let p = w.panes.get_mut(&4).unwrap();
            p.remote = Some((login, link));
            p.stage = Stage::Failed;
            rename(w, 4, "work");
            assert_eq!(w.panes[&4].row.text.title, "work (2)");
            remote(w, 4).await;
            rename(w, 4, "work");
            assert_eq!(w.panes[&4].row.text.title, "work");
        });
    }

    #[test]
    fn closing_a_provisional_row_withdraws_its_choice_and_preserves_the_picker() {
        alone(async |w| {
            open(w, 1).await;
            let link = remote(w, 1).await;
            let cmd = command(w.shared, 1, Op::RemoteCreate, 2, Value::Null);
            let request = w
                .desktop
                .sessions
                .issue(
                    92,
                    link.clone(),
                    Operation::Create("work".into()),
                    true,
                    cmd.cancel.clone(),
                )
                .await
                .unwrap();
            w.change(
                crate::layout::Change::Open {
                    view: 2,
                    after: Some(1),
                },
                &Value::Null,
            )
            .unwrap();
            w.high = 2;
            w.choices.insert(
                1,
                Choice {
                    size: INITIAL_SIZE,
                    request,
                    command: cmd,
                    source: 1,
                    original: None,
                    target: None,
                    login: None,
                },
            );
            w.arrange();
            assert!(w.choices[&1].current(w));
            w.close_tab(command(w.shared, 2, Op::Close, 2, json!({})))
                .await
                .unwrap();
            w.cancel_choices(false).await;
            w.arrange();
            assert_eq!(answer(w.shared, 1).unwrap()["status"], "cancelled");
            assert_eq!(w.workspace.revision(), 3);
            assert_eq!(w.layout.selected, Some(1));
            assert!(w.choices.is_empty() && link.pending());
            w.retire_picker(1, &link).await;
            w.assert_members();
            assert!(w.workspace.tabs().is_empty());
        });
    }

    #[test]
    fn a_row_shows_what_its_own_pane_does() {
        use moke_domain::{
            SessionTmuxPresence, TmuxBinding, TmuxSessionRef, TmuxSnapshot, TmuxWireClientId,
            TmuxWireKind, TmuxWireObservation, TmuxWireOwner, TmuxWirePane, TmuxWireServer,
            TmuxWireSession,
            tmux_machine::{TmuxPaneSample, TmuxPhase},
        };
        fn object() -> TmuxSessionRef {
            TmuxSessionRef {
                server: TmuxWireServer {
                    pid: 40,
                    started: 10,
                    socket_path: "/tmp/server".into(),
                    boot_id: "00000000-0000-0000-0000-000000000001".into(),
                    started_ticks: 17,
                    socket_device: 3,
                    socket_inode: 4,
                },
                id: "$2".into(),
                name: "same".into(),
                created: 28,
            }
        }
        fn binding(link: &Link, session: TmuxSessionRef) -> TmuxBinding {
            TmuxBinding {
                scope: link.scope.clone(),
                owner: TmuxWireOwner {
                    nonce: "0".repeat(32),
                    pid: 8,
                    uid: 1,
                    started_ticks: 2,
                    tty: "/dev/pts/0".into(),
                },
                client: TmuxWireClientId {
                    pid: 9,
                    created: 7,
                    tty: "/dev/pts/0".into(),
                },
                session,
            }
        }

        /// The link shows `target`, whose pane has a title and a directory. That was read with another
        /// list if it is `late`.
        fn attached(
            sessions: &Arc<crate::remote::sessions::Sessions>,
            link: &Link,
            target: TmuxSessionRef,
            late: bool,
        ) {
            let mut v = (*link.state().unwrap()).clone();
            v.phase = TmuxPhase::Ready;
            v.presence = SessionTmuxPresence::Shell;
            v.snapshot = Some(TmuxSnapshot {
                scope: link.scope.clone(),
                generation: 4,
                verified: true,
                observation: TmuxWireObservation {
                    kind: TmuxWireKind::Ready,
                    server: Some(target.server.clone()),
                    sessions: vec![TmuxWireSession {
                        id: target.id.clone(),
                        created: target.created,
                        name: target.name.clone(),
                        clients: 1,
                        windows: 1,
                        doing: None,
                    }],
                    clients: vec![],
                    owner: None,
                    peer_boot_id: Some(target.server.boot_id.clone()),
                    default_socket_path: None,
                    error: None,
                    term: None,
                },
            });

            let binding = binding(link, target);
            v.pane = Some(TmuxPaneSample {
                binding: binding.clone(),
                generation: 4 - i64::from(late),
                pane: TmuxWirePane {
                    id: "%1".into(),
                    title: "Index tests".into(),
                    path: Some("/srv/api".into()),
                    command: None,
                    in_mode: false,
                    window_panes: 1,
                    wants_mouse: None,
                    full_screen: None,
                },
            });
            let session = binding.session.clone();
            v.presence = SessionTmuxPresence::Attached { binding };
            sessions.deliver(moke_kernel::tmux::TmuxDelivery {
                sequence: 4,
                views: vec![v],
                samples: vec![4],
                tasks: vec![],
                resources: vec![],
            });
            // A newer observation can replace the sample before reuse.
            // The caller retries until the row shows this pane.
            if let Err(code) = link.reuse(&session) {
                assert_eq!(code, "stale");
            }
        }
        alone(async |w| {
            open(w, 1).await;
            let link = remote(w, 1).await;
            for (late, title, idle) in [
                (false, "same · Index tests", "/srv/api"),
                (true, "same", "u@127.0.0.1"),
            ] {
                // What is really known of the host may arrive in between.
                let shown = async {
                    loop {
                        if link.state().is_some() {
                            attached(&w.desktop.sessions, &link, object(), late);
                            w.sync_remote().await;
                            w.labels();
                            let text = &w.panes[&1].row.text;
                            if (text.title.as_str(), text.idle.as_str()) == (title, idle) {
                                break;
                            }
                        }
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                };
                let shown = tokio::time::timeout(Duration::from_secs(10), shown).await;
                assert!(shown.is_ok(), "{title}: {}", w.panes[&1].row.text.title);
            }
        });
    }

    #[test]
    fn a_name_that_was_not_sent_is_said_to_be_so() {
        alone(async |w| {
            open(w, 1).await;
            remote(w, 1).await;
            let shared = w.shared.clone();
            let attempt = w.panes[&1].attempt;
            let args = json!({"attempt":attempt,"generation":1,"name":"logs","token":"gone"});
            for (id, op, told) in [
                (1, Op::RemoteRename, json!(true)),
                (2, Op::RemoteCreate, json!(true)),
                (3, Op::RemoteSelect, Value::Null),
            ] {
                let mut args = args.clone();
                args["sourceView"] = 1.into();
                w.handle(Work::Command(command(&shared, id, op, 1, args)))
                    .await;
                let answer = answer(&shared, id).unwrap();
                assert_eq!(answer["status"], "error");
                assert_eq!(answer["notApplied"], told, "{answer}");
            }
            // The server says so only of a name that it left alone. Anything else may have been done.
            for (id, code, told) in [
                (4, "exists", json!(true)),
                (5, "unknown", Value::Null),
            ] {
                shared.events.accept(id).unwrap();
                shared.events.complete(id, Err(code));
                let answer = answer(&shared, id).unwrap();
                assert_eq!(answer["notApplied"], told, "{answer}");
            }
        });
    }

    #[test]
    fn an_answer_to_a_server_is_typed_where_its_question_stands() {
        alone(async |w| {
            open(w, 1).await;
            let pane = &w.panes[&1];
            let text = |s: &str| Some(InputText::new(s.to_owned()));
            let lines = "for i in {1..90}; do echo line; done";
            pane.write(0, None, text(lines)).await.unwrap();
            let enter = VtInput::Physical {
                key: "ENTER".into(),
                modifiers: 0,
            };
            pane.write(0, Some(enter), None).await.unwrap();
            let scrolled = async {
                loop {
                    let up = pane.session.turn(|d| {
                        let t = d.terminal();
                        let basis = t.cursor_anchor().unwrap().basis;
                        let history = t.history().unwrap();
                        let generation = basis.history_generation;
                        let place = crate::pointer::place(0, history, basis.shift, generation, 9);
                        t.read_from(place).unwrap();
                        history > 40 && t.reading().is_some()
                    });
                    if up.await.unwrap() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            };
            tokio::time::timeout(Duration::from_secs(10), scrolled)
                .await
                .unwrap();
            // Nobody asks here, so the answer itself is refused.
            assert_eq!(pane.write(1, None, text("secret")).await, Err("stale"));
            let reading = pane.session.turn(|d| d.terminal().reading().is_some());
            assert!(!reading.await.unwrap());
        });
    }
}
