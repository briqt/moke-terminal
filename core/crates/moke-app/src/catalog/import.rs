// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_domain::{
    SshConfigAction, SshConfigChoice, SshConfigImport, SshConfigImported, SshConfigPreview,
};
use moke_kernel::store::SshConfigReply;

impl Catalog {
    pub async fn preview_import(
        &self,
        files: Vec<SshConfigFile>,
        context: SshConfigContext,
        render: impl FnOnce(&SshConfigPreview) -> Value,
    ) -> Result<Value> {
        let _guard = self.writes.lock().await;
        let reply = self
            .store
            .preview_ssh_config(&self.port, self.root, files, context)
            .await;
        match reply {
            SshConfigReply::Ready { preview } => Ok(render(&preview)),
            SshConfigReply::TooLarge => Err("too_large"),
            SshConfigReply::Unreadable | SshConfigReply::Unavailable => Err("read"),
        }
    }

    pub async fn import<R>(
        &self,
        args: &Value,
        cancel: &AtomicBool,
        read: impl Future<Output = Result<(Vec<SshConfigFile>, SshConfigContext, R)>>,
        render: impl FnOnce(&SshConfigImported, &R) -> Value,
    ) -> Result<Value> {
        let choices = args["choices"]
            .as_array()
            .filter(|choices| !choices.is_empty())
            .ok_or("invalid")?
            .iter()
            .map(choice)
            .collect::<Option<Vec<_>>>()
            .ok_or("invalid")?;
        let revision = args["revision"].as_str().ok_or("invalid")?.to_owned();
        let (files, context, roots) = read.await?;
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
        Ok(render(&done, &roots))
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
