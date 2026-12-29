// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

pub fn reported_directory(uri: &str, token: &str) -> Option<String> {
    let (prefix, body) = uri.split_once(';')?;
    if prefix != token || token.is_empty() {
        return None;
    }
    let encoded = body.as_bytes();
    let mut result = Vec::new();
    let mut i = 0;
    while i < encoded.len() {
        if encoded[i] == b'%' {
            let digits = std::str::from_utf8(encoded.get(i + 1..i + 3)?).ok()?;
            result.push(u8::from_str_radix(digits, 16).ok()?);
            i += 3;
        } else {
            result.push(encoded[i]);
            i += 1;
        }
    }
    let path = String::from_utf8(result).ok()?;
    local_path(&path).then_some(path)
}
fn local_path(path: &str) -> bool {
    use std::path::{Component, Path, Prefix};
    let mut parts = Path::new(&path).components();
    matches!(parts.next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_))) &&
        parts.next()==Some(Component::RootDir) && !path.chars().any(|c|c.is_control() ||
            matches!(c,'\u{061c}'|'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}'))
}

use windows::Win32::{
    Foundation::{CloseHandle, ERROR_NO_MORE_FILES, HWND, LPARAM},
    System::Diagnostics::ToolHelp::*,
    UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible},
};
use windows_core::{BOOL, HRESULT};

#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Foreground {
    pub program: String,
    pub directory: Option<String>,
    pub unknown: bool,
}
impl Foreground {
    pub fn unknown() -> Self {
        Self {
            unknown: true,
            ..Self::default()
        }
    }
}

#[derive(Debug)]
struct Child {
    pid: u32,
    name: String,
}

fn children(parent: u32) -> Result<(String, Vec<Child>), ()> {
    // Only keep entries that name this live console owner or its children.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).map_err(|_| ())?;
        let mut current = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as _,
            ..Default::default()
        };
        let mut result = Process32FirstW(snapshot, &mut current);
        let mut root = None;
        let mut found = vec![];
        while result.is_ok() {
            if current.th32ProcessID == parent || current.th32ParentProcessID == parent {
                let len = current
                    .szExeFile
                    .iter()
                    .position(|c| *c == 0)
                    .unwrap_or(current.szExeFile.len());
                let mut name = String::from_utf16_lossy(&current.szExeFile[..len]);
                if name.to_ascii_lowercase().ends_with(".exe") {
                    name.truncate(name.len() - 4);
                }
                if current.th32ProcessID == parent {
                    root = Some(name)
                } else {
                    found.push(Child {
                        pid: current.th32ProcessID,
                        name,
                    })
                }
            }
            result = Process32NextW(snapshot, &mut current);
        }
        let _ = CloseHandle(snapshot);
        if result.unwrap_err().code() != HRESULT::from_win32(ERROR_NO_MORE_FILES.0) {
            return Err(());
        }
        Ok((root.filter(|n| !n.is_empty()).ok_or(())?, found))
    }
}

#[cfg(test)]
pub(crate) fn child_names(control: &moke_pty::Control) -> Result<Vec<String>, ()> {
    let (_, direct) = children(control.process_id())?;
    Ok(direct.into_iter().map(|child| child.name).collect())
}

fn visible(pid: u32) -> Result<bool, ()> {
    struct Check {
        pid: u32,
        found: bool,
    }
    unsafe extern "system" fn visit(window: HWND, param: LPARAM) -> BOOL {
        let mut owner = 0;
        // SAFETY: EnumWindows calls synchronously with our stack pointer.
        unsafe {
            let check = &mut *(param.0 as *mut Check);
            GetWindowThreadProcessId(window, Some(&mut owner));
            check.found |= owner == check.pid && IsWindowVisible(window).as_bool();
        }
        // Never stop early. A FALSE return from EnumWindows is an error.
        true.into()
    }
    let mut check = Check { pid, found: false };
    unsafe { EnumWindows(Some(visit), LPARAM(std::ptr::from_mut(&mut check) as isize)) }
        .map_err(|_| ())?;
    Ok(check.found)
}

