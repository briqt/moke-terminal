// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! What is lost when a session or the window closes, in the words of the question before it.

use serde_json::Value;

/// What happens to the programs of a session on a host.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Effect {
    Ends,
    Unsure,
    Keeps,
}

impl Effect {
    /// Takes what an app was told of the session last. Before it is ready nothing runs there.
    fn of(session: &Value) -> Option<Self> {
        if session["stage"] != "ready" || session["destination"] == "pending" {
            return None;
        }
        // A mosh server that doesn't answer may miss the request to stop and keep its programs.
        let waits = session["moshWait"].as_str().is_some_and(|w| !w.is_empty());
        Some(match session["destination"] == "remote" {
            true => Self::Keeps,
            false if waits => Self::Unsure,
            false => Self::Ends,
        })
    }

    fn text(self, hosts: &[&str], zh: bool) -> String {
        let names = names(hosts, zh);
        match (self, zh, hosts.len() == 1) {
            (Self::Ends, true, _) => format!("将断开与{names}的连接，其中的程序会被终止。"),
            (Self::Ends, _, true) => {
                format!("The connection to {names} will close and its programs will be terminated.")
            }
            (Self::Ends, ..) => format!(
                "The connections to {names} will close and their programs will be terminated."
            ),
            (Self::Unsure, true, one) => format!(
                "服务器未响应。断开与{names}的连接后，其中的程序可能仍在运行，且无法重新连接到{}会话。",
                if one { "此" } else { "这些" }
            ),
            (Self::Unsure, _, true) => format!(
                "The server isn't responding. If you close the connection to {names}, its programs may keep running, and you won't be able to reconnect to this session."
            ),
            (Self::Unsure, ..) => format!(
                "The servers aren't responding. If you close the connections to {names}, their programs may keep running, and you won't be able to reconnect to these sessions."
            ),
            (Self::Keeps, true, _) => format!("将断开与{names}的连接，远端会话仍会运行。"),
            (Self::Keeps, _, true) => {
                format!(
                    "The connection to {names} will close. Its remote sessions will keep running."
                )
            }
            (Self::Keeps, ..) => format!(
                "The connections to {names} will close. Their remote sessions will keep running."
            ),
        }
    }
}

/// The hosts by name while they fit on a line.
fn names(hosts: &[&str], zh: bool) -> String {
    let (shown, more) = (&hosts[..hosts.len().min(3)], hosts.len().saturating_sub(3));
    if zh {
        let mut text: String = shown.iter().map(|name| format!("「{name}」")).collect();
        if more > 0 {
            text.push_str(&format!("等 {} 台主机", hosts.len()));
        }
        return text;
    }
    match shown {
        _ if more > 0 => format!("{} and {more} more", shown.join(", ")),
        [others @ .., last] if !others.is_empty() => format!("{} and {last}", others.join(", ")),
        _ => shown.concat(),
    }
}

/// `hosts` has the sessions on hosts that close, each with the `name` of its host and the `stage`,
/// `destination` and `moshWait` that were told of it last. `local` is the answer to `foreground` if
/// shells of this computer close too, or null if none came. `check` is that to `remoteCloseCheck`,
/// for a single session. Empty if nothing is lost, so that nobody has to be asked.
pub fn note(question: &Value, chinese: bool) -> String {
    let word = |zh: &str, en: &str| if chinese { zh } else { en }.to_owned();
    let field = |value: &Value, key: &str| value[key].as_str().unwrap_or_default().to_owned();
    let mut hosts: Vec<(Effect, Vec<&str>)> = [Effect::Ends, Effect::Unsure, Effect::Keeps]
        .map(|effect| (effect, Vec::new()))
        .into();
    for session in question["hosts"].as_array().into_iter().flatten() {
        let name = session["name"].as_str().unwrap_or_default();
        let effect = Effect::of(session);
        let of = hosts.iter_mut().find(|(e, _)| Some(*e) == effect);
        if let Some((_, names)) = of.filter(|(_, names)| !names.contains(&name)) {
            names.push(name);
        }
    }
    hosts.retain(|(_, names)| !names.is_empty());

    let check = &question["check"];
    if let [(_, names)] = &hosts[..] {
        let (host, name) = (names[0], field(check, "name"));
        if check["unknown"] == true {
            return word(
                "无法确认远端会话状态。仅断开本机连接。",
                "The remote session state is unknown. Only this connection will close.",
            );
        }
        if !name.is_empty() {
            return match chinese {
                true => format!("断开连接后，{host} 上的「{name}」仍会运行。"),
                false => format!("“{name}” on {host} will keep running."),
            };
        }
    }

    let mut notes = Vec::new();
    if let Some(local) = question.get("local") {
        // One shell has a state, and the window counts them.
        let count = |key: &str| {
            let one = u64::from(local["state"] == key);
            local[key].as_u64().unwrap_or(one)
        };
        match (count("running"), field(local, "program"), chinese) {
            (0, ..) => (),
            (1, name, true) if !name.is_empty() => {
                notes.push(format!("{name} 正在运行，关闭后将被终止。"));
            }
            (1, name, false) if !name.is_empty() => {
                notes.push(format!("{name} is running and will be terminated."));
            }
            (n, _, true) => notes.push(format!("{n} 个会话中有程序正在运行，关闭后将被终止。")),
            (1, ..) => {
                notes.push("A program is running in one session and will be terminated.".into());
            }
            (n, ..) => {
                notes.push(format!(
                    "Programs are running in {n} sessions and will be terminated."
                ));
            }
        }
        if local.is_null() || count("unknown") > 0 {
            notes.push(word(
                "无法确认是否有程序在运行。",
                "Couldn't confirm whether a program is running.",
            ));
        }
    }
    notes.extend(
        hosts
            .iter()
            .map(|(effect, names)| effect.text(names, chinese)),
    );
    notes.join("\n")
}

