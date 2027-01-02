// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! A login over a jump host from the configuration, up to the files that would be offered to each
//! server. The servers are only the keys they show.

use super::*;
use crate::remote::{Host, Login, Prompt};
use moke_kernel::{control::OperationId, session::{Membership, Seed, Text}};
use moke_ssh::{
    HostKeyInfo, HostKeyVerdict, SshError,
    hooks::{AsyncHooks, Hop},
    known_hosts::{HostStatus, Lookup},
    local::LocalEvent,
};
use serde_json::Value;

pub(crate) fn seed(login: &Login) -> Seed {
    Seed {
        id: format!("verify-{}", login.attempt),
        target: login.host.target.clone(),
        epoch: login.host.epoch,
        text: Text {
            connecting: String::new(),
            failed: String::new(),
            errors: Default::default(),
            disconnected: String::new(),
            normal: String::new(),
            interrupted: String::new(),
            command_exit: String::new(),
        },
        size: moke_vt::Size {
            cols: 80,
            rows: 24,
            cell_width: 8,
            cell_height: 16,
        },
        cursor: 0,
        palette: None,
        history: 100,
        forwards: vec![],
    }
}

const HOPS: [Hop; 2] = [Hop::Jump, Hop::Target];
const KEYS: [&str; 2] = ["gw-key", "app-key"];

fn jump(hop: Hop) -> bool {
    hop == Hop::Jump
}

fn shown(number: u8) -> HostKeyInfo {
    HostKeyInfo {
        key_type: "ssh-ed25519".into(),
        sha256: [number; 32],
        legacy_spki_sha256: None,
    }
}

/// What came of a login.
#[derive(Default)]
pub(super) struct Outcome {
    /// The hops whose key the user was asked about.
    pub asked: Vec<bool>,
    /// The hops that got as far as their own identities.
    pub reached: Vec<bool>,
    pub error: Option<SshError>,
}

/// Goes through the hops as a connection does. `between` runs once the jump host has let the user
/// in and before the target is dialed.
pub(super) async fn connect(
    d: &Desktop,
    host: Host,
    serial: u64,
    keys: [u8; 2],
    status: [HostStatus; 2],
    between: impl FnOnce() + Send + 'static,
) -> (Arc<Login>, Outcome) {
    let (tx, mut asks) = tokio::sync::mpsc::unbounded_channel();
    let notify = move |event, data| {
        if event == "ask" {
            tx.send(data).unwrap();
        }
    };
    let catalog = d.catalog.clone();
    let port = d.port.clone();
    let login = Login::new(port, host, serial, catalog, Default::default(), notify);
    d.register(login.clone());
    let op = OperationId {
        instance: d.port.instance(),
        serial,
    };
    let (tx, mut done) = tokio::sync::oneshot::channel();
    let mut between = Some(between);
    let opener = Box::new(move |opening: moke_kernel::session::Opening| {
        let work = async move {
            let mut reached = vec![];
            let platform = opening.platform;
            let mut login = async || {
                for (i, hop) in HOPS.into_iter().enumerate() {
                    platform.before_dial(hop).await?;
                    let settings = platform.local_ssh(hop)?.ok_or(SshError::Callback)?;
                    let ids = settings.identities.unwrap().files.unwrap();
                    assert_eq!(ids.len(), 1);
                    assert!(ids[0].ends_with(KEYS[i]));
                    (settings.report)(LocalEvent::Host(Lookup {
                        status: status[i],
                        conflict: None,
                        unsupported_ca: false,
                    }));
                    match platform.verify_host_key(hop, shown(keys[i])).await? {
                        HostKeyVerdict::Trust => {}
                        HostKeyVerdict::Changed => return Err(SshError::HostKeyChanged),
                        HostKeyVerdict::Reject => return Err(SshError::HostKeyRejected),
                    }
                    platform.before_local_auth(hop).await?;
                    // Neither server is offered what is only meant for the other one.
                    let open = platform.configured_files(hop).ok_or(SshError::Callback)?;
                    let other = ids[0].with_file_name(KEYS[1 - i]);
                    let known = |key: &str| ids[0].with_file_name(format!("{key}-known"));
                    assert!(open(&ids[0]).is_ok());
                    assert!(open(&known(KEYS[i])).is_ok());
                    for closed in [other, known(KEYS[1 - i])] {
                        let error = open(&closed).unwrap_err().kind();
                        assert_eq!(error, std::io::ErrorKind::PermissionDenied);
                    }
                    reached.push(jump(hop));
                    if let Some(work) = between.take().filter(|_| jump(hop)) {
                        tokio::task::spawn_blocking(work).await.unwrap();
                    }
                }
                Err(SshError::Cancelled)
            };
            let error: Result<(), _> = login().await;
            let _ = tx.send((reached, error.unwrap_err()));
            Err(SshError::Cancelled.into())
        };
        Box::pin(work) as _
    });
    let port = login.port().unwrap();
    let admitted = port.open_session(op, seed(&login), Membership::Absent, opener);
    let admitted = admitted.await.unwrap();
    assert_eq!(admitted, moke_kernel::control::Admission::Accepted);
    let mut outcome = Outcome::default();
    loop {
        tokio::select! {
            Some(ask) = asks.recv() => {
                assert_eq!(ask["kind"], "trust");
                let hop = ask["jump"].as_bool().unwrap();
                let place = if hop { ("10.0.0.1", 22, "ops") } else { ("10.0.0.2", 2201, "deploy") };
                assert_eq!((ask["address"].as_str().unwrap(), ask["port"].as_u64().unwrap(),
                    ask["user"].as_str().unwrap()), place);
                outcome.asked.push(hop);
                login.answer(serial, ask["ask"].as_u64().unwrap(), Prompt::Trust(true)).unwrap();
            }
            result = &mut done => {
                let (reached, error) = result.unwrap();
                (outcome.reached, outcome.error) = (reached, Some(error));
                break;
            }
        }
    }
    d.unregister(serial);
    (login, outcome)
}

