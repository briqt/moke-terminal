// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_desktop::{
    local_shell::{Catalog, Shell, ShellId, Start, Target},
    windows::{
        self, Launch,
        storage::{DirectoryAccess, Loaded, Settings, Storage},
    },
};
use serde_json::{Value, json};
use session::Result;
use std::path::PathBuf;

pub struct Job {
    pub id: u64,
    pub view: u64,
    pub op: Op,
    pub args: Value,
    pub cancel: Arc<AtomicBool>,
}
pub struct Prepared {
    pub launch: Launch,
    pub item: Value,
    pub missing: Option<String>,
    pub home: String,
}
pub enum Answer {
    Data(Value),
    Start(Box<Prepared>),
}
pub struct Reply {
    pub id: u64,
    pub view: u64,
    pub op: Op,
    pub answer: Result<Answer>,
    pub warnings: Vec<&'static str>,
}
// File access, profile lookup and discovery may wait on a network drive.
// The queue is owned independently of the service. No UI pointers or event
// handles cross into either of the detached workers.
#[derive(Default)]
struct Pending {
    queue: std::collections::VecDeque<Job>,
    active: Option<Op>,
}
pub struct Jobs {
    pending: Arc<Mutex<Pending>>,
    wake: mpsc::UnboundedSender<()>,
    out: mpsc::UnboundedSender<Reply>,
}
impl Jobs {
    pub fn send(&self, job: Job) -> Result<()> {
        let mut p = self.pending.lock().unwrap();
        self.wake.send(()).map_err(|_| "closed")?;
        p.queue.push_back(job);
        Ok(())
    }

