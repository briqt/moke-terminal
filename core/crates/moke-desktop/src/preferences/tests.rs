// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

#[test]
fn only_supported_fields_and_current_shells_can_change_settings() {
    let mut data = Settings::default();
    let default = read(&data);
    assert_eq!(default["font"], 21);
    assert_eq!(default["sidebarWidth"], 248);
    assert_eq!(default["filesWidth"], 340);
    assert_eq!(default["filesOpen"], false);
    assert_eq!(default["confirmClose"], true);
    assert_eq!(default["tmuxScroll"], true);
    assert_eq!(default["restoreWindow"], true);
    assert_eq!(default["terminalTransparent"], false);
    assert_eq!(default["terminalOpacity"], 30);
    let invalid =
        |value: &Value| Patch::new(value, |_| panic!("must validate before lookup")).err();
    for bad in [
        json!({"font":11}),
        json!({"font":73}),
        json!({"font":12.1}),
        json!({"terminalOpacity":9}),
        json!({"terminalOpacity":101}),
        json!({"sidebarWidth":199}),
        json!({"sidebarWidth":361}),
        json!({"filesWidth":279}),
        json!({"filesWidth":561}),
        json!({"filesOpen":1}),
        json!({"confirmClose":0}),
        json!({"restoreWindow":1}),
        json!({"newTabAtHome":"false"}),
        json!({"theme":"other","defaultShell":"entry"}),
        json!({"drawingSurface":true}),
        json!([]),
    ] {
        assert_eq!(invalid(&bad), Some("invalid"), "{bad}");
    }
    let unix = ShellId::Unix("/bin/sh".into());
    assert_ne!(
        identity(&unix),
        identity(&ShellId::Unix("/bin/other".into()))
    );
    let change =
        json!({"defaultShell":identity(&unix),"font":0,"theme":"dark","copyOnSelect":true});
    assert_eq!(
        Patch::new(&change, |id| default_id(None, id)).err(),
        Some("missing")
    );
    let patch = Patch::new(&change, |_| Ok(unix)).unwrap();
    data.appearance.insert("future".into(), json!(8));
    data.terminal.confirm_close = false;
    patch.apply(&mut data, &mut Default::default());
    let view = read(&data);
    assert_eq!(view["defaultShell"], "unix:/bin/sh");
    assert_eq!(view["font"], 21);
    assert_eq!(view["copyOnSelect"], true);
    assert_eq!(view["theme"], "dark");
    assert_eq!(view["confirmClose"], false);
    assert_eq!(data.appearance["future"], 8);
    Patch::new(&json!({"defaultShell":null}), |_| unreachable!())
        .unwrap()
        .apply(&mut data, &mut Default::default());
    assert!(read(&data)["defaultShell"].is_null());
}

#[cfg(unix)]
#[test]
fn saved_geometry_round_trips_without_enabling_windows_surfaces() {
    let mut data = Settings::default();
    let frame = json!({"x":-750,"y":90,"width":1030,"height":590,"maximized":true});
    Patch::new(
        &json!({"window":frame,"collapsed":true,"sidebarWidth":310,"filesWidth":420,"filesOpen":true}),
        |_| unreachable!(),
    )
    .unwrap()
    .apply(&mut data, &mut Default::default());
    let view = read(&data);
    assert_eq!(view["window"], frame);
    assert_eq!(view["sidebarWidth"], 310);
    assert_eq!(view["filesWidth"], 420);
    assert_eq!(view["filesOpen"], true);
    assert_eq!(view["collapsed"], true);
    assert!(view.get("drawingSurface").is_none());
    let mut invalid = frame;
    invalid["width"] = 0.into();
    assert!(Patch::new(&json!({"window":invalid}), |_| unreachable!()).is_err());
}

