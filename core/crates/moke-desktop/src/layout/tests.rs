// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

fn measured(tree: &Layout) -> Value {
    json!({"tree":tree,"bounds":[10,20,811,421],"scale":1.0,"cell":[8,16],"chrome":[0,0]})
}

#[test]
fn a_preview_can_be_committed_only_against_the_measured_revision() {
    let mut w = Workspace::restored(vec![Layout::single(15), Layout::single(12)]).unwrap();
    let initial = w.event_since(None).unwrap();
    let mut q = measured(&w.tabs()[1]);
    q["ask"] = "hit".into();
    q["source"] = initial["tabs"][0].clone();
    q["view"] = 15.into();
    q["drag"] = "tab".into();
    q["point"] = json!([810, 200]);
    let drop = query(&q);
    assert_eq!(
        drop,
        json!({"action":{"target":12,"zone":"right"},"highlight":[411,20,811,421]})
    );
    q["kind"] = "merge".into();
    q["revision"] = initial["revision"].clone();
    q["target"] = drop["action"]["target"].clone();
    q["side"] = drop["action"]["zone"].clone();
    let result = apply(&mut w, Some(12), &q).unwrap();
    assert_eq!(result["current"], 15);
    assert_eq!(result["revision"], 1);
    assert_eq!(w.tabs().len(), 1);
    assert_eq!(
        failure(apply(&mut w, Some(15), &q).unwrap_err()),
        json!({"code":"stale","revision":1})
    );
    q["tree"] = result["tabs"][0].clone();
    q["ask"] = "geometry".into();
    let geometry = query(&q);
    assert_eq!(geometry["panes"][1]["rect"], drop["highlight"]);
    assert_eq!(
        geometry["dividers"],
        json!([{"axis":"row","rect":[410,20,411,421]}])
    );
    q["ask"] = "neighbor".into();
    q["side"] = "left".into();
    assert_eq!(query(&q), json!({"view":12}));
    q["ask"] = "divider".into();
    q["point"] = json!([408, 212]);
    assert_eq!(query(&q), json!({"divider":0}));
    q["ask"] = "resize".into();
    q["divider"] = 0.into();
    q["delta"] = 37.into();
    let preview = query(&q);
    assert_eq!(preview["panes"][0]["rect"], json!([10, 20, 447, 421]));
    q["kind"] = "resize".into();
    q["revision"] = 1.into();
    q["tree"] = Value::Null;
    let changed = apply(&mut w, Some(15), &q).unwrap();
    q["tree"] = changed["tabs"][0].clone();
    q["ask"] = "geometry".into();
    assert_eq!(query(&q), preview);
    q["revision"] = 2.into();
    q["kind"] = "equalizePair".into();
    apply(&mut w, Some(15), &q).unwrap();
    assert_eq!(w.event_since(None).unwrap()["tabs"], result["tabs"]);
}

#[test]
fn malformed_or_unapproved_changes_do_not_consume_the_last_edit() {
    let mut w = Workspace::restored(vec![Layout::single(1).split(1, Side::Right, 2)]).unwrap();
    let mut args = measured(&w.tabs()[0]);
    args["revision"] = 0.into();
    args["kind"] = "adjust".into();
    args["side"] = "left".into();
    args["view"] = 1.into();
    apply(&mut w, Some(1), &args).unwrap();
    let before = w.event_since(None).unwrap();
    for bad in [
        json!({"kind":"move","target":0,"side":"right"}),
        json!({"kind":"merge","target":2,"side":"left"}),
        json!({"kind":"swap","target":1}),
        json!({"kind":"detach","at":3}),
        json!({"kind":"resize","divider":0,"delta":0.5}),
        json!({"kind":"equalizePair","divider":9}),
        json!({"kind":"equalize","view":99}),
        json!({"kind":"adjust","side":"center"}),
        json!({"kind":"zoom","enabled":1}),
        json!({"kind":"close"}),
        json!({"kind":"reopen"}),
        json!({"kind":"open"}),
        json!({"kind":"undo","revision":null}),
    ] {
        let mut request = args.clone();
        request["revision"] = 1.into();
        request
            .as_object_mut()
            .unwrap()
            .extend(bad.as_object().unwrap().clone());
        assert!(apply(&mut w, Some(1), &request).is_err(), "{request}");
        assert_eq!(w.event_since(None).unwrap(), before);
    }
    for (key, invalid) in [
        ("tree", json!({"root":{"pane":0}})),
        ("tree", json!({"root":{"pane":1},"zoom":1})),
        ("scale", json!(0)),
        ("bounds", json!([1, 2, 1, 5])),
        ("bounds", json!([0, 0, 1, 2, 3])),
        ("cell", json!([999999999, 1])),
        ("chrome", json!([2, -1])),
    ] {
        let mut request = args.clone();
        request["ask"] = "geometry".into();
        request[key] = invalid;
        assert_eq!(query(&request), json!({"code":"invalid"}), "{key}");
    }
    apply(&mut w, Some(1), &json!({"revision":1,"kind":"undo"})).unwrap();
    assert_eq!(w.tabs(), [Layout::single(1).split(1, Side::Right, 2)]);
}

