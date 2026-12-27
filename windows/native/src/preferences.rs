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
pub fn start() -> (mpsc::UnboundedSender<Job>, mpsc::UnboundedReceiver<Reply>) {
    let (tx, mut rx) = mpsc::unbounded_channel::<Job>();
    let (out, answers) = mpsc::unbounded_channel();
    // File access, user profile lookup and discovery may wait on the network.
    // The service owns no UI references or wake handles.
    std::thread::Builder::new()
        .name("preferences".into())
        .spawn(move || {
            let mut state = Service::default();
            while let Some(job) = rx.blocking_recv() {
                if out.is_closed() {
                    break;
                }
                if job.op == Op::Set {
                    timing::mark("settings.begin");
                }
                let answer = if job.cancel.load(Ordering::Acquire) {
                    Err("cancelled")
                } else {
                    state.answer(&job)
                };
                if job.op == Op::Set {
                    timing::mark("settings.end");
                }
                let reply = Reply {
                    id: job.id,
                    view: job.view,
                    op: job.op,
                    answer,
                    warnings: std::mem::take(&mut state.warnings),
                };
                if out.send(reply).is_err() {
                    break;
                }
            }
        })
        .expect("preferences");
    (tx, answers)
}

fn test_home() -> Option<PathBuf> {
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
        "sidebarWidth" => matches!(v.as_u64(), Some(200..=360)),
        "collapsed" | "transparent" | "newTabAtHome" | "confirmClose" | "copyOnSelect"
        | "rightClickPaste" => v.is_boolean(),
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
    let mut data = json!({"theme":"system","transparent":true,"font":21,"rightClickPaste":false,"copyOnSelect":false,"defaultShell":default,"newTabAtHome":s.terminal.new_tab_at_home,"confirmClose":s.terminal.confirm_close,"sidebarWidth":248,"collapsed":false,"window":null});
    for key in [
        "theme",
        "transparent",
        "font",
        "rightClickPaste",
        "copyOnSelect",
        "sidebarWidth",
        "collapsed",
        "window",
    ] {
        let fields = if matches!(key, "copyOnSelect" | "rightClickPaste") {
            &s.terminal.extra
        } else {
            &s.appearance
        };
        if let Some(value) = fields.get(key)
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
                        "copyOnSelect" | "rightClickPaste" => {
                            settings.terminal.extra.insert(k.clone(), v.clone());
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
            || j.op == Op::Restart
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
            let saved = writer.load().unwrap().settings;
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
