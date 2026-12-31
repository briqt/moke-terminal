// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Local launch policy. The caller supplies observations and performs I/O.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

mod launch;
mod unix;
pub use unix::*;
pub use launch::*;

mod paste;
pub use paste::{PasteShell, PathError};

pub const CONSOLE_ICON: &str = "window_console_20_regular";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ShellId {
    PowerShell,
    Preview,
    OtherPowerShell(String),
    WindowsPowerShell,
    Cmd,
    GitBash,
    Wsl {
        name: String,
        guid: String,
        #[serde(flatten)]
        extra: serde_json::Map<String, serde_json::Value>,
    },
    Nu,
    Msys2,
    Cygwin,
    /// The listed path, even when it is a symlink.
    Unix(String),
    Manual(String),
    #[serde(untagged)]
    Unknown(serde_json::Value),
}

impl ShellId {
    pub fn distribution(name: String, guid: String, state: u32) -> Option<Self> {
        let lower = name.to_lowercase();
        (state == 1
            && !name.is_empty()
            && !name.contains(['/', '\\', '\0'])
            && !lower.starts_with("docker-desktop")
            && !lower.starts_with("rancher-desktop"))
        .then_some(Self::Wsl {
            name,
            guid,
            extra: Default::default(),
        })
    }

    /// The UI localizes built-in kinds. Only account or distribution names
    /// are intrinsic labels.
    pub fn intrinsic_name(&self) -> Option<&str> {
        match self {
            Self::Wsl { name, .. } => Some(name),
            Self::Unix(path) => path.rsplit('/').next(),
            _ => None,
        }
    }

    fn rank(&self) -> u8 {
        match self {
            Self::PowerShell | Self::Unix(_) => 0,
            Self::Preview | Self::OtherPowerShell(_) => 1,
            Self::WindowsPowerShell => 2,
            Self::Cmd => 3,
            Self::GitBash => 4,
            Self::Wsl { .. } => 5,
            Self::Nu => 6,
            Self::Msys2 => 7,
            Self::Cygwin => 8,
            Self::Manual(_) | Self::Unknown(_) => 9,
        }
    }

