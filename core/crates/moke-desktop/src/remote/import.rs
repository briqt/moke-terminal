// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Hosts of an SSH configuration that become saved hosts. The kernel decides what can be done with
//! each. Files are only read, once for the list and once more when it is carried out.
mod list;
pub use list::ImportList;

use super::{
    config::{CONFIGURATION, READS, reading},
    keys::open_file,
    *,
};
use crate::config::{Roots, Snapshot};
use moke_domain::{
    SshConfigAction, SshConfigChange, SshConfigChoice, SshConfigExpansion, SshConfigField,
    SshConfigImport, SshConfigImported, SshConfigPreview, SshConfigProblem, SshConfigReason,
    SshConfigRow, SshConfigStatus,
};
use moke_kernel::store::SshConfigReply;
use std::{
    io::Read,
    path::{Path, PathBuf},
};

/// The kernel turns down more than this for all files together.
const LIMIT: u64 = 1 << 20;

struct Input {
    files: Vec<SshConfigFile>,
    context: SshConfigContext,
    roots: Roots,
    /// Files the user picked. Only their names are known, so what they include is not looked up.
    picked: bool,
}

fn read_picked(path: &str) -> Result<SshConfigFile> {
    let path = Path::new(path);
    let mut content = Vec::new();
    open_file(path)
        .ok_or("file")?
        .take(LIMIT + 1)
        .read_to_end(&mut content)
        .map_err(|_| "file")?;
    if content.len() as u64 > LIMIT {
        return Err("too_large");
    }
    // Read as something else it could name another host than the one in the file.
    if content.contains(&0) || std::str::from_utf8(&content).is_err() {
        return Err("file");
    }
    let name = path.file_name().and_then(|n| n.to_str()).ok_or("file")?;
    Ok(SshConfigFile {
        name: name.to_owned(),
        content,
    })
}

fn input(profile: Option<PathBuf>, picked: Vec<String>) -> Result<Input> {
    if !picked.is_empty() {
        let (roots, username) = Roots::new(profile)?;
        let files = picked.iter().map(|path| read_picked(path));
        return Ok(Input {
            files: files.collect::<Result<_>>()?,
            context: SshConfigContext {
                username,
                ..Default::default()
            },
            roots,
            picked: true,
        });
    }
    let Snapshot {
        roots,
        files,
        mut context,
        matches,
        ..
    } = Snapshot::read(profile, |_| {})?;
    context.expansion = Some(SshConfigExpansion {
        system_directory: roots.system.to_str().ok_or("unsupported")?.to_owned(),
        matches,
    });
    Ok(Input {
        files,
        context,
        roots,
        picked: false,
    })
}

impl Catalog {
    async fn import_input(&self, args: &Value) -> Result<Input> {
        let profile = self.config.as_ref().ok_or("unsupported")?.profile();
        let picked = match args.get("files") {
            None => vec![],
            Some(files) => files
                .as_array()
                .filter(|files| (1..=32).contains(&files.len()))
                .ok_or("invalid")?
                .iter()
                .map(|f| f.as_str().map(str::to_owned).ok_or("invalid"))
                .collect::<Result<_>>()?,
        };
        static PICKED: Semaphore = Semaphore::const_new(READS);
        let slots = if picked.is_empty() {
            &CONFIGURATION
        } else {
            &PICKED
        };
        reading(slots, move || input(profile, picked)).await
    }

    /// The hosts that can be imported and what would become of each. Nothing is written.
    pub async fn preview_import(&self, args: &Value) -> Result<Value> {
        let Input {
            files,
            context,
            roots,
            picked,
        } = self.import_input(args).await?;
        let main = files.first().map(|f| roots.display(&f.name));
        let _guard = self.writes.lock().await;
        let reply = self
            .store
            .preview_ssh_config(&self.port, self.root, files, context)
            .await;
        match reply {
            SshConfigReply::Ready { preview } => {
                let mut out = describe(&preview, &roots, picked);
                out["main"] = main.into();
                Ok(out)
            }
            SshConfigReply::TooLarge => Err("too_large"),
            SshConfigReply::Unreadable | SshConfigReply::Unavailable => Err("read"),
        }
    }

    /// Carries out the choices, all of them or none. A list that would look different by now is
    /// refused with `conflict`.
    pub async fn import(&self, args: &Value, cancel: &AtomicBool) -> Result<Value> {
        let choices = args["choices"]
            .as_array()
            .filter(|choices| !choices.is_empty())
            .ok_or("invalid")?
            .iter()
            .map(choice)
            .collect::<Option<Vec<_>>>()
            .ok_or("invalid")?;
        let revision = args["revision"].as_str().ok_or("invalid")?.to_owned();
        let Input {
            files,
            context,
            roots,
            ..
        } = self.import_input(args).await?;
        let request = SshConfigImport {
            files,
            username: context.username.clone(),
            revision,
            choices,
            now: now(),
        };
        let mut guard = self.writes.lock().await;
        // Another process may have changed the hosts since the list was made.
        self.hosts(&guard).await?;
        let result = self
            .submit_with(&mut guard, cancel, |id| {
                self.store
                    .import_ssh_config(self.root, id, request, context)
            })
            .await?;
        written(result.status)?;
        let done = result.imported.ok_or("write")?;
        // The hosts are saved. That they cannot be read again now does not change that.
        let _ = self.hosts(&guard).await;
        Ok(outcome(&done, &roots))
    }