#[test]
fn split_preview_and_open_use_the_same_space_and_zoom_rules() {
    let mut w = Workspace::restored(vec![Layout::single(100)]).unwrap();
    let mut args = measured(&w.tabs()[0]);
    args.as_object_mut().unwrap().extend(
        json!({
            "revision":0,"ask":"place","target":100,"side":"right","zone":"right",
            "view":200,"drag":"tab","source":Layout::single(200)
        })
        .as_object()
        .unwrap()
        .clone(),
    );
    args["bounds"] = json!([0, 0, 320, 300]);
    assert_eq!(query(&args)["code"], "noSpace");
    let (rev, c) = split_request(&args, 200).unwrap();
    assert_eq!(w.apply(rev, Some(100), c, &[]).unwrap_err(), Error::NoSpace);
    args["bounds"] = json!([0, 0, 321, 300]);
    let preview = query(&args);
    let (rev, c) = split_request(&args, 200).unwrap();
    let result = w.apply(rev, Some(100), c, &[]).unwrap();
    assert_eq!(result.current, Some(200));
    assert_eq!(preview["highlight"], json!([161, 0, 321, 300]));
    let zoom = apply(
        &mut w,
        Some(200),
        &json!({"revision":1,"kind":"zoom","view":100,"enabled":true}),
    )
    .unwrap();
    args["tree"] = zoom["tabs"][0].clone();
    args["ask"] = "geometry".into();
    assert_eq!(
        query(&args)["panes"],
        json!([{"view":100,"rect":[0,0,321,300]}])
    );
    args["ask"] = "neighbor".into();
    args["view"] = 100.into();
    assert_eq!(query(&args), json!({"view":200}));
}

#[test]
fn a_null_drag_source_means_the_same_tab() {
    let mut q = measured(&Layout::single(1).split(1, Side::Right, 2));
    q["ask"] = "hit".into();
    q["view"] = 1.into();
    q["drag"] = "pane".into();
    q["point"] = json!([606, 221]);
    let before = query(&q);
    assert_eq!(before["action"]["zone"], "center");
    q["source"] = Value::Null;
    q["previous"] = Value::Null;
    assert_eq!(query(&q), before);
}

#[test]
fn views_share_the_protocol_boundary_with_the_workspace() {
    let preview = crate::protocol::PREVIEW;
    for n in [0, 1, preview - 1, preview, u64::MAX] {
        let expected = n > 0 && n < preview;
        assert_eq!(id(&json!(n)).is_ok(), expected);
        let tree = Layout::single(n);
        let mut input = measured(&tree);
        input["ask"] = "geometry".into();
        assert_eq!(query(&input)["panes"].is_array(), expected);
        assert_eq!(Workspace::restored(vec![tree]).is_ok(), expected);
    }
}

#[test]
fn the_first_matching_session_follows_tab_order_and_includes_unplaced_rows() {
    let w = Workspace::restored(vec![
        Layout::single(4).split(4, Side::Right, 1),
        Layout::single(3),
    ])
    .unwrap();
    assert_eq!(ordered_views(&w, [1, 2, 3, 4].into()), [4, 1, 3, 2]);
}

