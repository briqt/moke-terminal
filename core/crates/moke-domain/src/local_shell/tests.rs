// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{ShellId::*, *};

fn scan(p: &mut Preferences, ids: &[ShellId]) -> Catalog {
    merge(
        p,
        ids.iter().map(|id| (id.clone(), "test.exe".into())),
        |_| None,
    )
}

#[test]
fn stable_precedes_preview_and_missing_defaults_are_not_rewritten() {
    let mut p = Preferences::default();
    let c = scan(
        &mut p,
        &[Preview, Cmd, PowerShell, WindowsPowerShell, PowerShell],
    );
    assert_eq!(c.automatic, Some(PowerShell));
    assert_eq!(c.shells.len(), 4);
    p.known[0].rename = Some("custom".into());
    p.default = Target::Local(PowerShell);
    let c = scan(&mut p, &[Preview, Cmd, WindowsPowerShell]);
    assert_eq!(
        c.select(&p.default, None, |_| false),
        Some(Selection {
            target: Target::Local(WindowsPowerShell),
            missing: Some(p.default.clone())
        })
    );
    assert_eq!(c.menu(&Target::Auto, &[]).len(), 3);
    assert_eq!(c.shells.len(), 4);
    let c = scan(&mut p, &[PowerShell]);
    assert_eq!(c.shells[0].name.as_deref(), Some("custom"));
    assert_eq!(c.select(&p.default, None, |_| false).unwrap().missing, None);
    assert_eq!(scan(&mut p, &[Preview, Cmd]).automatic, Some(Cmd));
}

#[test]
fn reinstallation_takes_priority_over_a_reused_registration() {
    let wsl = |n: &str, g: &str| ShellId::distribution(n.into(), g.into(), 1).unwrap();
    let mut p = Preferences::default();
    let old = wsl("One", "A");
    scan(&mut p, std::slice::from_ref(&old));
    p.default = Target::Local(old);
    p.known[0].rename = Some("mine".into());
    p.known[0].hidden = Some(true);
    scan(&mut p, &[]);
    let c = scan(&mut p, &[wsl("Two", "A"), wsl("One", "B"), Cmd]);
    assert_eq!(p.default, Target::Local(wsl("One", "B")));
    assert_eq!(
        c.menu(&p.default, &[]),
        vec![Target::Local(Cmd), Target::Local(wsl("Two", "A"))]
    );
    let c = scan(&mut p, &[wsl("Three", "B")]);
    assert_eq!(p.default, Target::Local(wsl("Three", "B")));
    assert_eq!(
        c.available(&wsl("Three", "B")).unwrap().name.as_deref(),
        Some("mine")
    );
    for (n, s) in [
        ("Docker-desktop-data", 1),
        ("rancher-desktop", 1),
        ("Four", 0),
    ] {
        assert!(ShellId::distribution(n.into(), "C".into(), s).is_none());
    }
}