#[test]
fn two_writers_preserve_unknown_data_and_explicitly_reset_bad_fields() {
    use std::fs;
    let (root, path, write) = writers();
    let seed = json!({"extraField":7,"terminal":{"confirmClose":"unknown","unrelated":true},
        "appearance":{"other":3},"shells":{"manual":[{"future":true}]}});
    fs::write(&path, seed.to_string()).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    write(true, json!({"font":28})).unwrap();
    let before = fs::read(&path).unwrap();
    assert_eq!(
        write(false, json!({"theme":"light","font":90})),
        Err("invalid")
    );
    assert_eq!(fs::read(&path).unwrap(), before);
    let read = || serde_json::from_slice::<Value>(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(read()["terminal"]["confirmClose"], "unknown");
    let saved = write(false, json!({"theme":"dark","confirmClose":true})).unwrap();
    assert_eq!(saved["font"], 28);
    let doc = read();
    assert_eq!(doc["extraField"], 7);
    assert_eq!(doc["terminal"]["unrelated"], true);
    assert_eq!(doc["appearance"]["other"], 3);
    assert_eq!(doc["shells"]["manual"], seed["shells"]["manual"]);
    fs::write(&path, "[]").unwrap();
    assert!(write(true, json!({"font":30})).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"[]");
    drop(write);
    fs::remove_dir_all(root).unwrap();
    assert_eq!(doc["terminal"]["confirmClose"], true);
}

fn writers() -> (
    std::path::PathBuf,
    std::path::PathBuf,
    impl Fn(bool, Value) -> Result<Value, &'static str>,
) {
    use std::fs;
    let root = std::env::temp_dir().join(crate::new_id().unwrap());
    fs::create_dir(&root).unwrap();
    #[cfg(windows)]
    let (path, write) = {
        use crate::windows::storage::Storage;
        let a = Storage::open_profile(&root).unwrap();
        let b = Storage::open_profile(&root).unwrap();
        let write = move |which: bool, patch: Value| {
            let edit = Patch::new(&patch, |_| Err("missing"))?;
            let store = if which { &a } else { &b };
            let loaded = store.apply_patch(edit).map_err(|_| "write")?;
            Ok::<_, &str>(read(&loaded.settings))
        };
        (root.join(".moke/settings.json"), write)
    };
    #[cfg(unix)]
    let (path, write) = {
        use crate::unix::preferences::Preferences;
        let p = root.join("config");
        let a = Preferences::open_directory(&p).unwrap();
        let b = Preferences::open_directory(&p).unwrap();
        (p.join("settings.json"), move |which: bool, patch: Value| {
            let store = if which { &a } else { &b };
            store.set(&patch, None)
        })
    };
    (root, path, write)
}

#[test]
fn resetting_the_default_shell_replaces_only_the_requested_bad_value() {
    use std::fs;
    let (root, path, write) = writers();
    for bad in [
        json!("unknown"),
        json!({"default":42,"other":7}),
        json!({"default":{"future":true},"other":7}),
    ] {
        let seed = json!({"shells":bad,"terminal":"future","other":9});
        fs::write(&path, seed.to_string()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        }
        write(true, json!({"font":24})).unwrap();
        let disk = || serde_json::from_slice::<Value>(&fs::read(&path).unwrap()).unwrap();
        let preserved = disk();
        if bad.is_object() {
            assert_eq!(preserved["shells"]["default"], bad["default"]);
        } else {
            assert_eq!(preserved["shells"], bad);
        }
        let view = write(false, json!({"defaultShell":null})).unwrap();
        assert!(view["defaultShell"].is_null());
        let reset = disk();
        assert_eq!(reset["shells"]["default"], "auto");
        if bad.is_object() {
            assert_eq!(reset["shells"]["other"], 7);
        }
        assert_eq!(reset["other"], 9);
        assert_eq!(reset["terminal"], "future");
        write(true, json!({"confirmClose":true})).unwrap();
        assert_eq!(disk()["terminal"]["confirmClose"], true);
    }
    drop(write);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_dark_only_choice_preserves_the_light_scheme() {
    let mut s = Settings::default();
    let defaults = read(&s);
    assert_eq!(
        terminal_colors(&defaults, true, true),
        (colors::palette("default", ""), true)
    );
    assert_eq!(
        terminal_colors(&defaults, false, false),
        (colors::palette("default_light", ""), false)
    );
    for patch in [
        json!({"schemeDark":"dracula","schemeLight":"alucard","highContrast":true}),
        json!({"schemeDark":"xterm"}),
    ] {
        Patch::new(&patch, |_| unreachable!())
            .unwrap()
            .apply(&mut s, &mut Default::default());
    }
    let current = read(&s);
    assert_eq!(
        terminal_colors(&current, false, false),
        (colors::palette("alucard", ""), true)
    );
    assert_eq!(
        terminal_colors(&current, true, false),
        (colors::palette("xterm", ""), true)
    );
    for invalid in [
        json!({"schemeDark":"alucard"}),
        json!({"schemeLight":"nord"}),
        json!({"schemeDark":"missing"}),
        json!({"highContrast":"system"}),
    ] {
        assert!(Patch::new(&invalid, |_| unreachable!()).is_err());
    }
    s.appearance.insert("schemeLight".into(), "future".into());
    assert_eq!(read(&s)["schemeLight"], "default_light");
}

#[test]
fn a_damaged_value_falls_back_alone() {
    let read = |doc: Value| read(&document::Opaque::decode(doc).0);
    let default = read(json!({}));
    let view = read(json!({
        "appearance": {"theme":"dark","font":"big","sidebarWidth":1e300,"schemeDark":7},
        "terminal": {"copyOnSelect":true,"tmuxScroll":"no","confirmClose":[]},
        "updates": {"checkUpdates":false,"previewUpdates":"yes",
            "updateCheck":{"at":1_798_600_000_000_u64,"tag":""}},
    }));
    let kept = [
        ("theme", json!("dark")),
        ("copyOnSelect", true.into()),
        ("checkUpdates", false.into()),
    ];
    for (key, value) in view.as_object().unwrap() {
        let kept = kept.iter().find(|(name, _)| name == key);
        assert_eq!(value, kept.map_or(&default[key], |(_, kept)| kept), "{key}");
    }
    // The same for a whole part.
    for part in ["appearance", "terminal", "updates", "shells"] {
        for bad in [json!(5), json!([]), Value::Null] {
            let mut doc = json!({"appearance":{"theme":"dark"},"terminal":{"copyOnSelect":true}});
            doc[part] = bad;
            let view = read(doc);
            assert_eq!(view["theme"] == "dark", part != "appearance", "{part}");
            assert_eq!(view["copyOnSelect"] == true, part != "terminal", "{part}");
        }
    }
}

#[test]
fn update_checks_are_on_and_keep_what_they_found() {
    let mut s = Settings::default();
    let first = read(&s);
    assert_eq!(first["checkUpdates"], true);
    // Nothing was chosen, so the window goes by its own version.
    assert_eq!(first["previewUpdates"], Value::Null);
    assert_eq!(first["updateCheck"], json!({"at":0,"tag":""}));
    assert!(serde_json::to_value(&s).unwrap().get("updates").is_none());
    let found = json!({"at":1_798_600_000_u64,"tag":"v1.2.0"});
    let patch = json!({"checkUpdates":false,"previewUpdates":false,"updateCheck":found});
    Patch::new(&patch, |_| unreachable!())
        .unwrap()
        .apply(&mut s, &mut Default::default());
    let saved: Settings =
        serde_json::from_value(serde_json::to_value(&s).unwrap()).expect("settings");
    let now = read(&saved);
    for key in ["checkUpdates", "previewUpdates", "updateCheck"] {
        assert_eq!(now[key], patch[key], "{key}");
    }
    for invalid in [
        json!({"checkUpdates":1}),
        json!({"previewUpdates":Value::Null}),
        json!({"updateCheck":{"at":-1,"tag":""}}),
        json!({"updateCheck":{"at":1}}),
        // Milliseconds by mistake.
        json!({"updateCheck":{"at":1_798_600_000_000_u64,"tag":""}}),
        json!({"updateCheck":{"at":u64::MAX,"tag":""}}),
        json!({"updateCheck":{"at":1,"tag":"v".repeat(65)}}),
    ] {
        assert!(
            Patch::new(&invalid, |_| unreachable!()).is_err(),
            "{invalid}"
        );
    }
}

#[test]
fn remote_default_roundtrip_and_reset_do_not_require_a_shell() {
    let mut settings = Settings::default();
    for value in [
        json!({"host":"id"}),
        json!({"sshConfig":"build"}),
        Value::Null,
    ] {
        Patch::new(&json!({"defaultShell":value}), |_| unreachable!())
            .unwrap()
            .apply(&mut settings, &mut Default::default());
        assert_eq!(read(&settings)["defaultShell"], value);
    }
    assert_eq!(read(&settings)["defaultHostName"], "");
    let name = json!({"defaultHostName":"web-01"});
    Patch::new(&name, |_| unreachable!())
        .unwrap()
        .apply(&mut settings, &mut Default::default());
    assert_eq!(read(&settings)["defaultHostName"], "web-01");
    assert!(Patch::new(&json!({"defaultHostName":"a\nb"}), |_| unreachable!()).is_err());
}

#[test]
fn host_menu_starts_with_every_visible_launchable_host() {
    let mut settings = Settings::default();
    let mut list = json!({"hosts":[],"config":[
        {"id":"h","name":"hidden","mode":"native","hidden":true},
        {"id":"l","name":"local","mode":"local"},
        {"id":"b","name":"blocked","mode":"blocked"}
    ]});
    settings.touch_config("h", 100);
    settings.shells.default = Target::SshConfig("hidden".into());
    settings.host_menu(&mut list);
    assert_eq!(list["menuAdd"], true);
    assert_eq!(list["menu"], json!([]));

    list["config"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"c","name":"build","mode":"native"}));
    settings.host_menu(&mut list);
    assert_eq!(list["menu"], json!([{"sshConfig":"build"}]));
    assert_eq!(list["menuAdd"], false);
    list["hosts"] = json!([{"id":"a","name":"build","address":"a.invalid"},
                           {"id":"b","name":"","address":"b.invalid"}]);
    settings.host_menu(&mut list);
    assert_eq!(
        list["menu"],
        json!([{"host":"a"},{"host":"b"},{"sshConfig":"build"}])
    );
    assert_eq!(list["hosts"][0]["menuShowAddress"], true);
    assert_eq!(list["config"][3]["menuShowAddress"], true);
    assert_ne!(list["hosts"][1]["menuShowAddress"], true);
    list["config"][3]["hidden"] = true.into();
    settings.host_menu(&mut list);
    assert_ne!(list["hosts"][0]["menuShowAddress"], true);
}