pub(super) fn text(app: &str, gw: &str) -> String {
    format!(
        "Host app
 HostName 10.0.0.2
 Port 2201
 User deploy
 IdentityFile ~/.ssh/app-key
 UserKnownHostsFile ~/.ssh/app-key-known
 GlobalKnownHostsFile none
 ProxyJump gw
{app}
Host gw
 HostName 10.0.0.1
 User ops
 IdentityFile ~/.ssh/gw-key
 UserKnownHostsFile ~/.ssh/gw-key-known
 HostKeyAlias Gate
{gw}
"
    )
}

pub(super) fn profile() -> Profile {
    let p = Profile::new();
    fs::write(p.ssh.join("config"), text("", "")).unwrap();
    for name in KEYS {
        for name in [name.to_owned(), format!("{name}-known")] {
            let path = p.ssh.join(name);
            fs::write(&path, b"synthetic").unwrap();
            #[cfg(unix)]
            unix::mode(&path, 0o600);
        }
    }
    p
}

pub(super) async fn card(d: &Desktop, name: &str) -> Value {
    // A write on Windows is reported several times, and a read in between is to be repeated.
    for _ in 0..200 {
        let list = d.catalog.list().await.unwrap();
        let cards = list["config"].as_array().unwrap();
        if let Some(card) = cards.iter().find(|c| c["name"] == name) {
            return card.clone();
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("no card for {name}")
}

pub(super) async fn resolve(d: &Desktop, name: &str) -> Host {
    let card = card(d, name).await;
    assert_eq!(card["mode"], "native", "{card}");
    loop {
        match d.catalog.resolve(&card).await {
            Err("busy") => tokio::time::sleep(Duration::from_millis(20)).await,
            result => return result.unwrap(),
        }
    }
}

fn pins(profile: &Profile) -> Value {
    let kept = profile.kept.lock().unwrap();
    match kept.get(&Block::Trust) {
        Some((_, bytes)) => serde_json::from_slice(bytes).unwrap(),
        None => json!({}),
    }
}

pub(super) fn run(d: Desktop, work: impl AsyncFnOnce(&Desktop)) {
    d.handle().block_on(async {
        let limit = Duration::from_secs(30);
        tokio::time::timeout(limit, work(&d)).await.unwrap();
        d.catalog.finish().await;
    });
}

pub(super) const UNKNOWN: [HostStatus; 2] = [HostStatus::Unknown; 2];

#[test]
fn each_hop_is_asked_about_and_kept_by_its_own_name() {
    let p = profile();
    run(p.writable(), async |d| {
        let card = card(d, "app").await;
        assert_eq!(card["jumpHostId"], card["jump"]["id"]);
        assert_eq!(card["jump"]["name"], "gw");
        assert_eq!(card["jump"]["address"], "10.0.0.1");
        assert!(!card.to_string().contains("gw-key"));
        let host = resolve(d, "app").await;
        assert!(!d.catalog.directory().borrow().changed(&host));
        let both = [true, false];
        let (_, first) = connect(d, host.clone(), 1, [1, 2], UNKNOWN, || {}).await;
        assert_eq!(
            (&first.asked[..], &first.reached[..]),
            (&both[..], &both[..])
        );
        let kept =
            json!({"gate:22": shown(1).fingerprint(), "10.0.0.2:2201": shown(2).fingerprint()});
        assert_eq!(pins(&p), kept);
        let (_, again) = connect(d, host.clone(), 2, [1, 2], UNKNOWN, || {}).await;
        assert_eq!((again.asked.len(), &again.reached[..]), (0, &both[..]));

        // Each one is stopped by its own record. What the other one has does not help.
        for (serial, keys, at_jump) in [(3, [2, 1], true), (4, [1, 1], false), (5, [3, 2], true)] {
            let (login, stopped) = connect(d, host.clone(), serial, keys, UNKNOWN, || {}).await;
            assert_eq!(stopped.error, Some(SshError::HostKeyChanged));
            assert!(stopped.asked.is_empty());
            assert_eq!(stopped.reached, if at_jump { vec![] } else { vec![true] });
            assert_eq!(login.failure(stopped.error.as_ref()), "changed");
            assert_eq!(login.on_jump(), at_jump);
            let known = shown(if at_jump { 1 } else { 2 }).fingerprint();
            let new = shown(keys[usize::from(!at_jump)]).fingerprint();
            assert_eq!(login.change(), Some((known, new)));
        }
        assert_eq!(pins(&p), kept);

        // Clearing it only removes the record of that hop.
        let (login, _) = connect(d, host.clone(), 6, [3, 2], UNKNOWN, || {}).await;
        let old = shown(1).fingerprint();
        let flag = AtomicBool::new(false);
        let cleared = login.clear_fingerprint(6, false, &old, &flag).await;
        assert_eq!(cleared, Err("stale"));
        login.clear_fingerprint(6, true, &old, &flag).await.unwrap();
        assert_eq!(
            pins(&p),
            json!({"10.0.0.2:2201": shown(2).fingerprint()})
        );
    });
}

#[test]
fn what_the_files_say_of_a_key_only_counts_for_the_hop_that_showed_it() {
    use HostStatus::*;
    let p = profile();
    run(p.writable(), async |d| {
        let host = resolve(d, "app").await;
        for (serial, status, asked, reached, code, at_jump) in [
            (
                1,
                [Matches, Matches],
                vec![],
                vec![true, false],
                None,
                false,
            ),
            (
                2,
                [Matches, Changed],
                vec![],
                vec![true],
                Some("changed"),
                false,
            ),
            (3, [Changed, Matches], vec![], vec![], Some("changed"), true),
            (4, [Revoked, Matches], vec![], vec![], Some("revoked"), true),
            (
                5,
                [Matches, Revoked],
                vec![],
                vec![true],
                Some("revoked"),
                false,
            ),
            (
                6,
                [Matches, Unknown],
                vec![false],
                vec![true, false],
                None,
                false,
            ),
        ] {
            let (login, seen) = connect(d, host.clone(), serial, [1, 2], status, || {}).await;
            assert_eq!((seen.asked, seen.reached), (asked, reached), "{serial}");
            if let Some(code) = code {
                assert_eq!(login.failure(seen.error.as_ref()), code, "{serial}");
            }
            assert_eq!(login.on_jump(), at_jump, "{serial}");
        }
        assert_eq!(
            pins(&p),
            json!({"10.0.0.2:2201": shown(2).fingerprint()})
        );
    });
}

#[test]
fn a_hop_is_as_strict_as_its_own_section_says() {
    for (app, gw, asked, reached) in [
        (" StrictHostKeyChecking accept-new", "", vec![true], 2),
        ("", " StrictHostKeyChecking accept-new", vec![false], 2),
        (" StrictHostKeyChecking yes", "", vec![true], 1),
        ("", " StrictHostKeyChecking yes", vec![], 0),
    ] {
        let p = profile();
        fs::write(p.ssh.join("config"), text(app, gw)).unwrap();
        run(p.writable(), async |d| {
            let host = resolve(d, "app").await;
            let (login, seen) = connect(d, host, 1, [1, 2], UNKNOWN, || {}).await;
            assert_eq!(
                (&seen.asked, seen.reached.len()),
                (&asked, reached),
                "{app}{gw}"
            );
            if reached < 2 {
                assert_eq!(login.failure(seen.error.as_ref()), "unverified");
                assert_eq!(login.on_jump(), reached == 0);
            }
        });
    }
}

#[test]
fn a_change_between_the_hops_stops_before_the_target() {
    let gone = text("", "").split("\nHost gw").next().unwrap().to_owned();
    for (what, next) in [
        ("the jump host", text("", " Port 23")),
        ("the host", text(" LogLevel QUIET", "")),
        ("no jump host", text("", "").replace(" ProxyJump gw", "")),
        (
            "another one",
            text("", "").replace("ProxyJump gw", "ProxyJump gw,app"),
        ),
        ("no entry for it", gone + "\n"),
        ("a jump host of its own", text("", " ProxyJump more")),
    ] {
        let p = profile();
        let path = p.ssh.join("config");
        run(p.writable(), async |d| {
            let old = resolve(d, "app").await;
            let config = old.config.clone().unwrap();
            let write = move || {
                fs::write(path, next).unwrap();
                reported(|| config.valid());
            };
            let (login, seen) = connect(d, old.clone(), 1, [1, 2], UNKNOWN, write).await;
            assert_eq!(seen.reached, [true], "{what}");
            assert_eq!(login.failure(seen.error.as_ref()), "conflict", "{what}");
            // Nor does it start again by the old one.
            let again = loop {
                match d.catalog.reconnect(&old).await.err() {
                    Some("busy") => tokio::time::sleep(Duration::from_millis(20)).await,
                    code => break code,
                }
            };
            assert_eq!(again, Some("conflict"), "{what}");
        });
    }
}

#[test]
fn files_beside_the_configuration_do_not_end_a_login() {
    let p = profile();
    run(p.writable(), async |d| {
        let host = resolve(d, "app").await;
        let config = host.config.clone().unwrap();
        let home = p.home.clone();
        let write = move || {
            fs::write(home.join(".history"), "one\n").unwrap();
            fs::write(home.join("new"), "x").unwrap();
            fs::rename(home.join("new"), home.join(".history")).unwrap();
            // Long enough for a report that takes its time.
            std::thread::sleep(Duration::from_millis(200));
        };
        let (login, seen) = connect(d, host, 1, [1, 2], UNKNOWN, write).await;
        assert_eq!(seen.reached, [true, false]);
        assert_eq!(seen.error, Some(SshError::Cancelled));
        assert!(config.valid() && !login.invalidated());
    });
}

#[test]
fn a_jump_host_that_changed_its_place_is_another_way() {
    let p = profile();
    run(p.writable(), async |d| {
        let old = resolve(d, "app").await;
        fs::write(
            p.ssh.join("config"),
            text("", "").replace("10.0.0.1", "10.9.9.9"),
        )
        .unwrap();
        let config = old.config.clone().unwrap();
        reported(|| config.valid());
        let new = loop {
            let new = resolve(d, "app").await;
            if new.card["revision"] != old.card["revision"] {
                break new;
            }
        };
        let place = |host: &Host| host.target.jump.as_ref().unwrap().endpoint.address.clone();
        assert_eq!(
            (place(&old), place(&new)),
            ("10.0.0.1".into(), "10.9.9.9".into())
        );
        assert_eq!(old.target.host.endpoint, new.target.host.endpoint);
        assert!(!old.same_route(&new));
        assert!(d.catalog.directory().borrow().changed(&old));
        assert!(!d.catalog.directory().borrow().changed(&new));
        assert_ne!(old.card["route"], new.card["route"]);
    });
}

#[test]
fn the_mismatching_hop_keeps_its_user_file_location_without_an_editable_pin() {
    let profile = profile();
    run(profile.writable(), async |desktop| {
        let host = resolve(desktop, "app").await;
        for (i, hop) in HOPS.into_iter().enumerate() {
            let serial = 1 + i as u64;
            let login = Login::new(
                desktop.port.clone(),
                host.clone(),
                serial,
                desktop.catalog.clone(),
                Default::default(),
                |_, _| {},
            );
            let port = login.port().unwrap();
            let op = OperationId {
                instance: desktop.port.instance(),
                serial,
            };
            let link = Box::new(move |opening: moke_kernel::session::Opening| {
                let work = async move {
                    opening.platform.before_dial(hop).await?;
                    let settings = opening.platform.local_ssh(hop)?.unwrap();
                    (settings.report)(LocalEvent::Host(Lookup {
                        status: HostStatus::Changed,
                        unsupported_ca: false,
                        conflict: Some(moke_ssh::known_hosts::RecordLocation { file: 0, line: 4 }),
                    }));
                    Err(SshError::HostKeyChanged.into())
                };
                Box::pin(work) as _
            });
            desktop.register(login.clone());
            let result = port
                .open_session(op, seed(&login), Membership::Absent, link)
                .await
                .unwrap();
            assert_eq!(result, moke_kernel::control::Admission::Accepted);
            let session = port.session(op).await.unwrap().unwrap();
            let mut after = 0;
            loop {
                let snapshot = session.next(after).await.unwrap();
                if snapshot.stage.terminal() {
                    login.closed(snapshot.failure.as_ref());
                    break;
                }
                after = snapshot.through;
            }
            assert_eq!(login.change(), None);
            let detail = login.detail().unwrap();
            assert!(
                detail.contains(&format!("line 4 of ~/.ssh/{}-known", KEYS[i])),
                "{detail}"
            );
            desktop.unregister(serial);
            port.dispose(op).await.unwrap();
        }
    });
}
