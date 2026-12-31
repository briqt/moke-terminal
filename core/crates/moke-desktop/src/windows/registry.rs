// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::wide;
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    ptr::{null, null_mut},
};
use windows_sys::Win32::System::Registry::*;

struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: only successful opens create a Key.
        unsafe {
            RegCloseKey(self.0);
        }
    }
}
impl Key {
    fn open(parent: HKEY, path: &str) -> Option<Self> {
        let mut key = null_mut();
        // SAFETY: input string is terminated, output is writable.
        let result =
            unsafe { RegOpenKeyExW(parent, wide(path.as_ref()).as_ptr(), 0, KEY_READ, &mut key) };
        (result == 0).then(|| Self(key))
    }
    fn children(&self) -> Vec<(String, Key)> {
        let mut keys = Vec::new();
        for i in 0.. {
            let mut buf = [0; 256];
            let mut n = buf.len() as u32;
            // SAFETY: n is in UTF-16 units. Other outputs aren't requested.
            if unsafe {
                RegEnumKeyExW(
                    self.0,
                    i,
                    buf.as_mut_ptr(),
                    &mut n,
                    null(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                )
            } != 0
            {
                break;
            }
            if let Ok(name) = String::from_utf16(&buf[..n as usize])
                && let Some(child) = Self::open(self.0, &name)
            {
                keys.push((name, child));
            }
        }
        keys.sort_by(|a, b| a.0.cmp(&b.0));
        keys
    }
    fn string(&self, name: &str) -> Option<OsString> {
        let mut buf = vec![0u16; 32768];
        let mut size = (buf.len() * 2) as u32;
        // SAFETY: size bounds the byte output. REG_SZ includes its terminator.
        let code = unsafe {
            RegGetValueW(
                self.0,
                null(),
                wide(name.as_ref()).as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                buf.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if code != 0 || size < 4 || !size.is_multiple_of(2) {
            return None;
        }
        let units = &buf[..size as usize / 2 - 1];
        (!units.contains(&0)).then(|| OsString::from_wide(units))
    }
    fn number(&self, name: &str) -> Option<u32> {
        let mut n = 0u32;
        let mut size = 4;
        // SAFETY: buffer is one DWORD.
        let code = unsafe {
            RegGetValueW(
                self.0,
                null(),
                wide(name.as_ref()).as_ptr(),
                RRF_RT_REG_DWORD,
                null_mut(),
                (&mut n as *mut u32).cast(),
                &mut size,
            )
        };
        (code == 0 && size == 4).then_some(n)
    }
}

#[derive(Default)]
pub(super) struct Registry {
    pub powershell: Vec<(OsString, String)>,
    pub git: Vec<OsString>,
    pub distributions: Vec<(String, String, u32)>,
    pub cygwin: Vec<OsString>,
}

pub(super) fn read() -> Registry {
    let mut data = Registry::default();
    if let Some(key) = Key::open(
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\Microsoft\PowerShellCore\InstalledVersions",
    ) {
        for (_, child) in key.children() {
            if let Some(dir) = child.string("InstallLocation") {
                data.powershell.push((
                    dir,
                    child
                        .string("SemanticVersion")
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                ));
            }
        }
    }
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        if let Some(path) =
            Key::open(root, r"SOFTWARE\GitForWindows").and_then(|k| k.string("InstallPath"))
        {
            data.git.push(path);
        }
        if let Some(path) =
            Key::open(root, r"SOFTWARE\Cygwin\setup").and_then(|k| k.string("rootdir"))
        {
            data.cygwin.push(path);
        }
    }
    data.distributions = distributions(HKEY_CURRENT_USER);
    data
}

fn distributions(parent: HKEY) -> Vec<(String, String, u32)> {
    let mut entries = vec![];
    if let Some(key) = Key::open(parent, r"Software\Microsoft\Windows\CurrentVersion\Lxss") {
        for (id, child) in key.children() {
            if id.starts_with('{')
                && id.ends_with('}')
                && let Some(name) = child
                    .string("DistributionName")
                    .and_then(|s| s.into_string().ok())
                && let Some(state) = child.number("State")
            {
                entries.push((name, id, state));
            }
        }
    }
    entries
}

#[cfg(test)]
pub(super) fn modern_snapshot(root: &std::path::Path) -> Vec<(String, String, u32)> {
    // A private application hive exercises registry types, enumeration and
    // reads without mounting a key under the user's actual Lxss tree.
    let path = wide(root.join("distributions.hiv").as_os_str());
    let mut hive = null_mut();
    // SAFETY: all names are zero-terminated, handles stay owned by Key,
    // and data lengths below are in bytes.
    unsafe {
        assert_eq!(
            RegLoadAppKeyW(
                path.as_ptr(),
                &mut hive,
                KEY_ALL_ACCESS,
                REG_PROCESS_APPKEY,
                0
            ),
            0
        );
        let hive = Key(hive);
        for (id, label, state) in [
            ("a", "Test", 1u32),
            ("b", "other", 0),
            ("c", "docker-desktop", 1),
        ] {
            let name = format!(r"Software\Microsoft\Windows\CurrentVersion\Lxss\{{{id}}}");
            let mut sub = null_mut();
            assert_eq!(
                RegCreateKeyExW(
                    hive.0,
                    wide(name.as_ref()).as_ptr(),
                    0,
                    null(),
                    0,
                    KEY_ALL_ACCESS,
                    null(),
                    &mut sub,
                    null_mut()
                ),
                0
            );
            let key = Key(sub);
            let value = wide(label.as_ref());
            assert_eq!(
                RegSetValueExW(
                    key.0,
                    wide("DistributionName".as_ref()).as_ptr(),
                    0,
                    REG_SZ,
                    value.as_ptr().cast(),
                    (value.len() * 2) as _
                ),
                0
            );
            for (field, data) in [("State", state), ("Modern", 1), ("Flags", 15)] {
                assert_eq!(
                    RegSetValueExW(
                        key.0,
                        wide(field.as_ref()).as_ptr(),
                        0,
                        REG_DWORD,
                        data.to_le_bytes().as_ptr(),
                        4
                    ),
                    0
                );
                assert_eq!(key.number(field), Some(data));
            }
        }
        distributions(hive.0)
    }
}