    /// One saved key for all hosts that waited for the same file.
    pub async fn use_key(&self, args: &Value, cancel: &AtomicBool) -> Result<()> {
        let ids = args["hosts"].as_array().ok_or("invalid")?;
        let ids = ids.iter().map(|id| id.as_str().map(str::to_owned));
        let ids = ids.collect::<Option<Vec<_>>>().ok_or("invalid")?;
        let key_id = args["keyId"].as_str().ok_or("invalid")?.to_owned();
        let mut guard = self.writes.lock().await;
        let keys = self.stored_keys(&guard).await?;
        if !keys.iter().any(|k| k.record.id == key_id) {
            return Err("keyMissing");
        }
        self.hosts(&guard).await?;
        self.submit(&mut guard, StoreEdit::HostKeyUse { ids, key_id }, cancel)
            .await?;
        let _ = self.hosts(&guard).await;
        Ok(())
    }
}

fn choice(value: &Value) -> Option<SshConfigChoice> {
    Some(SshConfigChoice {
        row: value["row"].as_u64()?.try_into().ok()?,
        action: match value["action"].as_str()? {
            "add" => SshConfigAction::Add,
            "update" => SshConfigAction::Update,
            _ => return None,
        },
    })
}

fn action(action: &SshConfigAction) -> &'static str {
    match action {
        SshConfigAction::Add => "add",
        SshConfigAction::Update => "update",
    }
}

fn status(status: SshConfigStatus) -> &'static str {
    match status {
        SshConfigStatus::New => "new",
        SshConfigStatus::Imported => "imported",
        SshConfigStatus::SameAsSaved => "sameAsSaved",
        SshConfigStatus::Changed => "changed",
        SshConfigStatus::ChangedBoth => "changedBoth",
        SshConfigStatus::SameName => "sameName",
        SshConfigStatus::NeedsUsername => "needsUsername",
        SshConfigStatus::Unsupported => "unsupported",
    }
}

fn change(change: &SshConfigChange) -> Value {
    let field = match change.field {
        SshConfigField::Address => "address",
        SshConfigField::Port => "port",
        SshConfigField::Username => "username",
        SshConfigField::Route => "route",
    };
    json!({"field":field,"from":change.from,"to":change.to})
}

fn problem(problem: &SshConfigProblem, roots: &Roots) -> Value {
    let mut out = match &problem.reason {
        SshConfigReason::Setting { name } => json!({"reason":"setting","name":name}),
        SshConfigReason::Line { name, file, line } => {
            json!({"reason":"line","name":name,"file":roots.display(file),"line":line})
        }
        SshConfigReason::JumpChain { count } => json!({"reason":"jumpChain","count":count}),
        SshConfigReason::JumpLoop => json!({"reason":"jumpLoop"}),
        SshConfigReason::Refused { message } => json!({"reason":"refused","message":message}),
    };
    out["jump"] = problem.jump.clone().into();
    out
}

fn describe(preview: &SshConfigPreview, roots: &Roots, picked: bool) -> Value {
    let row = |row: &SshConfigRow| {
        json!({"id":row.id,"name":row.name,"aliases":row.aliases,"address":row.address,
            "port":row.port,"user":row.username,"via":row.via,"status":status(row.status),
            "checked":row.checked,"actions":row.actions.iter().map(action).collect::<Vec<_>>(),
            "brings":row.brings,"waitsFor":row.waits_for,"savedName":row.saved_name,
            "digest":row.digest,"extras":row.extras.iter().map(|e| json!({"jump":e.jump,
                "startupCommand":e.startup_command,"forwardPorts":e.forward_ports})).collect::<Vec<_>>(),
            "changes":row.changes.iter().map(change).collect::<Vec<_>>(),
            "problem":row.problem.as_ref().map(|p| problem(p, roots))})
    };
    let rows = |rows: &[SshConfigRow]| rows.iter().map(row).collect::<Vec<_>>();
    // Only the hosts of the system's configuration are grouped by a path.
    let system = |name: &str| !picked && name.contains('/') && Path::new(name).is_absolute();
    json!({"revision":preview.revision,
        "groups":preview.groups.iter().map(|g| json!({
            "name":if system(&g.name) { "" } else { g.name.as_str() },
            "system":system(&g.name),"rows":rows(&g.rows)})).collect::<Vec<_>>(),
        "codeHosts":rows(&preview.code_hosts),
        "keys":preview.keys.iter().map(|k| json!({"name":k.name,
            "path":local_key(roots, &k.path),"rows":k.rows})).collect::<Vec<_>>(),
        "unused":preview.unused,"missingIncludes":preview.missing_includes,
        "skipped":preview.skipped.iter().map(|s| json!({"file":roots.display(&s.file),
            "lines":s.lines})).collect::<Vec<_>>()})
}

fn outcome(done: &SshConfigImported, roots: &Roots) -> Value {
    json!({"added":done.added.len(),"updated":done.updated.len(),
        "keys":done.keys.iter().map(|key| json!({"name":key.name,"path":local_key(roots, &key.path),
            "hosts":key.hosts,"names":key.names})).collect::<Vec<_>>()})
}

/// Where the file is on this computer. A path that is not meant for it is left out, and the key is
/// chosen by hand.
fn local_key(roots: &Roots, path: &str) -> Option<String> {
    let path = moke_domain::ssh_config_path(path, roots.home.to_str()?);
    if path.contains('%') || path.contains("${") || path.starts_with("//") {
        return None;
    }
    let path = match path.strip_prefix("~/") {
        Some(rest) => roots.home.join(rest),
        None => PathBuf::from(path),
    };
    // It is shown to the user, so with the separators of this system.
    let path: PathBuf = path.components().collect();
    path.to_str()
        .filter(|_| path.is_absolute())
        .map(str::to_owned)
}
