// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{Row, Value, items};

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

pub(super) fn target(row: &Value) -> String {
    let user = text(&row["user"]);
    let address = text(&row["address"]);
    let port = row["port"].as_u64().unwrap_or(22);
    let mut out = if user.is_empty() {
        String::new()
    } else {
        format!("{user}@")
    };
    if port == 22 {
        out.push_str(address);
    } else if address.contains(':') {
        out.push_str(&format!("[{address}]:{port}"));
    } else {
        out.push_str(&format!("{address}:{port}"));
    }
    out
}

fn problem(p: &Value, zh: bool) -> String {
    let name = text(&p["name"]);
    let file = text(&p["file"]);
    let line = &p["line"];
    let n = &p["count"];
    let jump = text(&p["jump"]);
    let reason = text(&p["message"]);
    if !jump.is_empty() {
        return if zh {
            format!("跳板机 {jump} 无法导入")
        } else {
            format!("Jump host {jump} can't be imported")
        };
    }
    match (text(&p["reason"]), zh) {
        ("line", true) if name == "Unknown" => format!("{file} 第 {line} 行无法识别，无法导入"),
        ("line", false) if name == "Unknown" => {
            format!("Line {line} of {file} isn't recognized, can't be imported")
        }
        ("line", true) if name == "Encoding" => format!("{file} 不是 UTF-8 编码，无法导入"),
        ("line", false) if name == "Encoding" => {
            format!("{file} isn't UTF-8 text, can't be imported")
        }
        ("line", true) => format!("{file} 第 {line} 行的 {name} 无效，无法导入"),
        ("line", false) => format!("{name} on line {line} of {file} is invalid, can't be imported"),
        ("jumpChain", true) => format!("经过 {n} 台跳板机，无法导入"),
        ("jumpChain", false) => format!("Goes through {n} jump hosts, can't be imported"),
        ("jumpLoop", true) => "跳板机相互引用，无法导入".into(),
        ("jumpLoop", false) => "Its jump hosts lead back to each other, can't be imported".into(),
        ("refused", true) => format!("配置拒绝此连接（{reason}），无法导入"),
        ("refused", false) => {
            format!("The configuration refuses this connection ({reason}), can't be imported")
        }
        (_, true) => format!("使用 {name}，无法导入"),
        (_, false) => format!("Uses {name}, can't be imported"),
    }
}

fn changes(row: &Value, values: bool, zh: bool) -> String {
    items(&row["changes"])
        .map(|c| {
            let field = text(&c["field"]);
            let label = match (field, zh) {
                ("address", true) => "地址",
                ("address", false) => "address",
                ("port", true) => "端口",
                ("port", false) => "port",
                ("username", true) => "用户名",
                ("username", false) => "username",
                (_, true) => "网络与跳板机",
                (_, false) => "route",
            };
            let side = |key: &str| match (field, text(&c[key]), zh) {
                ("route", "", true) => "直连",
                ("route", "", false) => "direct",
                ("route", "?", true) => "找不到跳板机",
                ("route", "?", false) => "Jump host not found",
                (_, s, _) => s,
            };
            if values {
                format!("{label} {} → {}", side("from"), side("to"))
            } else {
                label.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(if zh { "、" } else { ", " })
}

pub(super) fn status(row: &Row, waiting: Option<&Row>, zh: bool) -> String {
    let data = &row.data;
    let saved = text(&data["savedName"]);
    let status = text(&data["status"]);
    if let Some(jump) = waiting {
        let name = text(&jump.data["savedName"]);
        let fields = changes(&jump.data, false, zh);
        return if zh {
            format!("跳板机与「{name}」同名，{fields}不同")
        } else {
            format!("The jump host has the same name as “{name}”, but differs in {fields}")
        };
    }
    match status {
        "imported" => if zh { "已导入" } else { "Already imported" }.into(),
        "sameAsSaved" => {
            if zh {
                format!("与已保存的「{saved}」相同")
            } else {
                format!("Same as saved host “{saved}”")
            }
        }
        "changed" | "changedBoth" if row.action == "update" => {
            let fields = changes(data, true, zh);
            let mut label = if zh {
                format!("更新「{saved}」：{fields}")
            } else {
                format!("Update “{saved}”: {fields}")
            };
            if status == "changedBoth" {
                label.push_str(if zh {
                    "。此主机已在应用中修改。"
                } else {
                    ". This host was also changed in the app."
                });
            }
            label
        }
        "sameName" => {
            let fields = changes(data, false, zh);
            if zh {
                format!("与「{saved}」同名，{fields}不同")
            } else {
                format!("Same name as “{saved}”, different {fields}")
            }
        }
        "needsUsername" => crate::message::text("user", zh).unwrap_or_default().into(),
        "unsupported" => problem(&data["problem"], zh),
        _ => {
            let via = items(&data["via"])
                .map(text)
                .collect::<Vec<_>>()
                .join(" · ");
            if via.is_empty() {
                String::new()
            } else if zh {
                format!("经 {via}")
            } else {
                format!("Via {via}")
            }
        }
    }
}

// Unicode 18.0, DerivedGeneralCategory.txt, category Cf. Combining marks
// and nonbreaking spaces in file names are part of the displayed text.
fn is_format(c: char) -> bool {
    matches!(c,
        '\u{00ad}'
            | '\u{0600}'..='\u{0605}'
            | '\u{061c}'
            | '\u{06dd}'
            | '\u{070f}'
            | '\u{0890}'..='\u{0891}'
            | '\u{08e2}'
            | '\u{180e}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206f}'
            | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}'
            | '\u{110bd}'
            | '\u{110cd}'
            | '\u{13430}'..='\u{1343f}'
            | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0001}'
            | '\u{e0020}'..='\u{e007f}'
    )
}

// A configuration file may try to hide or reverse part of a command.
fn plain(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c != '\t' && (c.is_control() || is_format(c)) {
            use std::fmt::Write;
            let _ = write!(out, "\\u{:04X}", c as u32);
        } else {
            out.push(c);
        }
    }
    out
}