fn classify(
    root: &str,
    kind: &str,
    mut direct: Vec<Child>,
    visible: impl FnOnce(u32) -> Result<bool, ()>,
    interactive: impl FnOnce(u32) -> Option<bool>,
    nested: impl FnOnce(u32) -> Result<(String, Vec<Child>), ()>,
) -> Result<(String, Vec<u32>), ()> {
    if root.eq_ignore_ascii_case("wsl") || kind == "wsl" || direct.len() > 1 {
        return Err(());
    }
    let Some(child) = direct.pop() else {
        return Ok(Default::default());
    };
    if child.name.is_empty() || child.name.eq_ignore_ascii_case("wsl") {
        return Err(());
    }
    let window = visible(child.pid)?;
    // A console program may also own a plot or login window. The only
    // transparent layer is a verified, built-in interactive bash launcher.
    let launcher = match kind {
        "gitBash" => root.eq_ignore_ascii_case("bash"),
        "msys2" => root.eq_ignore_ascii_case("cmd"),
        _ => false,
    };
    let mut chain = vec![child.pid];
    if launcher
        && !window
        && child.name.eq_ignore_ascii_case("bash")
        && interactive(child.pid).ok_or(())?
    {
        let (owner, mut descendants) = nested(child.pid)?;
        if !owner.eq_ignore_ascii_case("bash") || descendants.len() > 1 {
            return Err(());
        }
        if let Some(task) = descendants.pop() {
            if task.name.is_empty() || task.name.eq_ignore_ascii_case("wsl") {
                return Err(());
            }
            chain.push(task.pid);
            return Ok((task.name, chain));
        }
        return Ok((String::new(), chain));
    }
    Ok((child.name, chain))
}

