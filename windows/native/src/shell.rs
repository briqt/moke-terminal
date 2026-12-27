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

use windows::Win32::{Foundation::CloseHandle, System::Diagnostics::ToolHelp::*};
// Query only direct descendants of the live console owner. Its process
// handle is retained by the PTY. A GUI application is not the reader.
pub fn child(shell: u32) -> Result<Option<(u32, String)>, ()> {
    use windows::Win32::{
        Foundation::{HWND, LPARAM},
        UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible},
    };
    use windows_core::BOOL;
    // Even a console-only reader can own USER objects. Exclude children
    // with visible top-level windows, without inspecting window contents.
    unsafe extern "system" fn check(window: HWND, param: LPARAM) -> BOOL {
        let mut owner = 0;
        unsafe {
            GetWindowThreadProcessId(window, Some(&mut owner));
            (owner != param.0 as u32 || !IsWindowVisible(window).as_bool()).into()
        }
    }
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return Err(());
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as _,
            ..Default::default()
        };
        let mut valid = Process32FirstW(snapshot, &mut entry);
        let mut found = None;
        while valid.is_ok() {
            if entry.th32ParentProcessID == shell
                && EnumWindows(Some(check), LPARAM(entry.th32ProcessID as isize)).is_ok()
            {
                let n = entry
                    .szExeFile
                    .iter()
                    .position(|c| *c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let mut name = String::from_utf16_lossy(&entry.szExeFile[..n]);
                if name.to_ascii_lowercase().ends_with(".exe") {
                    name.truncate(name.len() - 4);
                }
                found = Some((entry.th32ProcessID, name));
                break;
            }
            valid = Process32NextW(snapshot, &mut entry);
        }
        let _ = CloseHandle(snapshot);
        Ok(found)
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Foreground {
    pub program: String,
    pub directory: Option<String>,
    pub unknown: bool,
}
pub fn inspect(control: &moke_pty::Control, kind: &str, with_directory: bool) -> Foreground {
    let unknown = Foreground {
        unknown: true,
        ..Default::default()
    };
    if kind == "wsl" {
        return unknown;
    }
    let mut chain = Vec::new();
    let Ok(mut running) = child(control.process_id()) else {
        return unknown;
    };
    if matches!(kind, "gitBash" | "msys2" | "cygwin") {
        for _ in 0..3 {
            let Some((id, ref name)) = running else { break };
            if !matches!(
                name.to_ascii_lowercase().as_str(),
                "bash" | "sh" | "mintty" | "conhost"
            ) {
                break;
            }
            chain.push(id);
            let Ok(next) = child(id) else { return unknown };
            running = next;
        }
    }
    let mut result = Foreground::default();
    if let Some((id, name)) = running {
        chain.push(id);
        result.program = name;
    } else if matches!(kind, "powerShell" | "preview" | "windowsPowerShell") {
        return result;
    }
    if with_directory
        && let Some(path) = control.directory(&chain)
        && let Some(path) = path.to_str()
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