#[test]
fn host_menu_orders_imports_and_connections_without_changing_last_connection() {
    let mut settings = Settings::default();
    settings.touch_config("alias-id", 90);
    settings.touch_config("gone", 120);
    settings.touch_config("alias-id", 70);
    let mut list = json!({
        "hosts":[{"id":"one","last":40,"importedAt":110},{"id":"two","last":100,"importedAt":60},{"id":"never","last":0}],
        "config":[{"id":"alias-id","name":"alias","mode":"native","aliases":["other"]}]
    });
    settings.shells.default = Target::Host("never".into());
    settings.host_menu(&mut list);
    assert_eq!(
        list["menu"],
        json!([{"host":"never"},{"host":"one"},{"host":"two"},{"sshConfig":"alias"}])
    );
    settings.shells.default = Target::SshConfig("other".into());
    settings.host_menu(&mut list);
    assert_eq!(list["config"][0]["last"], 90);
    assert_eq!(list["hosts"][0]["last"], 40);
    assert_eq!(list["default"], json!({"sshConfig":"alias"}));
    assert_eq!(
        list["menu"],
        json!([{"sshConfig":"alias"},{"host":"one"},{"host":"two"},{"host":"never"}])
    );
    list["config"][0]["aliases"] = json!([]);
    list["hosts"][1]["aliases"] = json!(["other"]);
    settings.host_menu(&mut list);
    assert_eq!(list["default"], json!({"host":"two"}));
    assert_eq!(list["menu"].as_array().unwrap().len(), 4);
}

