// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! One protected document, separate from portable settings. Neither node IDs
//! nor opaque state keys are ever used as file or directory names.
use moke_kernel::network::{
    bridge::{NetCall, NetReply},
    valid_id,
};
use std::{collections::BTreeMap, io, sync::Mutex};
use zeroize::{Zeroize, Zeroizing};

/// The platform provides authenticated storage and exclusive profile access.
/// A missing document is distinct from an unreadable one.
pub trait Vault: Send {
    fn load(&self) -> io::Result<Option<Zeroizing<Vec<u8>>>>;
    fn save(&mut self, data: &[u8]) -> io::Result<()>;
}

type Records = BTreeMap<String, BTreeMap<String, String>>;
pub struct Identities(Mutex<Option<Box<dyn Vault>>>);

const LOGIN: &str = "login";
const RETIRE: &str = "retire";
const STATE: &str = "state:";

fn valid_value(value: &str) -> bool {
    let text = value.trim_end_matches('=');
    !text.is_empty()
        && value.len().is_multiple_of(4)
        && value.len() - text.len() <= 2
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/'))
}

impl Identities {
    pub fn new(vault: Box<dyn Vault>) -> Self {
        Self(Mutex::new(Some(vault)))
    }

    // A successful close drops the profile lock even when someone still
    // holds a snapshot of the old host. No queued edit can reopen it.
    pub fn release(&self) -> bool {
        let Ok(mut slot) = self.0.try_lock() else {
            return false;
        };
        slot.take();
        true
    }

    pub fn check(&self) -> io::Result<()> {
        self.edit(|_| (false, ()))
    }

    fn edit<R>(&self, action: impl FnOnce(&mut Records) -> (bool, R)) -> io::Result<R> {
        let mut slot = self.0.lock().map_err(|_| io::ErrorKind::Other)?;
        let vault = slot.as_mut().ok_or(io::ErrorKind::NotConnected)?;
        let mut records: Records = match vault.load()? {
            None => Records::new(),
            Some(data) => serde_json::from_slice(&data).map_err(|_| io::ErrorKind::InvalidData)?,
        };
        let result = (|| {
            for (id, row) in &records {
                if !valid_id(id)
                    || !row.iter().all(|(k, v)| match k.as_str() {
                        LOGIN | RETIRE => v == "1",
                        _ => k.starts_with(STATE) && valid_value(v),
                    })
                {
                    return Err(io::ErrorKind::InvalidData.into());
                }
            }
            let (changed, reply) = action(&mut records);
            if changed {
                records.retain(|_, v| !v.is_empty());
                let bytes = Zeroizing::new(
                    serde_json::to_vec(&records).map_err(|_| io::ErrorKind::InvalidData)?,
                );
                vault.save(&bytes)?;
            }
            Ok(reply)
        })();
        for row in records.values_mut() {
            for value in row.values_mut() {
                value.zeroize();
            }
        }
        result
    }

    pub fn local(&self, call: &NetCall) -> io::Result<NetReply> {
        use NetCall::*;
        use NetReply::{Done, Exists, Ids};
        let network = match call {
            // Session holders already receive their revocation through the kernel.
            Evicted { .. } => return Ok(Done),
            RetireList | IdentityList => {
                return self.edit(|records| {
                    let ids = records
                        .iter()
                        .filter(|(_, row)| {
                            if matches!(call, RetireList) {
                                row.contains_key(RETIRE)
                            } else {
                                row.keys().any(|k| k != RETIRE)
                            }
                        })
                        .map(|(id, _)| id.clone())
                        .collect();
                    (false, Ids(ids))
                });
            }
            MarkerRead { network }
            | MarkerWrite { network }
            | MarkerClear { network }
            | StateExists { network }
            | StateDelete { network }
            | RetireWrite { network }
            | RetireClear { network } => network,
            _ => return Err(io::ErrorKind::InvalidInput.into()),
        };
        if !valid_id(network) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        self.edit(|records| {
            let row = records.entry(network.clone()).or_default();
            match call {
                MarkerRead { .. } => return (false, Exists(row.contains_key(LOGIN))),
                StateExists { .. } => {
                    return (false, Exists(row.keys().any(|k| k.starts_with(STATE))));
                }
                MarkerWrite { .. } => {
                    row.insert(LOGIN.into(), "1".into());
                }
                MarkerClear { .. } => {
                    row.remove(LOGIN);
                }
                RetireWrite { .. } => {
                    row.insert(RETIRE.into(), "1".into());
                }
                RetireClear { .. } => {
                    row.remove(RETIRE);
                }
                StateDelete { .. } => row.retain(|k, v| {
                    if k.starts_with(STATE) {
                        v.zeroize();
                        false
                    } else {
                        true
                    }
                }),
                _ => unreachable!(),
            }
            (true, Done)
        })
    }

    pub fn state(
        &self,
        network: String,
        key: String,
        action: State,
    ) -> Option<io::Result<StateReply>> {
        if !valid_id(&network) {
            return None;
        }
        let key = format!("{STATE}{key}");
        let result = match action {
            State::Read => self.edit(|records| {
                (
                    false,
                    StateReply::Read(records.get(&network).and_then(|row| row.get(&key)).cloned()),
                )
            }),
            State::Write(value) => {
                if value.as_deref().is_some_and(|s| !valid_value(s)) {
                    return None;
                }
                self.edit(|records| {
                    let row = records.entry(network).or_default();
                    let old = match value {
                        Some(s) => row.insert(key, s),
                        None => row.remove(&key),
                    };
                    if let Some(mut s) = old {
                        s.zeroize();
                    }
                    (true, StateReply::Written)
                })
            }
        };
        Some(result)
    }
}

pub enum State {
    Read,
    Write(Option<String>),
}
pub enum StateReply {
    Read(Option<String>),
    Written,
}

#[test]
fn retirement_and_login_are_distinct_from_node_data() {
    use NetCall::*;
    #[derive(Default)]
    struct Memory(Option<Zeroizing<Vec<u8>>>);
    impl Vault for Memory {
        fn load(&self) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
            Ok(self.0.clone())
        }
        fn save(&mut self, data: &[u8]) -> io::Result<()> {
            self.0 = Some(Zeroizing::new(data.to_vec()));
            Ok(())
        }
    }

    let store = Identities::new(Box::<Memory>::default());
    let id = || "node".to_owned();
    let call = |call| store.local(&call).unwrap();
    assert_eq!(call(MarkerRead { network: id() }), NetReply::Exists(false));
    call(MarkerWrite { network: id() });
    call(RetireWrite { network: id() });
    assert_eq!(call(IdentityList), NetReply::Ids(vec![id()]));
    assert_eq!(call(RetireList), NetReply::Ids(vec![id()]));
    assert!(matches!(
        store.state(id(), "../private".into(), State::Write(Some("AQI=".into()))),
        Some(Ok(StateReply::Written))
    ));
    assert_eq!(call(StateExists { network: id() }), NetReply::Exists(true));
    call(MarkerClear { network: id() });
    assert_eq!(call(IdentityList), NetReply::Ids(vec![id()]));
    call(StateDelete { network: id() });
    assert_eq!(call(IdentityList), NetReply::Ids(vec![]));
    assert_eq!(call(RetireList), NetReply::Ids(vec![id()]));
    call(RetireClear { network: id() });
    assert_eq!(call(RetireList), NetReply::Ids(vec![]));
}