    /// Retire discovery and preparation first. A write already inside the
    /// service keeps its single writer. Otherwise transfer unclaimed writes
    /// to a separate writer, in order and exactly once.
    pub fn prioritize_writes(&self) {
        let mut p = self.pending.lock().unwrap();
        p.queue.retain(|j| j.op.is_preference_write());
        if p.active.is_some_and(Op::is_preference_write) || p.queue.is_empty() {
            return;
        }
        let jobs = std::mem::take(&mut p.queue);
        let out = self.out.clone();
        drop(p);
        let _ = std::thread::Builder::new()
            .name("save".into())
            .spawn(move || {
                let mut service = Service::default();
                for job in jobs {
                    let reply = execute(&mut service, &job).unwrap_or_else(|_| panicked(&job));
                    if out.send(reply).is_err() {
                        break;
                    }
                }
            });
    }
}
fn panicked(j: &Job) -> Reply {
    Reply {
        id: j.id,
        op: j.op,
        view: j.view,
        answer: Err("panic"),
        warnings: vec![],
    }
}
fn execute(service: &mut Service, job: &Job) -> std::thread::Result<Reply> {
    catch_unwind(AssertUnwindSafe(|| {
        #[cfg(test)]
        match job.args["fixture"].as_str() {
            Some("panic") => panic!("test preference failure"),
            Some("slow") => {
                std::thread::sleep(std::time::Duration::from_secs(2));
                return Reply {
                    id: job.id,
                    op: job.op,
                    view: job.view,
                    answer: Err("closed"),
                    warnings: vec![],
                };
            }
            _ => {}
        }
        if job.op == Op::Set {
            timing::mark("settings.begin");
        }
        let answer = if job.cancel.load(Ordering::Acquire) {
            Err("cancelled")
        } else {
            service.answer(job)
        };
        if job.op == Op::Set {
            timing::mark("settings.end");
        }
        Reply {
            id: job.id,
            op: job.op,
            view: job.view,
            answer,
            warnings: std::mem::take(&mut service.warnings),
        }
    }))
}
pub fn start() -> (Jobs, mpsc::UnboundedReceiver<Reply>) {
    let (wake, mut rx) = mpsc::unbounded_channel();
    let (out, answers) = mpsc::unbounded_channel();
    let pending = Arc::new(Mutex::new(Pending::default()));
    let jobs = Jobs {
        pending: pending.clone(),
        wake,
        out: out.clone(),
    };
    std::thread::Builder::new()
        .name("preferences".into())
        .spawn(move || {
            let mut service = Service::default();
            while rx.blocking_recv().is_some() {
                if out.is_closed() {
                    break;
                }
                let job = {
                    let mut p = pending.lock().unwrap();
                    let Some(job) = p.queue.pop_front() else {
                        continue;
                    };
                    p.active = Some(job.op);
                    job
                };
                let result = execute(&mut service, &job);
                let mut p = pending.lock().unwrap();
                p.active = None;
                match result {
                    Ok(reply) => {
                        if out.send(reply).is_err() {
                            break;
                        }
                    }
                    Err(_) => {
                        // None of the entries accepted before this boundary
                        // may remain dependent on the damaged service state.
                        let _ = out.send(panicked(&job));
                        for other in p.queue.drain(..) {
                            let _ = out.send(panicked(&other));
                        }
                        service = Service {
                            chinese: service.chinese,
                            ..Default::default()
                        };
                    }
                }
            }
        })
        .expect("preferences");
    (jobs, answers)
}
pub(crate) fn test_home() -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    {
        std::env::var_os("MOKE_TEST_HOME").map(PathBuf::from)
    }
    #[cfg(not(debug_assertions))]
    {
        None
    }
}
#[derive(Default)]
struct Service {
    storage: Option<Storage>,
    settings: Settings,
    catalog: Option<Catalog>,
    chinese: bool,
    warnings: Vec<&'static str>,
}
fn kind(id: &ShellId) -> &'static str {
    match id {
        ShellId::PowerShell => "powerShell",
        ShellId::WindowsPowerShell => "windowsPowerShell",
        ShellId::Preview | ShellId::OtherPowerShell(_) => "preview",
        ShellId::Cmd => "cmd",
        ShellId::GitBash => "gitBash",
        ShellId::Wsl { .. } => "wsl",
        ShellId::Nu => "nu",
        ShellId::Msys2 => "msys2",
        ShellId::Cygwin => "cygwin",
        _ => "manual",
    }
}
fn identity(id: &ShellId) -> String {
    match id {
        ShellId::Wsl { name, .. } => format!("wsl:{name}"),
        ShellId::Manual(key) => format!("manual:{key}"),
        ShellId::OtherPowerShell(key) => format!("preview:{key}"),
        _ => kind(id).into(),
    }
}
fn name(id: &ShellId, zh: bool) -> &str {
    match id {
        ShellId::PowerShell => "PowerShell",
        ShellId::WindowsPowerShell => "Windows PowerShell",
        ShellId::Preview | ShellId::OtherPowerShell(_) if zh => "PowerShell 预览版",
        ShellId::Preview | ShellId::OtherPowerShell(_) => "PowerShell Preview",
        ShellId::Cmd if zh => "命令提示符",
        ShellId::Cmd => "Command Prompt",
        ShellId::GitBash => "Git Bash",
        ShellId::Nu => "Nushell",
        ShellId::Msys2 => "MSYS2",
        ShellId::Cygwin => "Cygwin",
        _ => id.intrinsic_name().unwrap_or("Shell"),
    }
}
pub fn missing_item(key: &str) -> Value {
    let kind = key.split(':').next().unwrap_or(key);
    let label = match kind {
        "powerShell" => "PowerShell",
        "windowsPowerShell" => "Windows PowerShell",
        "preview" => "PowerShell Preview",
        "nu" => "Nushell",
        "cmd" => "Command Prompt",
        "msys2" => "MSYS2",
        "gitBash" => "Git Bash",
        "cygwin" => "Cygwin",
        _ => key.split_once(':').map_or(key, |(_, v)| v),
    };
    json!({"id":key,"kind":kind,"name":label,"clean":matches!(kind,"powerShell"|"windowsPowerShell"|"preview"|"gitBash"|"cygwin"),"icon":moke_desktop::local_shell::CONSOLE_ICON})
}
fn item(shell: &Shell, zh: bool) -> Value {
    json!({"id":identity(&shell.id),"kind":kind(&shell.id),"name":shell.name.as_deref().unwrap_or_else(||name(&shell.id,zh)),
           "icon":shell.icon,"clean":shell.supports_clean_start()})
}