#[test]
fn remote_failure_differs_from_deletion_and_external_opens_are_local() {
    let id = ShellId::distribution("D".into(), "id".into(), 1).unwrap();
    let c = scan(&mut Preferences::default(), &[Cmd, id.clone()]);
    for t in [Target::Host("1".into()), Target::SshConfig("alias".into())] {
        assert_eq!(c.select(&t, None, |_| true).unwrap().target, t);
        assert_eq!(
            c.select(&t, None, |_| false).unwrap().missing,
            Some(t.clone())
        );
        assert_eq!(c.menu(&t, &[Target::Host("2".into())])[2], t);
        assert_eq!(
            c.select(&t, Some(r"D:\"), |_| panic!()).unwrap(),
            Selection {
                target: Target::Local(Cmd),
                missing: None
            }
        );
    }
    let path = r"\\wsl$\D\home\中 文";
    assert_eq!(
        c.select(&Target::Auto, Some(path), |_| false)
            .unwrap()
            .target,
        Target::Local(id.clone())
    );
    let shell = c.available(&id).unwrap();
    assert_eq!(
        shell.windows_args(Some(path), false),
        ["-d", "D", "--cd", "/home/中 文"]
    );
    assert_eq!(shell.windows_args(None, false)[3], "~");
    let mut cmd = c.available(&Cmd).unwrap().clone();
    assert_eq!(
        cmd.directory_candidate(Platform::Windows, Start::Split(Some("/home"))),
        None
    );
    cmd.directory = Some(r"C:\work".into());
    let current = Some(r"D:\");
    assert_eq!(
        cmd.directory_candidate(
            Platform::Windows,
            Start::Tab {
                current,
                at_home: false
            }
        ),
        cmd.directory
    );
    for start in [Start::Split(current), Start::External(r"D:\")] {
        assert_eq!(
            cmd.directory_candidate(Platform::Windows, start).as_deref(),
            current
        );
    }
}

#[test]
fn unix_aliases_are_deduplicated_without_storing_the_real_path() {
    let mut p = Preferences::default();
    for version in [3, 4] {
        let files = unix_candidates(
            [("/bin/bash".into(), 1)],
            [
                ("/usr/bin/bash".into(), 1),
                ("/opt/bin/fish".into(), version),
                ("/bin/screen".into(), 5),
            ],
        );
        let c = merge(&mut p, files, |_| None);
        assert_eq!(c.automatic, Some(Unix("/bin/bash".into())));
        assert_eq!(c.shells.len(), 2);
        assert!(c.shells[1].hidden);
        assert_eq!(c.shells[1].id, Unix("/opt/bin/fish".into()));
    }
}

#[test]
fn scanning_preserves_newer_registration_fields() {
    let mut p: Preferences = serde_json::from_str(
        r#"{
        "default":{"local":{"wsl":{"name":"D","guid":"A","future":1}}},
        "known":[{"id":{"wsl":{"name":"D","guid":"A","future":2}}}]
    }"#,
    )
    .unwrap();
    let found = ShellId::distribution("D".into(), "B".into(), 1).unwrap();
    let c = scan(&mut p, &[Cmd, found]);
    let stored = serde_json::to_value(&p).unwrap();
    assert_eq!(stored["default"]["local"]["wsl"]["future"], 1);
    assert_eq!(stored["known"][1]["id"]["wsl"]["future"], 2);
    assert_eq!(stored["known"][1]["id"]["wsl"]["guid"], "B");
    assert_eq!(
        c.menu(&p.default, &[])[0],
        Target::Local(c.shells[1].id.clone())
    );
}

#[test]
fn unknown_targets_and_identities_round_trip_without_becoming_launchable() {
    use serde_json::json;
    for target in [
        json!("future"),
        json!({"tunnel":{"name":"a"}}),
        json!({"local":{"container":[4]}}),
    ] {
        let known = json!([{"id":{"container":[4]},"rename":"x"},{"id":"other"}]);
        let mut p: Preferences =
            serde_json::from_value(json!({"default":target,"known":known})).unwrap();
        let c = scan(&mut p, &[Preview, WindowsPowerShell]);
        assert_eq!(c.shells.len(), 2);
        let auto = Target::Local(WindowsPowerShell);
        assert_eq!(
            c.select(&p.default, None, |_| panic!()).unwrap().target,
            auto
        );
        assert_eq!(c.menu(&p.default, &[])[0], auto);
        let out = serde_json::to_value(&p).unwrap();
        assert_eq!(out["default"], target);
        assert_eq!(
            &out["known"].as_array().unwrap()[2..],
            known.as_array().unwrap()
        );
    }
}

#[test]
fn automatic_menu_prefers_stable_and_exposes_localizable_metadata() {
    let c = scan(
        &mut Preferences::default(),
        &[Preview, WindowsPowerShell, Cmd, GitBash, Msys2],
    );
    assert_eq!(
        c.menu(&Target::Auto, &[])[0],
        Target::Local(WindowsPowerShell)
    );
    for s in &c.shells {
        assert!(s.name.is_none());
        assert_eq!(
            s.supports_clean_start(),
            matches!(s.id, Preview | WindowsPowerShell | GitBash)
        );
    }
    assert_eq!(
        c.available(&GitBash).unwrap().windows_args(None, false),
        ["--login", "-i"]
    );
    assert_eq!(
        c.available(&Msys2)
            .unwrap()
            .windows_args(None, false)
            .last()
            .unwrap(),
        "-ucrt64"
    );
}

#[test]
fn a_shell_names_the_program_it_runs() {
    let shell = |id, program: Option<&str>, arguments: Option<&str>| Shell {
        id,
        name: None,
        icon: String::new(),
        hidden: false,
        program: program.map(Into::into),
        raw_arguments: arguments.map(Into::into),
        directory: None,
    };
    let ubuntu = ShellId::distribution("Ubuntu".into(), "A".into(), 1).unwrap();
    let manual = || Manual("m".into());
    for (shell, command) in [
        (
            shell(
                PowerShell,
                Some(r"C:\Program Files\PowerShell\7\pwsh.exe"),
                None,
            ),
            "pwsh.exe",
        ),
        (
            shell(ubuntu, Some(r"C:\Windows\System32\wsl.exe"), None),
            "wsl.exe -d Ubuntu",
        ),
        (
            shell(Msys2, Some(r"C:\Windows\System32\cmd.exe"), None),
            "msys2_shell.cmd",
        ),
        (
            shell(manual(), Some(r"D:\tools\x.exe"), Some(" --login ")),
            "x.exe --login",
        ),
        (shell(manual(), Some("/usr/bin/fish"), Some(" ")), "fish"),
        (shell(Cmd, None, None), ""),
    ] {
        assert_eq!(shell.command(), command);
    }
}

#[test]
fn directory_syntax_depends_on_platform_and_command() {
    let id = ShellId::distribution("D".into(), "A".into(), 1).unwrap();
    let c = scan(&mut Preferences::default(), &[Cmd, id.clone()]);
    let unc = r"\\server\share\dir";
    for shell in &c.shells {
        for start in [
            Start::External(unc),
            Start::Split(Some(unc)),
            Start::Tab {
                current: Some(unc),
                at_home: false,
            },
        ] {
            assert!(
                shell
                    .directory_candidate(Platform::Windows, start)
                    .is_none()
            );
        }
    }
    assert_eq!(
        c.available(&id).unwrap().windows_args(Some(unc), false)[3],
        "~"
    );
    let mut m = c.available(&Cmd).unwrap().clone();
    m.id = ShellId::Manual("a".into());
    m.directory = Some("/home/work".into());
    assert_eq!(
        m.directory_candidate(Platform::Unix, Start::Window),
        m.directory
    );
    assert_eq!(
        m.directory_candidate(Platform::Windows, Start::Window),
        None
    );
}
