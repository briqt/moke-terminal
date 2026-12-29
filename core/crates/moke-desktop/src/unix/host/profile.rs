// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::{
    local_shell::{self, Start},
    preferences::{default_id, identity, read},
    unix::{
        crash::{Build, Journal},
        discover,
        preferences::Preferences,
    },
};

/// Each path names a private leaf under a platform-provided parent.
/// Only the process owner supplies build information to install capture.
pub struct Profile {
    pub settings: PathBuf,
    pub crashes: PathBuf,
    pub build: Option<Build>,
}

pub(super) struct Options {
    pub(super) prefs: Option<Preferences>,
    journal: Option<Journal>,
    pub data: Value,
}

#[cfg(target_os = "macos")]
pub(super) const TEST_SHELL: &str = "/bin/zsh";
#[cfg(target_os = "linux")]
pub(super) const TEST_SHELL: &str = "/bin/bash";

fn shells(isolated: bool, store: Option<&Preferences>) -> Result<local_shell::Catalog> {
    let mut prefs = Default::default();
    if isolated {
        let candidates = local_shell::unix_candidates([(TEST_SHELL.to_owned(), 0)], []);
        return Ok(local_shell::merge(&mut prefs, candidates, |_| None));
    }
    if let Some(store) = store {
        prefs = store.shell_preferences().unwrap_or_default();
    }
    discover(&mut prefs).map_err(|_| "shell")
}

impl Options {
    pub fn open(profile: Option<Profile>) -> Self {
        let journal = profile.as_ref().and_then(|p| {
            let journal = Journal::open_directory(&p.crashes).ok()?;
            if let Some(build) = p.build {
                // Failure to install capture must not hide earlier reports.
                let _ = journal.install(build);
            }
            Some(journal)
        });
        let prefs = profile.and_then(|p| Preferences::open_directory(&p.settings).ok());
        let data = prefs
            .as_ref()
            .and_then(|p| p.settings().ok())
            .unwrap_or_else(|| read(&Default::default()));
        Self {
            prefs,
            journal,
            data,
        }
    }

    pub fn command(&mut self, c: &Command, isolated: bool) -> Result<Value> {
        let prefs = || self.prefs.as_ref().ok_or("read");
        let journal = || self.journal.as_ref().ok_or("read");
        let data = match c.op {
            Op::Settings => prefs()?.settings()?,
            Op::Set => {
                let patch = &c.args["patch"];
                let catalog = patch["defaultShell"]
                    .is_string()
                    .then(|| shells(isolated, self.prefs.as_ref()))
                    .transpose()?;
                prefs()?.set(patch, catalog.as_ref())?
            }
            Op::Shells => {
                let catalog = shells(isolated, self.prefs.as_ref())?;
                let selected = self
                    .prefs
                    .as_ref()
                    .and_then(|p| p.shell_preferences().ok())
                    .unwrap_or_default()
                    .default;
                let menu = catalog.menu(&selected, &[]);
                let items:Vec<_>=catalog.shells.iter().filter(|s|s.program.is_some()).map(|s|
                    json!({"id":identity(&s.id),"name":s.name.as_deref().or_else(||s.id.intrinsic_name()),"hidden":s.hidden})
                ).collect();
                let ids: Vec<_> = menu
                    .iter()
                    .filter_map(|t| match t {
                        local_shell::Target::Local(id) => Some(identity(id)),
                        _ => None,
                    })
                    .collect();
                let default = match selected {
                    local_shell::Target::Local(id) => Some(identity(&id)),
                    local_shell::Target::Auto => catalog.automatic.as_ref().map(identity),
                    _ => None,
                };
                return Ok(
                    json!({"automatic":catalog.automatic.as_ref().map(identity),"default":default,"menu":ids,"items":items}),
                );
            }
            Op::Crashes => return journal()?.crashes(),
            Op::CrashNotice => return journal()?.crash_notice(),
            Op::DeleteCrash => {
                return journal()?.delete_crash(c.args["reportId"].as_str().ok_or("invalid")?);
            }
            _ => return Err("unsupported"),
        };
        self.data = data.clone();
        Ok(data)
    }
}

impl<W> Window<'_, W> {
    pub(super) fn colors(&self) -> (crate::colors::Palette, bool) {
        crate::preferences::terminal_colors(&self.options.data, self.dark, self.system_high)
    }

    pub(super) async fn recolor(&mut self, previous: (crate::colors::Palette, bool)) {
        let next = self.colors();
        if previous == next {
            return;
        }
        for pane in self.panes.values_mut() {
            if previous.0 != next.0 && !pane.stage.terminal() {
                let colors = Box::new(next.0.table());
                let _ = pane
                    .session
                    .turn(move |d| d.control(moke_vt::engine::Mutation::Palette(colors)))
                    .await;
            }
            // A contrast-only change is a display operation. Preserve the
            // program's own palette, selection, size and scroll position.
            pane.dirty = true;
        }
    }

    pub(super) async fn launch(&self, args: &Value) -> Result<Launch> {
        let version = env!("CARGO_PKG_VERSION");
        let data = &self.options.data;
        let at_home = data["newTabAtHome"] == true;
        let source = args["after"]
            .as_u64()
            .and_then(|id| self.panes.get(&id))
            .filter(|p| {
                !at_home
                    && p.stage == Stage::Ready
                    && p.remote.is_none()
                    && args.get("sourceAttempt").is_none_or(|a| *a == p.attempt)
            });
        let directory = match source.and_then(|p| p.process.as_ref()) {
            Some(process) => process.directory().await,
            None => None,
        };
        let explicit = args
            .get("shell")
            .map(|s| s.as_str().ok_or("invalid"))
            .transpose()?;
        if let Some(home) = &self.isolated_home {
            if explicit.is_some_and(|id| id != format!("unix:{TEST_SHELL}")) {
                return Err("missing");
            }
            #[cfg(target_os = "macos")]
            let switches = vec!["-f".into()];
            #[cfg(target_os = "linux")]
            let switches = vec!["--noprofile".into(), "--norc".into()];
            let root = home.canonicalize().ok();
            let cwd = directory
                .as_deref()
                .filter(|p| root.as_ref().is_some_and(|r| p.starts_with(r)))
                .unwrap_or(home);
            return Launch::isolated(home, cwd, TEST_SHELL.as_ref(), switches, version)
                .map_err(|_| "shell");
        }
        let catalog = shells(false, self.options.prefs.as_ref())?;
        let chosen = if let Some(id) = explicit {
            Some(default_id(Some(&catalog), id)?)
        } else {
            data["defaultShell"]
                .as_str()
                .and_then(|s| default_id(Some(&catalog), s).ok())
        };
        let id = chosen
            .as_ref()
            .or(catalog.automatic.as_ref())
            .ok_or("shell")?;
        let shell = catalog.shells.iter().find(|s| &s.id == id).ok_or("shell")?;
        let start = Start::Tab {
            at_home,
            current: directory.as_deref().and_then(|p| p.to_str()),
        };
        Launch::selected(shell, start, false, version, &self.locale).map_err(|_| "shell")
    }
}