/// The same for an app that asks in JSON and wants UTF-16, as in `status::copy_detail`.
#[cfg(any(windows, target_os = "macos"))]
pub fn copy_note(question: &[u8], chinese: bool, out: &mut [u16]) -> usize {
    serde_json::from_slice(question).map_or(0, |q| super::copy_text(&note(&q, chinese), out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn host(name: &str, destination: &str, wait: &str) -> Value {
        json!({"name":name,"stage":"ready","destination":destination,"moshWait":wait})
    }

    #[test]
    fn a_question_names_what_ends_and_what_goes_on() {
        let ends = "将断开与「box」的连接，其中的程序会被终止。";
        let unsure =
            "服务器未响应。断开与「box」的连接后，其中的程序可能仍在运行，且无法重新连接到此会话。";
        let keeps = "将断开与「box」的连接，远端会话仍会运行。";
        // The destination is empty on a host without remote sessions.
        for (destination, wait, want) in [
            ("", "", ends),
            ("shell", "", ends),
            ("remote", "", keeps),
            ("", "server", unsure),
            ("shell", "first", unsure),
            ("remote", "offline", keeps),
        ] {
            let q = json!({"hosts":[host("box", destination, wait)]});
            assert_eq!(note(&q, true), want, "{q}");
        }
        // Nothing runs before the session is ready, so there is nothing to ask.
        for (stage, destination) in [
            ("connecting", ""),
            ("opening", "remote"),
            ("selecting", "pending"),
            ("ready", "pending"),
            ("disconnected", "remote"),
        ] {
            let session = json!({"name":"box","stage":stage,"destination":destination});
            let q = json!({"hosts":[session],"check":{"unknown":true,"name":"logs"}});
            assert_eq!(note(&q, true), "", "{q}");
        }
    }

    #[test]
    fn a_remote_session_is_named_if_that_is_certain() {
        let ask = |check: Value, chinese| {
            note(
                &json!({"hosts":[host("box", "remote", "")],"check":check}),
                chinese,
            )
        };
        let named = json!({"unknown":false,"name":"logs"});
        assert_eq!(
            ask(named.clone(), true),
            "断开连接后，box 上的「logs」仍会运行。"
        );
        assert_eq!(ask(named, false), "“logs” on box will keep running.");
        let unknown = ask(json!({"unknown":true,"name":""}), true);
        assert_eq!(unknown, "无法确认远端会话状态。仅断开本机连接。");
        // A shell on a host with remote sessions reads like any other.
        let shell = json!({"hosts":[host("box", "shell", "")],"check":{"unknown":false,"name":""}});
        assert!(note(&shell, true).ends_with("其中的程序会被终止。"));
    }

    #[test]
    fn a_window_tells_everything_that_it_closes() {
        let local = |local: Value| note(&json!({ "local": local }), true);
        assert_eq!(local(json!({"state":"idle","program":""})), "");
        assert_eq!(local(json!({"running":0,"unknown":0})), "");
        let vim = "vim 正在运行，关闭后将被终止。";
        assert_eq!(local(json!({"state":"running","program":"vim"})), vim);
        let unknown = "无法确认是否有程序在运行。";
        assert_eq!(local(json!({"state":"unknown","program":""})), unknown);
        assert_eq!(local(Value::Null), unknown);

        let q = json!({"local":{"running":2,"unknown":1},"hosts":[
            host("one", "remote", ""), host("two", "", ""), host("three", "", ""),
            host("two", "", ""), host("four", "", "ack")]});
        let want = concat!(
            "Programs are running in 2 sessions and will be terminated.\n",
            "Couldn't confirm whether a program is running.\n",
            "The connections to two and three will close and their programs will be terminated.\n",
            "The server isn't responding. If you close the connection to four, its programs may ",
            "keep running, and you won't be able to reconnect to this session.\n",
            "The connection to one will close. Its remote sessions will keep running."
        );
        assert_eq!(note(&q, false), want);

        let many = ["a", "b", "c", "d", "e"];
        assert_eq!(names(&many[..3], false), "a, b and c");
        assert_eq!(names(&many, false), "a, b, c and 2 more");
        assert_eq!(names(&many, true), "「a」「b」「c」等 5 台主机");
    }
}
