// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::protocol::Op;

impl sessions::desktop::Command for Op {
    fn operation(self, link: &sessions::Link, args: &Value) -> Result<sessions::Operation> {
        use sessions::Operation;
        let op = self;
        let stamp = args["generation"].as_i64().unwrap_or_default();
        let identity = args["token"].as_str();
        let operation = match op {
            Op::RemoteCreate | Op::RemoteRename => {
                let name = args["name"].as_str().ok_or("invalid")?;
                let token = if op == Op::RemoteRename {
                    Some(identity.ok_or("invalid")?)
                } else {
                    None
                };
                link.management(stamp, name, token)?
            }
            Op::RemoteSelect => {
                Operation::Select(link.selection(stamp, identity.ok_or("invalid")?)?)
            }
            Op::RemoteRefresh => Operation::Refresh,
            _ => return Err("unsupported"),
        };
        Ok(operation)
    }
}
impl Catalog {
    /// Each edit carries the original card, including its revision.
    pub async fn command(&self, op: Op, args: &Value, cancel: &AtomicBool) -> Result<Value> {
        match op {
            Op::Hosts => self.list().await,
            Op::ImportPreview => self.preview_import(args).await,
            Op::Import => self.import(args, cancel).await,
            Op::UseKey => self.use_key(args, cancel).await.map(|_| json!({})),
            Op::Keys => self.list_keys().await,
            Op::DeleteKey => self.delete_key(args, cancel).await,
            Op::SaveHost => self.save(args, cancel).await,
            Op::DuplicateHost => self.duplicate(args, cancel).await.map(|_| json!({})),
            Op::DeleteHost => self.delete(args, cancel).await.map(|_| json!({})),
            _ => Err("unsupported"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::Desktop;
    use moke_kernel::store::{Block, StoreBytes, StoreCall, StoreReply};
    use std::{collections::HashMap, time::Duration};

    #[test]
    fn saved_cards_reopen_by_identity_and_reject_stale_edits() {
        let desktop = Desktop::new(Catalog::open, || {
            let mut data: HashMap<Block, (u64, StoreBytes)> = HashMap::new();
            Some(Box::new(move |call, _| match call {
                StoreCall::Read { name, .. } => {
                    data.get(&name)
                        .map_or(StoreReply::Missing { version: 0 }, |(v, b)| {
                            StoreReply::Present {
                                version: *v,
                                bytes: b.clone(),
                            }
                        })
                }
                StoreCall::Write {
                    name,
                    expected,
                    bytes: Some(bytes),
                    ..
                } => {
                    if data.get(&name).map_or(0, |v| v.0) != expected {
                        return StoreReply::Conflict;
                    }
                    data.insert(name, (expected + 1, bytes));
                    StoreReply::Durable {
                        version: expected + 1,
                    }
                }
                StoreCall::Seal { .. } => StoreReply::Sealed,
                _ => StoreReply::Refused,
            }))
        });
        desktop.handle().block_on(async {
            tokio::time::timeout(Duration::from_secs(8), async {
                let cat = &desktop.catalog;
                let flag = AtomicBool::new(false);
                let mut args = json!({"user":"u","address":"node","op":"saveHost","tmux":false});
                let mut card = cat.command(Op::SaveHost, &args, &flag).await.unwrap();
                let first = cat.opening(&card, None, Retry::Usual).await.unwrap();
                for field in ["id", "source", "revision"] {
                    args[field] = card[field].clone();
                }
                args["name"] = "updated".into();
                card = cat.command(Op::SaveHost, &args, &flag).await.unwrap();
                assert!(cat.opening(&card, Some(&first), Retry::Usual).await.is_ok());
                assert_eq!(
                    cat.command(Op::DeleteHost, &args, &flag).await,
                    Err("conflict")
                );
                args["revision"] = card["revision"].clone();
                args["address"] = "elsewhere".into();
                let changed = cat.command(Op::SaveHost, &args, &flag).await.unwrap();
                assert!(matches!(
                    cat.opening(&changed, Some(&first), Retry::Usual).await,
                    Err("conflict")
                ));
                assert_eq!(
                    cat.command(Op::Hosts, &json!({}), &flag).await.unwrap()["hosts"][0],
                    changed
                );
                assert_eq!(changed["connectCommand"], "ssh u@elsewhere");
                assert_eq!(
                    cat.command(Op::DuplicateHost, &card, &flag).await,
                    Err("conflict")
                );
                cat.command(Op::DuplicateHost, &changed, &flag)
                    .await
                    .unwrap();
                let list = cat.command(Op::Hosts, &json!({}), &flag).await.unwrap();
                let copy = list["hosts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|h| h["id"] != changed["id"])
                    .unwrap();
                assert_eq!(copy["name"], "updated copy");
                assert_eq!(copy["connectCommand"], changed["connectCommand"]);
                assert!(copy.get("password").is_none());
                cat.command(Op::DeleteHost, &changed, &flag).await.unwrap();
                assert!(cat.opening(&changed, None, Retry::Usual).await.is_err());
                cat.finish().await;
            })
            .await
            .unwrap()
        });
    }
}