#[test]
fn toolbar_bounds_follow_the_result_of_split_and_resize() {
    let one = Layout::single(1);
    let two = one.split(1, Side::Right, 2);
    let mut q = json!({"ask":"geometry","tree":two,"bounds":[0,0,1162,700],
        "scale":2,"strip":52,"cell":[12,26],"chrome":[48,100]});
    let normal = query(&q);
    assert_eq!(normal["bounds"], json!([0, -52, 1162, 700]));
    // An overlay toolbar lends no height to the top row.
    q["strip"] = 0.into();
    assert_eq!(query(&q)["bounds"], q["bounds"]);
    q["ask"] = "resize".into();
    q["divider"] = 0.into();
    q["delta"] = (-10).into();
    assert_eq!(query(&q)["bounds"], q["bounds"]);
    q["strip"] = 52.into();
    q["delta"] = 10.into();
    assert_eq!(query(&q)["bounds"][1], 0);
    q["tree"] = json!(one);
    q["source"] = json!(Layout::single(2));
    q["view"] = 2.into();
    q["drag"] = "tab".into();
    q["target"] = 1.into();
    q["zone"] = "right".into();
    q["ask"] = "place".into();
    assert_eq!(query(&q)["highlight"][1], -52);
    q["strip"] = 0.into();
    assert_eq!(query(&q)["highlight"][1], 0);
    q["strip"] = 52.into();
    q["bounds"][2] = 1160.into();
    assert_eq!(query(&q)["highlight"][1], 0);
    q["bounds"][3] = 200.into();
    assert_eq!(query(&q)["code"], "noSpace");
}

#[test]
fn transient_controls_follow_the_menu_then_pointer_and_keyboard() {
    let mut q = json!({"ask":"paneButtons","foreground":true,"views":[1,2,3],
        "current":1,"pointer":3,"keyboard":2});
    assert_eq!(query(&q)["views"], json!([2, 3]));
    q["touch"] = true.into();
    assert_eq!(query(&q)["views"], json!([1, 2]));
    q["reader"] = true.into();
    assert_eq!(query(&q)["views"], json!([1, 2, 3]));
    q["menu"] = 3.into();
    assert_eq!(query(&q)["views"], json!([3]));
    q["foreground"] = false.into();
    assert_eq!(query(&q)["views"], json!([]));
}

#[test]
fn header_keeps_the_host_and_uses_the_actual_available_width() {
    let mut v = json!({"ask":"paneTitle","title":"work","host":"East","user":"dev","directory":"~/work",
        "width":400,"available":236,"multiple":true,"active":true});
    let quiet = query(&v);
    assert_eq!(quiet["buttons"], json!([]));
    v["active"] = false.into();
    v["showButtons"] = true.into();
    let full = query(&v);
    assert_eq!(quiet["captions"], full["captions"]);
    assert_eq!(quiet["directory"], full["directory"]);
    assert_eq!(
        full["captions"],
        json!(["work · dev@East", "work · East", "East"])
    );
    assert_eq!(full["directory"], "~/work");
    assert_eq!(full["buttons"], json!(["split", "zoom", "more", "close"]));
    for (width, available, count) in [
        (320, 236, 4),
        (319, 319, 1),
        (320, 235, 1),
        (200, 104, 1),
        (199, 199, 0),
        (300, 103, 0),
    ] {
        v["width"] = width.into();
        v["available"] = available.into();
        let title = query(&v);
        assert_eq!(title["buttons"].as_array().unwrap().len(), count);
        assert_eq!(title["directory"], "");
    }
    v["zoom"] = true.into();
    assert_eq!(query(&v)["buttons"], json!(["zoom"]));
    v["showButtons"] = false.into();
    v["width"] = 480.into();
    v["available"] = 480.into();
    assert_eq!(query(&v)["buttons"], json!(["zoom"]));
    v["zoom"] = false.into();
    v["multiple"] = false.into();
    v["active"] = true.into();
    let single = query(&v);
    assert_eq!(single["buttons"], json!(["split", "more", "close"]));
    assert_eq!(single["pinned"], single["buttons"]);
    v["multiple"] = true.into();
    v["zoom"] = true.into();
    for show in [true, false] {
        v["showButtons"] = show.into();
        assert_eq!(query(&v)["pinned"], json!(["zoom"]));
    }
    v["zoom"] = false.into();
    assert_eq!(query(&v)["pinned"], json!([]));
}