    fn same_name(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Wsl { name: a, .. }, Self::Wsl { name: b, .. }) => {
                a.to_lowercase() == b.to_lowercase()
            }
            _ => self == other,
        }
    }
    /// Refresh only the identity fields this version understands.
    fn refresh(&mut self, detected: &Self) {
        if let (
            Self::Wsl { name, guid, .. },
            Self::Wsl {
                name: n, guid: g, ..
            },
        ) = (self, detected)
        {
            name.clone_from(n);
            guid.clone_from(g);
        }
    }

    fn same_registration(&self, other: &Self) -> bool {
        matches!((self,other), (Self::Wsl {guid:a,..}, Self::Wsl {guid:b,..}) if !a.is_empty() && a.eq_ignore_ascii_case(b))
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Target {
    #[default]
    Auto,
    Local(ShellId),
    Host(String),
    SshConfig(String),
    #[serde(untagged)]
    Unknown(serde_json::Value),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Known {
    pub id: ShellId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rename: Option<String>,
    /// None follows the platform's visibility rule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manual {
    pub id: String,
    pub name: String,
    pub program: String,
    #[serde(default)]
    pub arguments: String,
    #[serde(default)]
    pub directory: Option<String>,
    pub icon: String,
    #[serde(default)]
    pub hidden: bool,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub default: Target,
    pub known: Vec<Known>,
    pub manual: Vec<Manual>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shell {
    pub id: ShellId,
    /// Set only for a manual entry or an explicit rename.
    pub name: Option<String>,
    pub icon: String,
    pub hidden: bool,
    /// A missing program stays on the host page only.
    pub program: Option<PathBuf>,
    pub raw_arguments: Option<String>,
    pub directory: Option<String>,
}

#[derive(Debug)]
pub struct Catalog {
    pub shells: Vec<Shell>,
    pub automatic: Option<ShellId>,
}

/// The first usable login, environment or /bin/sh candidate is automatic.
/// Other candidates are recognized by basename. Deduplicate the current scan
/// by physical file identity without using that identity in stored settings.
pub fn unix_candidates(
    login: impl IntoIterator<Item = (String, u128)>,
    others: impl IntoIterator<Item = (String, u128)>,
) -> Vec<(ShellId, PathBuf)> {
    let mut seen = std::collections::HashSet::new();
    login
        .into_iter()
        .take(1)
        .chain(others.into_iter().filter(|(path, _)| {
            matches!(
                path.rsplit('/').next(),
                Some("zsh" | "bash" | "fish" | "nu" | "pwsh" | "elvish" | "xonsh" | "tcsh" | "ksh")
            )
        }))
        .filter(|(_, key)| seen.insert(*key))
        .map(|(path, _)| (ShellId::Unix(path.clone()), path.into()))
        .collect()
}

/// Candidates arrive in search order. Reserve all name matches before using
/// registration IDs: a reinstalled distribution can reclaim its original name.
pub fn merge(
    prefs: &mut Preferences,
    found: impl IntoIterator<Item = (ShellId, PathBuf)>,
    resolved: impl Fn(&str) -> Option<PathBuf>,
) -> Catalog {
    use ShellId::*;
    let mut live: Vec<(ShellId, PathBuf)> = Vec::new();
    for (id, path) in found {
        if !matches!(id, Manual(_) | Unknown(_))
            && !live.iter().any(|(other, _)| id.same_name(other))
        {
            live.push((id, path));
        }
    }
    live.sort_by_key(|(id, _)| id.rank());
    let automatic = live
        .iter()
        .find(|(id, _)| matches!(id, PowerShell | WindowsPowerShell | Cmd | Unix(_)))
        .map(|(id, _)| id.clone());
    let mut old = std::mem::take(&mut prefs.known);
    let mut shells = Vec::new();
    let mut remember = |k: Known, program, shells: &mut Vec<Shell>| {
        let id = &k.id;
        if matches!(id, Unknown(_)) {
            prefs.known.push(k);
            return;
        }
        shells.push(Shell {
            name: k.rename.clone(),
            icon: CONSOLE_ICON.into(),
            hidden: k
                .hidden
                .unwrap_or(matches!(id, Unix(_)) && Some(id) != automatic.as_ref()),
            id: id.clone(),
            program,
            raw_arguments: None,
            directory: None,
        });
        prefs.known.push(k);
    };
    for (id, path) in &live {
        let index = old.iter().position(|k| k.id.same_name(id)).or_else(|| {
            old.iter().position(|k| {
                k.id.same_registration(id) && !live.iter().any(|(other, _)| k.id.same_name(other))
            })
        });
        let mut k = index.map(|i| old.remove(i)).unwrap_or_else(|| Known {
            id: id.clone(),
            rename: None,
            hidden: None,
            extra: Default::default(),
        });
        k.id.refresh(id);
        remember(k, Some(path.clone()), &mut shells);
    }
    for k in old {
        if matches!(k.id, Unknown(_)) {
            remember(k, None, &mut shells);
            continue;
        }
        if !matches!(k.id, Manual(_)) && !shells.iter().any(|s: &Shell| s.id.same_name(&k.id)) {
            remember(k, None, &mut shells);
        }
    }
    for m in &prefs.manual {
        let id = Manual(m.id.clone());
        if !shells.iter().any(|s| s.id == id) {
            shells.push(Shell {
                id,
                name: Some(m.name.clone()),
                icon: m.icon.clone(),
                hidden: m.hidden,
                program: resolved(&m.program),
                raw_arguments: Some(m.arguments.clone()),
                directory: m.directory.clone(),
            });
        }
    }
    if let Target::Local(id) = &mut prefs.default
        && let Some(current) = live
            .iter()
            .find(|(x, _)| x.same_name(id))
            .or_else(|| live.iter().find(|(x, _)| x.same_registration(id)))
    {
        id.refresh(&current.0);
    }
    shells.sort_by_key(|s| s.hidden);
    Catalog { shells, automatic }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Selection {
    pub target: Target,
    /// Retain the requested identity for the fallback notice and next scan.
    pub missing: Option<Target>,
}

impl Catalog {
    pub fn available(&self, id: &ShellId) -> Option<&Shell> {
        self.shells
            .iter()
            .find(|s| s.program.is_some() && s.id.same_name(id))
            .or_else(|| {
                self.shells
                    .iter()
                    .find(|s| s.program.is_some() && s.id.same_registration(id))
            })
    }

    /// The remote predicate checks record existence only. A failed connection
    /// must stay on the requested host. None means no usable automatic shell.
    pub fn select(
        &self,
        default: &Target,
        external: Option<&str>,
        exists: impl FnOnce(&Target) -> bool,
    ) -> Option<Selection> {
        let mut missing = None;
        if let Some((name, _)) = external.and_then(wsl_unc) {
            let shell = self.shells.iter().find(|s| {
                s.program.is_some() && matches!(&s.id, ShellId::Wsl {name:n,..} if n.to_lowercase()==name.to_lowercase())
            })?;
            return Some(Selection {
                target: Target::Local(shell.id.clone()),
                missing,
            });
        }
        let target = match default {
            Target::Auto | Target::Unknown(_) => None,
            Target::Local(id) => self.available(id).map(|s| Target::Local(s.id.clone())),
            Target::Host(_) | Target::SshConfig(_) if external.is_some() => None,
            _ if exists(default) => Some(default.clone()),
            _ => None,
        };
        if target.is_none()
            && (matches!(default, Target::Local(_))
                || external.is_none() && *default != Target::Auto)
        {
            missing = Some(default.clone());
        }
        Some(Selection {
            target: match target {
                Some(t) => t,
                None => Target::Local(self.automatic.clone()?),
            },
            missing,
        })
    }

    /// Also accept an unresolved automatic or unavailable local default.
    pub fn menu(&self, selected: &Target, recent: &[Target]) -> Vec<Target> {
        let mut items: Vec<_> = self
            .shells
            .iter()
            .filter(|s| s.program.is_some() && !s.hidden)
            .map(|s| Target::Local(s.id.clone()))
            .collect();
        let local = match selected {
            Target::Local(id) => self
                .available(id)
                .map(|s| &s.id)
                .or(self.automatic.as_ref()),
            Target::Auto | Target::Unknown(_) => self.automatic.as_ref(),
            _ => None,
        };
        if let Some(id) = local {
            items.sort_by_key(|t| !matches!(t,Target::Local(local) if local.same_name(id)));
        }
        items.extend(host_menu(selected, recent));
        items
    }
}

/// The current default stays accessible even if it isn't among the last three.
pub fn host_menu(selected: &Target, recent: &[Target]) -> Vec<Target> {
    let mut items = Vec::new();
    let recent: Vec<_> = recent
        .iter()
        .filter(|t| matches!(t, Target::Host(_) | Target::SshConfig(_)))
        .take(3)
        .cloned()
        .collect();
    if matches!(selected, Target::Host(_) | Target::SshConfig(_)) && !recent.contains(selected) {
        items.push(selected.clone());
    }
    items.extend(recent);
    items
}

#[cfg(test)]
mod tests;
