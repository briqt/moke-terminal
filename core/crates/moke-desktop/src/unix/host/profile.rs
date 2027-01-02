// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::{
    local_shell,
    preferences::{identity, read},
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
    pub files: Files,
    /// The settings in use.
    pub data: Value,
}

/// Used away from the window, for another process can hold their locks.
#[derive(Clone)]
pub(super) struct Files {
    pub(super) prefs: Option<Arc<Preferences>>,
    journal: Option<Arc<Journal>>,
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
            Some(Arc::new(journal))
        });
        let prefs = profile.and_then(|p| Preferences::open_directory(&p.settings).ok());
        let files = Files {
            prefs: prefs.map(Arc::new),
            journal,
        };
        let data = files
            .settings()
            .unwrap_or_else(|_| read(&Default::default()));
        Self { files, data }
    }
}

impl Files {
    pub fn directory(&self) -> Option<Arc<crate::unix::directory::Directory>> {
        self.prefs.as_ref().map(|p| p.0.clone())
    }
    pub fn settings(&self) -> Result<Value> {
        self.prefs.as_ref().ok_or("read")?.settings()
    }

    pub fn shells(&self, isolated: bool) -> Result<local_shell::Catalog> {
        shells(isolated, self.prefs.as_deref())
    }

    /// Adds what the menu for a new session lists.
    pub fn host_menu(&self, mut list: Value) -> Value {
        let prefs = self.prefs.as_ref();
        if prefs.is_none_or(|p| p.host_menu(&mut list).is_err()) {
            crate::preferences::Settings::default().host_menu(&mut list);
        }
        list
    }

    pub fn touch_config(&self, id: &str) {
        if let Some(prefs) = &self.prefs {
            let _ = prefs.touch_config(id);
        }
    }

    pub fn command(&self, op: Op, args: &Value, isolated: bool) -> Result<Value> {
        let journal = || self.journal.as_ref().ok_or("read");
        match op {
            Op::Settings => self.settings(),
            Op::Set => {
                let patch = &args["patch"];
                let catalog = patch["defaultShell"]
                    .is_string()
                    .then(|| self.shells(isolated))
                    .transpose()?;
                let prefs = self.prefs.as_ref().ok_or("read")?;
                prefs.set(patch, catalog.as_ref())
            }
            Op::Shells => {
                let catalog = self.shells(isolated)?;
                let selected = self
                    .prefs
                    .as_ref()
                    .and_then(|p| p.shell_preferences().ok())
                    .unwrap_or_default()
                    .default;
                let mut menu = catalog.menu(&selected, &[]);
                if let local_shell::Target::Local(id) = &selected
                    && catalog.available(id).is_some()
                    && !menu.contains(&selected)
                {
                    menu.insert(0, selected.clone());
                }
                let items: Vec<_> = catalog
                    .shells
                    .iter()
                    .filter(|s| s.program.is_some())
                    .map(|s| {
                        let command = s
                            .program
                            .as_ref()
                            .map(|p| {
                                let path = p.to_string_lossy();
                                match s
                                    .raw_arguments
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|a| !a.is_empty())
                                {
                                    Some(args) => format!("{path} {args}"),
                                    None => path.into_owned(),
                                }
                            })
                            .unwrap_or_default();
                        json!({
                            "id": identity(&s.id),
                            "name": s.name.as_deref().or_else(|| s.id.intrinsic_name()),
                            "hidden": s.hidden,
                            "command": command,
                            "clean": crate::unix::clean_options(&s.id).is_some(),
                        })
                    })
                    .collect();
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
                Ok(
                    json!({"automatic":catalog.automatic.as_ref().map(identity),"default":default,"menu":ids,"items":items}),
                )
            }
            Op::Crashes => journal()?.crashes(),
            Op::CrashNotice => journal()?.crash_notice(),
            Op::DeleteCrash => journal()?.delete_crash(args["reportId"].as_str().ok_or("invalid")?),
            _ => Err("unsupported"),
        }
    }
}

impl<W> Window<'_, W> {
    pub(super) fn colors(&self) -> (crate::colors::Palette, bool) {
        let (dark, system_high) = self.look.unwrap_or((true, false));
        crate::preferences::terminal_colors(&self.options.data, dark, system_high)
    }

    pub(super) async fn recolor(&mut self, previous: (crate::colors::Palette, bool)) {
        let next = self.colors();
        if previous == next {
            return;
        }
        for pane in self.panes.values_mut() {
            if previous.0 != next.0 {
                let behind = pane.previous.as_ref().map(|p| &p.session);
                for session in [Some(&pane.session), behind].into_iter().flatten() {
                    let colors = Box::new(next.0.table());
                    let _ = session
                        .turn(move |d| d.control(moke_vt::engine::Mutation::Palette(colors)))
                        .await;
                }
            }
            // A contrast-only change is a display operation. Preserve the
            // program's own palette, selection, size and scroll position.
            pane.dirty = true;
        }
    }
}