fn valid(key: &str, v: &Value) -> bool {
    match key {
        "font" => matches!(v.as_u64(), Some(0 | 12..=72)),
        "terminalOpacity" => matches!(v.as_u64(), Some(10..=100)),
        "terminalTransparent" => v.is_boolean(),
        "sidebarWidth" => matches!(v.as_u64(), Some(200..=360)),
        "collapsed" | "transparent" | "newTabAtHome" | "confirmClose" | "copyOnSelect"
        | "rightClickPaste" | "tmuxScroll" | "restoreWindow" => v.is_boolean(),
        "window" => {
            v.is_null()
                || (["x", "y", "width", "height"]
                    .iter()
                    .all(|k| v[*k].as_i64().is_some_and(|n| i32::try_from(n).is_ok()))
                    && v["maximized"].is_boolean()
                    && v["width"].as_i64() > Some(0)
                    && v["height"].as_i64() > Some(0))
        }
        "theme" => matches!(v.as_str(), Some("system" | "dark" | "light")),
        "defaultShell" => v.is_null() || v.is_string(),
        _ => false,
    }
}
fn read(s: &Settings) -> Value {
    let default = if let Target::Local(id) = &s.shells.default {
        Some(identity(id))
    } else {
        None
    };
    let mut data = json!({"theme":"system","transparent":true,"font":21,"rightClickPaste":false,"copyOnSelect":false,"tmuxScroll":true,"defaultShell":default,"newTabAtHome":s.terminal.new_tab_at_home,"confirmClose":s.terminal.confirm_close,"sidebarWidth":248,"collapsed":false,"window":null});
    data["restoreWindow"] = true.into();
    data["drawingSurface"] = cfg!(debug_assertions).into();
    data["terminalTransparent"] = false.into();
    data["terminalOpacity"] = 30.into();
    for key in [
        "terminalTransparent",
        "terminalOpacity",
        "theme",
        "transparent",
        "font",
        "rightClickPaste",
        "copyOnSelect",
        "tmuxScroll",
        "restoreWindow",
        "sidebarWidth",
        "collapsed",
        "window",
    ] {
        let fields = if matches!(
            key,
            "copyOnSelect" | "rightClickPaste" | "tmuxScroll" | "restoreWindow"
        ) {
            &s.terminal.extra
        } else {
            &s.appearance
        };
        let stored = if key == "window" {
            match windows::storage::elevated() {
                Ok(true) => "adminWindow",
                Ok(false) => key,
                Err(_) => continue,
            }
        } else {
            key
        };
        if let Some(value) = fields.get(stored)
            && valid(key, value)
        {
            data[key] = value.clone();
        }
    }
    if data["font"] == 0 {
        data["font"] = 21.into();
    }
    data
}
impl Service {
    fn install(&mut self, loaded: Loaded) {
        if loaded.unsupported_root() {
            self.warnings.push("read");
        }
        match loaded.access {
            DirectoryAccess::Private => (),
            DirectoryAccess::TooBroad => self.warnings.push("tooBroad"),
            DirectoryAccess::Unverified => self.warnings.push("unverified"),
        }
        if loaded.recovered.is_some() {
            self.warnings.push("recovered")
        }
        self.settings = loaded.settings;
    }
    fn load(&mut self) {
        if self.storage.is_none() {
            let store = match test_home() {
                Some(home) => Storage::open_profile(&home),
                None => Storage::open(),
            };
            self.storage = store.ok();
        }
        match self.storage.as_ref().and_then(|s| s.load().ok()) {
            Some(l) => self.install(l),
            None => self.warnings.push("read"),
        }
    }
    fn refresh(&mut self) -> Result<()> {
        if let Some(store) = &self.storage {
            if let Ok((loaded, cat)) = store.refresh_shells() {
                self.install(loaded);
                self.catalog = Some(cat);
                return Ok(());
            }
            self.warnings.push("write");
        }
        let prefs = &mut self.settings.shells;
        self.catalog = Some(windows::probe(prefs).map_err(|_| "start")?.merge(prefs));
        Ok(())
    }
    fn change(&mut self, patch: &Value) -> Result<()> {
        let patch = patch.as_object().ok_or("invalid")?;
        if !patch.iter().all(|(k, v)| valid(k, v)) {
            return Err("invalid");
        }
        let target = if let Some(key) = patch.get("defaultShell").and_then(Value::as_str) {
            if self.catalog.is_none() {
                self.refresh()?;
            }
            let found = self
                .catalog
                .as_ref()
                .unwrap()
                .shells
                .iter()
                .find(|s| identity(&s.id) == key && s.program.is_some())
                .ok_or("missing")?;
            Target::Local(found.id.clone())
        } else {
            Target::Auto
        };
        let admin_window =
            patch.contains_key("window") && windows::storage::elevated().map_err(|_| "write")?;
        let result = self
            .storage
            .as_ref()
            .ok_or("write")?
            .update(|settings| {
                for (k, v) in patch {
                    match k.as_str() {
                        "newTabAtHome" => settings.terminal.new_tab_at_home = v == true,
                        "confirmClose" => settings.terminal.confirm_close = v == true,
                        "defaultShell" => settings.shells.default = target.clone(),
                        "copyOnSelect" | "rightClickPaste" | "tmuxScroll" | "restoreWindow" => {
                            settings.terminal.extra.insert(k.clone(), v.clone());
                        }
                        "window" if admin_window => {
                            settings.appearance.insert("adminWindow".into(), v.clone());
                        }
                        _ => {
                            settings.appearance.insert(k.clone(), v.clone());
                        }
                    }
                }
            })
            .map_err(|_| "write")?;
        self.install(result);
        Ok(())
    }
    fn answer(&mut self, j: &Job) -> Result<Answer> {
        let args = &j.args;
        if self.storage.is_none() || j.op == Op::Settings {
            self.load()
        }
        if matches!(j.op, Op::CrashNotice | Op::Crashes | Op::DeleteCrash) {
            let store = self.storage.as_ref().ok_or("read")?;
            return super::diagnostics::command(store, j.op, args).map(Answer::Data);
        }
        if j.op == Op::Settings {
            if let Some(language) = args["language"].as_str() {
                self.chinese = language == "zh"
            }
            return Ok(Answer::Data(read(&self.settings)));
        }
        if j.op == Op::Set {
            if let Err(e) = self.change(&args["patch"]) {
                if e == "write" {
                    self.warnings.push("write")
                }
                return Err(e);
            }
            return Ok(Answer::Data(read(&self.settings)));
        }
        // Re-resolve a removed default even if the menu has not been
        // opened since it was uninstalled. An access error is not absence.
        let missing_default = j.op == Op::Open
            && args["shell"].is_null()
            && self.catalog.as_ref().is_some_and(|cat| {
                let id = match &self.settings.shells.default {
                    Target::Auto => cat.automatic.as_ref(),
                    Target::Local(id) => Some(id),
                    _ => None,
                };
                id.is_some_and(|id| {
                    cat.available(id)
                        .and_then(|s| s.program.as_ref())
                        .is_none_or(|p| matches!(p.try_exists(), Ok(false)))
                })
            });
        if self.catalog.is_none()
            || missing_default
            || args["refresh"] == true
            || (j.op == Op::Restart && args["restored"] != true)
        {
            self.refresh()?;
        }
        let cat = self.catalog.as_ref().unwrap();
        let default = &self.settings.shells.default;
        let selection = cat.select(default, None, |_| false);
        if j.op == Op::Shells {
            let resolved = selection.map(|s| s.target).unwrap_or_default();
            let items = cat
                .menu(&resolved, &[])
                .iter()
                .filter_map(|t| {
                    if let Target::Local(id) = t {
                        cat.available(id)
                    } else {
                        None
                    }
                })
                .map(|s| item(s, self.chinese))
                .collect::<Vec<_>>();
            let selected = if let Target::Local(id) = resolved {
                Some(identity(&id))
            } else {
                None
            };
            return Ok(Answer::Data(
                json!({"items":items,"automatic":cat.automatic.as_ref().map(identity),"default":selected}),
            ));
        }
        let mut missing = None;
        let shell = if let Some(key) = args["shell"].as_str() {
            cat.shells
                .iter()
                .find(|s| identity(&s.id) == key && s.program.is_some())
                .or_else(|| {
                    if args["restored"] != true {
                        return None;
                    }
                    missing = Some(missing_item(key)["name"].as_str()?.to_owned());
                    cat.available(cat.automatic.as_ref()?)
                })
        } else {
            let selection = selection.ok_or("missing")?;
            if let Some(Target::Local(id)) = selection.missing {
                missing = Some(
                    cat.shells
                        .iter()
                        .find(|s| s.id == id)
                        .and_then(|s| s.name.clone())
                        .unwrap_or_else(|| name(&id, self.chinese).into()),
                );
            }
            let Target::Local(id) = selection.target else {
                return Err("missing");
            };
            cat.available(&id)
        }
        .ok_or("missing")?;
        let clean = args["clean"] == true;
        let item = item(shell, self.chinese);
        let start = if let Some(path) = args["directory"].as_str() {
            Start::External(path)
        } else {
            Start::Tab {
                at_home: self.settings.terminal.new_tab_at_home,
                current: args["current"].as_str(),
            }
        };
        let mut launch = windows::prepare(
            shell,
            start,
            clean,
            env!("CARGO_PKG_VERSION").into(),
            item["name"].as_str().unwrap().into(),
        )
        .map_err(|_| "start")?;
        let home = if let Some(base) = test_home() {
            if !base.is_absolute() || !base.is_dir() {
                return Err("start");
            }
            let program = &mut launch.options.program;
            if !program
                .directory
                .as_ref()
                .is_some_and(|p| p.starts_with(&base))
            {
                program.directory = Some(base.clone());
            }
            match shell.id {
                ShellId::PowerShell
                | ShellId::WindowsPowerShell
                | ShellId::Preview
                | ShellId::OtherPowerShell(_)
                    if !clean =>
                {
                    program.args.insert(0, "-NoProfile".into())
                }
                ShellId::Cmd => program.args.insert(0, "/d".into()),
                _ => (),
            }
            for key in [
                "USERPROFILE",
                "APPDATA",
                "LOCALAPPDATA",
                "TEMP",
                "TMP",
                "HOME",
            ] {
                program
                    .environment
                    .push((key.into(), base.clone().into_os_string()));
            }
            base
        } else {
            windows::profile().unwrap_or_default()
        };
        Ok(Answer::Start(Box::new(Prepared {
            launch,
            item,
            missing,
            home: home.to_string_lossy().into(),
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panic_fails_inflight_and_queued_requests_then_service_recovers() {
        let (jobs, mut answers) = start();
        let job = |id, op, fixture| Job {
            id,
            op,
            view: 0,
            args: json!({"fixture":fixture}),
            cancel: Default::default(),
        };
        // Enqueue as one batch so the fault cannot happen before the tail.
        {
            let mut p = jobs.pending.lock().unwrap();
            for (i, op) in [Op::Settings, Op::Shells, Op::Open, Op::Restart, Op::Set]
                .into_iter()
                .enumerate()
            {
                p.queue
                    .push_back(job(i as u64 + 1, op, if i == 0 { "panic" } else { "" }));
                jobs.wake.send(()).unwrap();
            }
        }
        let kernel = crate::control::Desktop::new();
        kernel.handle().block_on(async {
            let test = async {
                for id in 1..=5 {
                    let reply = answers.recv().await.unwrap();
                    assert_eq!(reply.id, id);
                    assert!(matches!(reply.answer, Err("panic")));
                }
                let next = job(6, Op::Settings, "");
                next.cancel.store(true, Ordering::Release);
                jobs.send(next).unwrap();
                let reply = answers.recv().await.unwrap();
                assert_eq!(reply.id, 6);
                assert!(matches!(reply.answer, Err("cancelled")));
            };
            tokio::time::timeout(std::time::Duration::from_secs(5), test)
                .await
                .unwrap();
        });
    }
    #[test]
    fn unsupported_settings_root_is_reported_and_preserved() {
        let root = std::env::temp_dir().join(format!("moke-root-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        {
            let mut service = Service {
                storage: Some(Storage::open_profile(&root).unwrap()),
                ..Default::default()
            };
            for raw in ["[]", "null", "42"] {
                let path = root.join(".moke").join("settings.json");
                std::fs::write(&path, raw).unwrap();
                service.warnings.clear();
                service.load();
                assert!(service.warnings.contains(&"read"));
                assert_eq!(service.change(&json!({"font":30})), Err("write"));
                assert_eq!(std::fs::read_to_string(path).unwrap(), raw);
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn patch_keeps_concurrent_edits_and_validates_each_field() {
        let root = std::env::temp_dir().join(format!("moke-settings-patch-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        {
            let mut service = Service {
                storage: Some(Storage::open_profile(&root).unwrap()),
                ..Default::default()
            };
            service.load();
            let writer = Storage::open_profile(&root).unwrap();
            let _ = writer
                .update(|s| {
                    s.appearance.insert("future".into(), json!(22));
                    s.terminal.confirm_close = false;
                })
                .unwrap();
            service
                .change(
                    &json!({"font":37,"sidebarWidth":300,"theme":"dark","rightClickPaste":true}),
                )
                .unwrap();
            assert_eq!(
                service.change(&json!({"font":90,"theme":"light"})),
                Err("invalid")
            );
            service
                .change(&json!({"terminalTransparent":true,"terminalOpacity":30}))
                .unwrap();
            assert_eq!(
                service.change(&json!({"terminalOpacity":101})),
                Err("invalid")
            );
            let saved = writer.load().unwrap().settings;
            assert_eq!(read(&saved)["terminalTransparent"], true);
            assert_eq!(read(&saved)["terminalOpacity"], 30);
            assert_eq!(saved.appearance["future"], 22);
            assert_eq!(read(&saved)["theme"], "dark");
            assert_eq!(read(&saved)["font"], 37);
            assert_eq!(read(&saved)["confirmClose"], false);
            assert_eq!(read(&saved)["rightClickPaste"], true);
            assert_eq!(read(&saved)["sidebarWidth"], 300);
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(all(test, debug_assertions))]
#[test]
#[ignore = "requires an isolated MOKE_TEST_HOME"]
fn shutdown_write_bypasses_active_discovery_and_following_launch() {
    use std::time::{Duration, Instant};
    let home = test_home().unwrap();
    let (jobs, mut answers) = start();
    let send = |id, op, args| {
        jobs.send(Job {
            id,
            op,
            view: 0,
            args,
            cancel: Default::default(),
        })
        .unwrap()
    };
    send(1, Op::Shells, json!({"fixture":"slow"}));
    let start = Instant::now();
    while jobs.pending.lock().unwrap().active != Some(Op::Shells) {
        assert!(start.elapsed() < Duration::from_secs(2));
        std::thread::yield_now();
    }
    send(2, Op::Open, json!({"fixture":"slow"}));
    send(3, Op::Set, json!({"patch":{"font":27}}));
    send(4, Op::Set, json!({"patch":{"font":29,"sidebarWidth":313}}));
    jobs.prioritize_writes();
    let kernel = crate::control::Desktop::new();
    kernel.handle().block_on(async {
        let deadline = tokio::time::Instant::now() + Duration::from_millis(750);
        for id in 3..=4 {
            let reply = tokio::time::timeout_at(deadline, answers.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(reply.id, id);
            assert!(reply.answer.is_ok());
        }
    });
    let saved = Storage::open_profile(&home).unwrap().load().unwrap();
    assert_eq!(read(&saved.settings)["font"], 29);
    assert_eq!(read(&saved.settings)["sidebarWidth"], 313);
    println!("two patches saved in {:?}", start.elapsed());
}