#[test]
fn a_mixed_tab_keeps_real_host_identity_and_aggregates_attention() {
    let mut v = json!({"ask":"tabRows","rows":[
        {"view":2,"hostId":"a","title":"~","host":"East","mark":"attention"},
        {"view":5,"hostId":"b","title":"~","host":"West","user":"dev","mark":"unread"}
    ],"zoom":5});
    let rows = query(&v);
    assert_eq!(rows["rows"][0]["captions"][0], "~");
    assert_eq!(rows["rows"][1]["captions"][0], "~ · West");
    assert_eq!(rows["rows"][1]["crossHost"], true);
    v["folded"] = true.into();
    let folded = query(&v);
    assert_eq!(folded["rows"].as_array().unwrap().len(), 1);
    assert_eq!(folded["rows"][0]["view"], 5);
    assert_eq!(folded["rows"][0]["captions"][0], "~ · dev@West  ·  2");
    assert_eq!(folded["rows"][0]["mark"], "attention");
    v["zoom"] = Value::Null;
    v["current"] = 5.into();
    assert_eq!(query(&v)["rows"][0]["view"], 5);
    v["current"] = 1.into();
    assert_eq!(query(&v)["rows"][0]["view"], 2);
}

#[test]
fn drag_distance_and_the_landing_use_one_scale_and_the_resulting_title_strip() {
    let a = Layout::single(1);
    let b = Layout::single(2);
    let mut q =
        json!({"ask":"dragStart","view":2,"source":b,"scale":2,"start":[10,10],"point":[16,18]});
    assert_eq!(query(&q), json!({"started":false,"drag":"tab"}));
    q["point"] = json!([17, 18]);
    assert_eq!(query(&q)["started"], true);
    for width in [1160, 1162] {
        let mut workspace = Workspace::restored(vec![a.clone(), b.clone()]).unwrap();
        let mut hit = json!({"ask":"hit","view":2,"source":b,"tree":a,"scale":2,"strip":52,
            "bounds":[0,0,width,700],"point":[width-10,320],"chrome":[48,100],"cell":[12,26],"revision":0,
            "drag":"tab","titles":{"1":"sample"},"zh":true});
        let preview = query(&hit);
        let command = &preview["command"];
        assert_eq!(command["kind"], "merge");
        assert_eq!(preview["hint"], "在右侧拆分");
        assert_eq!(preview["done"], "已移到 sample 右侧");
        let result = apply(&mut workspace, Some(1), command).unwrap();
        hit["ask"] = "geometry".into();
        hit["tree"] = result["tabs"][0].clone();
        let display = query(&hit);
        assert_eq!(display["bounds"], command["bounds"]);
        assert_eq!(display["panes"][1]["rect"], preview["highlight"]);
        assert_eq!(result["current"], 2);
        assert_eq!(
            apply(&mut workspace, Some(2), command),
            Err(Error::Stale { revision: 1 })
        );
        let undo = apply(
            &mut workspace,
            Some(2),
            &json!({"kind":"undo","revision":1}),
        )
        .unwrap();
        assert_eq!(undo["current"], 1);
        assert_eq!(undo["tabs"], json!([a, b]));
    }
}

