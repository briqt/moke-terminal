// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{discover::system_directory, wide};
use moke_pty::Program;
use std::{
    ffi::OsString,
    io,
    os::windows::ffi::{OsStrExt, OsStringExt},
};
use windows_sys::Win32::{Foundation::LocalFree, UI::Shell::CommandLineToArgvW};

/// Split only batch arguments. Native programs get the original suffix.
fn split(raw: &str) -> io::Result<Vec<OsString>> {
    if raw.contains(['\0', '\r', '\n']) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let line = wide(format!("batch {raw}").as_ref());
    let mut count = 0;
    // SAFETY: argv and its terminated strings share one LocalFree allocation.
    unsafe {
        let argv = CommandLineToArgvW(line.as_ptr(), &mut count);
        if argv.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut args = Vec::new();
        for i in 1..count {
            let value = *argv.add(i as usize);
            let mut len = 0;
            while *value.add(len) != 0 {
                len += 1;
            }
            args.push(OsString::from_wide(std::slice::from_raw_parts(value, len)));
        }
        LocalFree(argv.cast());
        Ok(args)
    }
}

/// Only fixed, quoted variable references reach the command interpreter.
/// Percent expansion is single-pass; disable delayed expansion and never let
/// an argument introduce a quote that would end its surrounding pair.
pub(super) fn wrap(program: &mut Program, raw: &str) -> io::Result<OsString> {
    let script = program.program.as_os_str().to_owned();
    let mut line = String::from("\"");
    for (i, value) in std::iter::once(script).chain(split(raw)?).enumerate() {
        if value.encode_wide().any(|c| matches!(c, 0 | 10 | 13 | 34)) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        if i != 0 {
            line.push(' ');
        }
        let name = format!("MOKE_BATCH_{i}");
        line.push_str(&format!("\"%{name}%\""));
        program.environment.push((name.into(), value));
    }
    line.push('"');
    program.program = system_directory()?.join("cmd.exe");
    program.args = ["/d", "/v:off", "/s", "/c"].map(Into::into).into();
    Ok(line.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{os::windows::process::CommandExt, process::Command};

    #[test]
    fn batch_metacharacters_remain_data() {
        let dir = std::env::temp_dir().join(format!("moke-batch-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        for suffix in ["cmd", "bat"] {
            let path = dir.join(format!("run & %PATH% ^.{suffix}"));
            std::fs::write(
                &path,
                b"@echo off\r\nset \"one=%~1\"\r\nset \"two=%~2\"\r\nset one\r\nset two\r\n",
            )
            .unwrap();
            let mut program = Program {
                program: path.clone(),
                ..Default::default()
            };
            let line = wrap(&mut program, r#""a & echo bad > flag" "%PATH% ^ !""#).unwrap();
            let out = Command::new(&program.program)
                .args(program.args)
                .raw_arg(line)
                .envs(program.environment)
                .current_dir(&dir)
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(
                out.status.success()
                    && text.contains("one=a & echo bad > flag")
                    && text.contains("two=%PATH% ^ !"),
                "{text}"
            );
            assert!(!dir.join("flag").exists());
            for bad in ["a\\\"&echo bad", "line\nbreak", "a\rb", "a\0b"] {
                let mut p = Program {
                    program: path.clone(),
                    ..Default::default()
                };
                assert!(wrap(&mut p, bad).is_err());
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