pub(super) fn extras(row: &Row, zh: bool) -> Vec<String> {
    let mut out = Vec::new();
    for extra in items(&row.data["extras"]) {
        let jump = text(&extra["jump"]);
        if jump.is_empty() && row.action != "add" {
            continue;
        }
        let mut add = |label: &str, value: String| {
            if value.is_empty() {
                return;
            }
            out.push(match (jump, zh) {
                ("", true) => format!("{label}：{value}"),
                ("", false) => format!("{label}: {value}"),
                (_, true) => format!("跳板机 {jump} 的{label}：{value}"),
                (_, false) => format!("{label} of jump host {jump}: {value}"),
            });
        };
        add(
            if zh {
                "启动命令"
            } else {
                "Startup command"
            },
            plain(text(&extra["startupCommand"])),
        );
        add(
            if zh { "转发端口" } else { "Forward ports" },
            items(&extra["forwardPorts"])
                .map(Value::to_string)
                .collect::<Vec<_>>()
                .join(", "),
        );
    }
    out
}

pub(super) fn notes(preview: &Value, zh: bool) -> Vec<String> {
    let mut notes = Vec::new();
    let n = items(&preview["codeHosts"]).count();
    if n != 0 {
        notes.push(if zh {
            format!("已隐藏 {n} 台代码托管主机。")
        } else if n == 1 {
            "1 code hosting entry hidden.".into()
        } else {
            format!("{n} code hosting entries hidden.")
        });
    }
    let n = preview["missingIncludes"].as_u64().unwrap_or_default();
    if n != 0 {
        notes.push(if zh {
            format!("另有 {n} 处引用的文件未读取。")
        } else if n == 1 {
            "1 reference to other files wasn't read.".into()
        } else {
            format!("{n} references to other files weren't read.")
        });
    }
    let separator = if zh { "、" } else { ", " };
    let names = items(&preview["unused"])
        .map(text)
        .collect::<Vec<_>>()
        .join(separator);
    if !names.is_empty() {
        notes.push(if zh {
            format!("未采用的设置：{names}。")
        } else {
            format!("Settings not used: {names}.")
        });
    }
    for skip in items(&preview["skipped"]) {
        let file = text(&skip["file"]);
        let lines = items(&skip["lines"])
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join(separator);
        notes.push(if zh {
            format!("{file}：第 {lines} 行无法识别，已跳过。")
        } else {
            format!("{file} · Skipped unrecognized lines ({lines}).")
        });
    }
    notes
}

#[test]
fn preview_keeps_path_spelling_but_exposes_invisible_controls() {
    let path = "cd Cafe\u{301}/one\u{a0}two";
    assert_eq!(plain(path), path);
    assert_eq!(
        plain("\u{202e}\u{200b}\u{1b}\u{e0001}"),
        "\\u202E\\u200B\\u001B\\uE0001"
    );
}