#[test]
fn host_menu_limits_the_list_and_keeps_unvisited_hosts_in_listing_order() {
    let mut settings = Settings::default();
    let saved: Vec<_> = (1..=6).map(|i| json!({"id":i.to_string()})).collect();
    let mut list = json!({"hosts":saved,"config":[
        {"id":"a","name":"first","mode":"native"},
        {"id":"b","name":"second","mode":"native"}
    ]});
    settings.host_menu(&mut list);
    let eight = json!([{"host":"1"},{"host":"2"},{"host":"3"},{"host":"4"},
        {"host":"5"},{"host":"6"},{"sshConfig":"first"},{"sshConfig":"second"}]);
    assert_eq!(list["menu"], eight);
    list["config"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"c","name":"third","mode":"native"}));
    settings.host_menu(&mut list);
    assert_eq!(list["menu"], eight);
    assert_eq!(list["menuAdd"], false);
    assert!(list.get("menuSaved").is_none() && list.get("menuConfig").is_none());

    list["config"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"d","name":"fourth","mode":"native"}));
    settings.touch_config("c", 30);
    list["hosts"][4]["importedAt"] = 60.into();
    settings.shells.default = Target::SshConfig("fourth".into());
    settings.host_menu(&mut list);
    assert_eq!(
        list["menu"],
        json!([{"sshConfig":"fourth"},{"host":"5"},{"sshConfig":"third"},
        {"host":"1"},{"host":"2"},{"host":"3"},{"host":"4"},{"host":"6"}])
    );
    settings.shells.default = Target::SshConfig("third".into());
    settings.host_menu(&mut list);
    assert_eq!(
        list["menu"],
        json!([{"sshConfig":"third"},{"host":"5"},{"host":"1"},
        {"host":"2"},{"host":"3"},{"host":"4"},{"host":"6"},{"sshConfig":"first"}])
    );
}

#[test]
fn local_ssh_uses_the_same_menu_and_default_as_other_configured_hosts() {
    let mut settings = Settings::default();
    let mut list = json!({"hosts":[],"config":[
        {"id":"a","name":"direct","mode":"native"},
        {"id":"b","name":"client","mode":"local","localSsh":true},
        {"id":"c","name":"blocked","mode":"blocked","localSsh":true},
        {"id":"d","name":"hidden","mode":"local","localSsh":true,"hidden":true}
    ]});
    settings.shells.default = Target::SshConfig("client".into());
    settings.host_menu(&mut list);
    assert_eq!(
        list["menu"],
        json!([{"sshConfig":"client"},{"sshConfig":"direct"}])
    );
    assert_eq!(list["default"], json!({"sshConfig":"client"}));
    assert_eq!(list["menuAdd"], false);
}