#[test]
fn a_zoomed_drop_uses_the_same_visible_target_and_unzoomed_slot_as_a_menu_split() {
    let tree = Layout::single(1).split(1, Side::Right, 2).zoom(Some(1));
    let mut q = json!({"ask":"hit","view":3,"source":Layout::single(3),"tree":tree,"strip":26,
        "scale":1,"cell":[8,16],"chrome":[20,46],"bounds":[0,0,1024,600],"point":[1018,300],
        "revision":0,"drag":"tab"});
    let hit = query(&q);
    assert_eq!(hit["command"]["target"], 1);
    q["ask"] = "place".into();
    q["zone"] = "right".into();
    q["target"] = 1.into();
    let menu = query(&q);
    assert_eq!(hit["highlight"], menu["highlight"]);
    assert_eq!(hit["command"]["bounds"], menu["bounds"]);
    q["ask"] = "hit".into();
    q["bounds"][2] = 512.into();
    q["point"][0] = 510.into();
    let blocked = query(&q);
    assert_eq!(blocked["code"], "noSpace");
    assert!(blocked.get("command").is_none() && blocked.get("highlight").is_none());
}

#[test]
fn sidebar_insertion_and_final_host_grouping_agree_even_when_the_first_pane_moves() {
    use crate::list::{Member, Sections};
    let tabs = vec![
        Layout::single(1),
        Layout::single(2).split(2, Side::Right, 3),
        Layout::single(4),
    ];
    let mut q = json!({"ask":"dragSidebar","view":3,"tabs":tabs,"revision":0,"point":[50,28],
        "scale":1,"bounds":[0,0,240,300],"drag":"pane","zh":true,
        "rows":[{"view":1,"host":"a","name":"A","span":[28,72]},
                {"view":2,"host":"a","name":"A","span":[72,116]},
                {"view":3,"host":"b","name":"B","span":[116,160]},
                {"view":4,"host":"b","name":"B","span":[188,232]}],
        "groups":[{"host":"a","name":"A","header":[0,28],"folded":false},
                  {"host":"b","name":"B","header":[160,188],"folded":false}]});
    let initial = query(&q);
    assert_eq!(initial["line"], json!([0, 187, 240, 189]));
    assert!(initial["hint"].as_str().unwrap().contains("B"));
    for (view, y, want) in [
        (3, 28, json!([[1, 2], [3, 4]])),
        (3, 232, json!([[1, 2], [4, 3]])),
        (2, 28, json!([[2, 1], [3, 4]])),
    ] {
        q["view"] = view.into();
        q["point"][1] = y.into();
        let mut w = Workspace::restored(tabs.clone()).unwrap();
        let members = ["a", "a", "b", "b"]
            .iter()
            .enumerate()
            .map(|(i, h)| Member {
                view: (i + 1) as u64,
                host: h.to_string(),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        let mut groups = Sections::default();
        groups.arrange_tabs(&w, &members, 1, false).unwrap();
        let command = &query(&q)["command"];
        apply(&mut w, Some(1), command).unwrap();
        groups.arrange_tabs(&w, &members, view, false).unwrap();
        assert_eq!(
            json!(
                groups
                    .last()
                    .iter()
                    .map(|v| &v["views"])
                    .collect::<Vec<_>>()
            ),
            want
        );
    }
    q["view"] = 3.into();
    q["groups"][1]["folded"] = true.into();
    q["rows"][3]["span"] = Value::Null;
    assert_eq!(query(&q)["command"]["at"], 3);
    q["rows"][2]["host"] = "c".into();
    q["rows"][2]["name"] = "C".into();
    assert_eq!(query(&q)["command"]["at"], 3);
    assert!(query(&q)["hint"].as_str().unwrap().contains('C'));
    // The new group follows all existing groups, even when the pointer
    // is in the middle of an unrelated row or over blank space.
    for y in 0..300 {
        q["point"][1] = y.into();
        let result = query(&q);
        assert_eq!(result["command"]["at"], 3);
        assert!(result["hint"].as_str().unwrap().contains('C'));
    }
    q["rows"][2]["host"] = "a".into();
    q["point"][1] = 50.into();
    assert_eq!(query(&q)["hint"], "拆成独立标签");
    q["point"][1] = 299.into();
    let last = query(&q);
    assert_eq!(last["command"]["at"], 2);
    assert!(last["hint"].as_str().unwrap().contains('A'));
    q["point"][1] = 300.into();
    assert!(query(&q).get("command").is_none());
}