pub fn inspect(control: &moke_pty::Control, kind: &str, with_directory: bool) -> Foreground {
    if kind == "wsl" {
        return Foreground::unknown();
    }
    let Ok((root, direct)) = children(control.process_id()) else {
        return Foreground::unknown();
    };
    let Ok((program, chain)) = classify(
        &root,
        kind,
        direct,
        visible,
        |pid| control.interactive_bash_child(pid),
        children,
    ) else {
        return Foreground::unknown();
    };
    // MSYS can replace a fork helper before the sample. The remaining
    // interactive launcher proves a directory but not an idle console.
    let unknown = program.is_empty() && matches!(kind, "gitBash" | "msys2" | "cygwin");
    let mut result = Foreground {
        unknown,
        program,
        ..Default::default()
    };
    if !with_directory
        || result.program.is_empty()
            && matches!(kind, "powerShell" | "preview" | "windowsPowerShell")
    {
        return result;
    }
    match control.directory(&chain) {
        Some(path) => {
            if let Some(path) = path.to_str()
                && local_path(path)
            {
                result.directory = Some(
                    if path.len() > 3 {
                        path.trim_end_matches(['\\', '/'])
                    } else {
                        path
                    }
                    .to_owned(),
                );
            }
        }
        None if !chain.is_empty() && result.program.is_empty() => return Foreground::unknown(),
        None => (),
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        control::Desktop,
        session::{self, Shell},
    };
    use moke_kernel::session::Input;
    use std::{path::PathBuf, time::Duration};

    #[test]
    fn uncertain_or_interactive_children_are_not_idle() {
        let bash = || Child {
            pid: 10,
            name: "bash".into(),
        };
        for (kind, root, window, interactive, nested, want) in [
            ("manual", "wsl", Ok(false), None, Ok(vec![]), None),
            ("cmd", "cmd", Err(()), None, Ok(vec![]), None),
            ("cmd", "cmd", Ok(true), None, Ok(vec![]), Some("bash")),
            ("gitBash", "bash", Ok(false), None, Ok(vec![]), None),
            ("gitBash", "bash", Ok(false), Some(true), Err(()), None),
            (
                "gitBash",
                "bash",
                Ok(false),
                Some(true),
                Ok(vec![]),
                Some(""),
            ),
            (
                "gitBash",
                "bash",
                Ok(false),
                Some(false),
                Ok(vec![]),
                Some("bash"),
            ),
            (
                "gitBash",
                "bash",
                Ok(false),
                Some(true),
                Ok(vec![bash()]),
                Some("bash"),
            ),
            (
                "cygwin",
                "bash",
                Ok(false),
                Some(true),
                Ok(vec![]),
                Some("bash"),
            ),
        ] {
            let got = classify(
                root,
                kind,
                if root == "wsl" { vec![] } else { vec![bash()] },
                |_| window,
                |_| interactive,
                |_| nested.map(|c| ("bash".into(), c)),
            );
            assert_eq!(got.ok().map(|(program, _)| program).as_deref(), want)
        }
    }
    #[test]
    fn directory_and_child_belong_to_this_session() {
        let kernel = Desktop::new();
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
        let parent = std::env::temp_dir().join(format!("moke-directory-{}", std::process::id()));
        let directory = parent.join("测试 folder");
        std::fs::create_dir_all(&directory).unwrap();
        kernel.handle().block_on(async {
            let test = async {
                let program = moke_pty::Program {
                    program: system.join("cmd.exe"),
                    directory: Some(parent.clone()),
                    args: ["/q", "/d"].map(Into::into).into(),
                    ..Default::default()
                };
                let mut shell = Shell::open(
                    &kernel,
                    1,
                    moke_vt::Size {
                        cols: 80,
                        rows: 25,
                        cell_width: 8,
                        cell_height: 18,
                    },
                    program,
                    "cmd".into(),
                )
                .await
                .unwrap();
                loop {
                    let s = session::next(Some(&shell)).await.unwrap();
                    shell.through = s.through;
                    assert!(!s.stage.terminal());
                    if session::ready(&s) {
                        break;
                    }
                }
                let control = shell
                    .session
                    .extension()
                    .await
                    .unwrap()
                    .downcast::<moke_pty::Control>()
                    .unwrap();
                assert!(inspect(&control, "wsl", true).unknown);
                assert_eq!(
                    inspect(&control, "cmd", true)
                        .directory
                        .as_deref()
                        .map(PathBuf::from),
                    Some(parent.clone())
                );
                shell
                    .write(
                        Input::Bytes(
                            "cd \"测试 folder\"\rcmd.exe /d /q /k echo CHILD-^READY\r"
                                .as_bytes()
                                .to_vec(),
                        ),
                        true,
                    )
                    .await
                    .unwrap();
                loop {
                    let s = session::next(Some(&shell)).await.unwrap();
                    shell.through = s.through;
                    assert!(!s.stage.terminal());
                    // Wait for actual output from the child rather than the
                    // earlier process creation event. Its console is now attached.
                    let text = shell
                        .session
                        .turn(|d| d.terminal().transcript_text().unwrap())
                        .await
                        .unwrap();
                    if !text.lines().any(|s| s.trim() == "CHILD-READY") {
                        continue;
                    }
                    let fg = inspect(&control, "cmd", true);
                    if !fg.program.is_empty() {
                        assert_eq!(fg.program.to_lowercase(), "cmd");
                        assert_eq!(
                            fg.directory.as_deref().map(PathBuf::from),
                            Some(directory.clone())
                        );
                        break;
                    }
                }
                shell.close(&kernel).await;
                // The kernel releases its link before the console host has
                // finished notifying and closing every attached process.
                control.exited().await;
                loop {
                    match std::fs::remove_dir(&directory) {
                        Ok(()) => break,
                        Err(e) if e.raw_os_error() == Some(32) => {
                            tokio::time::sleep(Duration::from_millis(30)).await
                        }
                        Err(e) => panic!("temp directory: {e}"),
                    }
                }
            };
            tokio::time::timeout(Duration::from_secs(12), test)
                .await
                .unwrap();
        });

        std::fs::remove_dir(&parent).unwrap();
    }
}
