// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{config, folder, profile, registry, wide};
use crate::local_shell::{Catalog, Preferences, ShellId, merge};
use std::{
    collections::HashMap,
    ffi::OsString,
    io,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
};
use windows_sys::Win32::{
    Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, GetFileAttributesW, INVALID_FILE_ATTRIBUTES},
    System::SystemInformation::GetSystemDirectoryW,
    UI::Shell::{FOLDERID_LocalAppData, FOLDERID_ProgramFiles},
};

fn executable(path: &Path) -> bool {
    // Discovery never follows a network or distribution share, even on PATH.
    if !path.is_absolute() || path.to_string_lossy().starts_with(['\\', '/']) {
        return false;
    }
    let name = wide(path.as_os_str());
    if name[..name.len() - 1].contains(&0) {
        return false;
    }
    // SAFETY: only query attributes. An app execution alias may be zero bytes
    // and inaccessible to ordinary file opens.
    let attrs = unsafe { GetFileAttributesW(name.as_ptr()) };
    attrs != INVALID_FILE_ATTRIBUTES && attrs & FILE_ATTRIBUTE_DIRECTORY == 0
}

fn resolve(name: &str, paths: &[PathBuf]) -> Option<PathBuf> {
    let path = Path::new(name);
    let check = |file: PathBuf| {
        let explicit = file.extension().is_some_and(|ext| {
            ["exe", "com", "cmd", "bat"]
                .iter()
                .any(|suffix| ext.eq_ignore_ascii_case(suffix))
        });
        if explicit {
            return executable(&file).then_some(file);
        }
        [".exe", ".com", ".bat", ".cmd"].iter().find_map(|suffix| {
            let mut candidate = file.clone();
            candidate.as_mut_os_string().push(suffix);
            executable(&candidate).then_some(candidate)
        })
    };
    if path.is_absolute() {
        check(path.to_owned())
    } else if !name.contains(['\\', '/', ':']) && !name.is_empty() {
        paths.iter().find_map(|dir| check(dir.join(path)))
    } else {
        None
    }
}

pub(crate) fn ssh(home: Option<&Path>) -> Option<PathBuf> {
    if let Some(home) = home {
        return resolve("ssh.exe", &[home.join("bin")]);
    }
    system_directory()
        .ok()
        .and_then(|dir| resolve("ssh.exe", &[dir.join("OpenSSH")]))
        .or_else(|| resolve_program("ssh.exe"))
}

pub fn resolve_program(name: &str) -> Option<PathBuf> {
    let lookup = moke_pty::user_environment();
    resolve(name, &search_path(lookup("PATH")))
}
fn search_path(value: Option<OsString>) -> Vec<PathBuf> {
    std::env::split_paths(&value.unwrap_or_default())
        .filter(|p| p.is_absolute())
        .collect()
}

pub(super) const MSYS: &str = r"C:\msys64";
pub(super) const MSYS_SCRIPT: &str = "msys2_shell.cmd";

struct Locations {
    system: PathBuf,
    program_files: PathBuf,
    apps: PathBuf,
    scoop: PathBuf,
    tools: PathBuf,
    path: Vec<PathBuf>,
    msys: PathBuf,
}

pub struct Probe {
    found: Vec<(ShellId, PathBuf)>,
    resolved: HashMap<String, PathBuf>,
}

impl Probe {
    /// Only merge observations for the exact program names still configured.
    /// A concurrent addition remains in settings until it can be probed.
    pub fn merge(self, prefs: &mut Preferences) -> Catalog {
        merge(prefs, self.found, |name| self.resolved.get(name).cloned())
    }
}

pub(super) fn system_directory() -> io::Result<PathBuf> {
    let mut buf = [0; 260];
    // SAFETY: the buffer size is in UTF-16 units.
    let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return Err(io::Error::last_os_error());
    }
    Ok(OsString::from_wide(&buf[..n]).into())
}

/// Read-only. Call outside the settings transaction.
pub fn probe(prefs: &Preferences) -> io::Result<Probe> {
    let home = profile()?;
    let env = moke_pty::user_environment();
    let loc = Locations {
        system: system_directory()?,
        program_files: folder(&FOLDERID_ProgramFiles)?,
        apps: folder(&FOLDERID_LocalAppData)?.join(r"Microsoft\WindowsApps"),
        scoop: env("SCOOP")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("scoop")),
        tools: home.join(r".dotnet\tools"),
        path: search_path(env("PATH")),
        msys: MSYS.into(),
    };
    Ok(scan(prefs, &loc, registry::read()))
}

fn classify(path: &Path, version: Option<&str>) -> ShellId {
    use ShellId::*;
    if path.iter().any(|part| {
        ["pwsh-preview", "7-preview", "pwsh-preview.exe"]
            .iter()
            .any(|name| part.eq_ignore_ascii_case(name))
    }) {
        return Preview;
    }
    let version = version
        .map(str::to_owned)
        .filter(|s| !s.is_empty())
        .or_else(|| super::version::product_version(path));
    if let Some(version) = version {
        let version = version.split('+').next().unwrap_or_default();
        if version.to_ascii_lowercase().contains("preview") {
            return Preview;
        }
        if version.split('.').next() == Some("7")
            && version.split('.').all(|s| s.parse::<u32>().is_ok())
        {
            return PowerShell;
        }
    }
    OtherPowerShell(path.to_string_lossy().into_owned())
}

fn scan(prefs: &Preferences, loc: &Locations, reg: registry::Registry) -> Probe {
    use ShellId::*;
    let mut found = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut add = |id: Option<ShellId>, path: PathBuf, version: Option<&str>| {
        if executable(&path) && seen.insert(path.to_string_lossy().to_lowercase()) {
            found.push((id.unwrap_or_else(|| classify(&path, version)), path));
        }
    };
    for (dir, version) in reg.powershell {
        add(None, PathBuf::from(dir).join("pwsh.exe"), Some(&version));
    }
    let mut packaged = false;
    let mut seen_shims = Vec::new();
    for (id, version, alias, app, exe) in [
        (
            PowerShell,
            "7",
            "Microsoft.PowerShell_8wekyb3d8bbwe",
            "pwsh",
            "pwsh.exe",
        ),
        (
            Preview,
            "7-preview",
            "Microsoft.PowerShellPreview_8wekyb3d8bbwe",
            "pwsh-preview",
            "pwsh-preview.exe",
        ),
    ] {
        add(
            Some(id.clone()),
            loc.program_files
                .join("PowerShell")
                .join(version)
                .join("pwsh.exe"),
            None,
        );
        let alias = loc.apps.join(alias);
        packaged |= executable(&alias.join(exe));
        add(Some(id.clone()), alias.join(exe), None);
        if id == Preview {
            packaged |= executable(&alias.join("pwsh.exe"));
            add(Some(Preview), alias.join("pwsh.exe"), None);
        }
        // A generic shim alone does not identify the release channel.
        let scoop_program = loc.scoop.join("apps").join(app).join(r"current\pwsh.exe");
        if !executable(&scoop_program) {
            add(
                (id == Preview).then_some(Preview),
                loc.scoop.join("shims").join(exe),
                None,
            );
        } else {
            add(Some(id.clone()), scoop_program, None);
            seen_shims.push(loc.scoop.join("shims").join(exe));
        }
        add(
            (id == Preview).then_some(Preview),
            loc.tools.join(exe),
            None,
        );
    }
    seen.extend(
        seen_shims
            .iter()
            .map(|p| p.to_string_lossy().to_lowercase()),
    );
    // The same executable can serve many distributions, or cmd and MSYS.
    let mut add = |id, path: PathBuf| {
        if executable(&path) {
            found.push((id, path))
        }
    };
    add(
        WindowsPowerShell,
        loc.system.join(r"WindowsPowerShell\v1.0\powershell.exe"),
    );
    let cmd = loc.system.join("cmd.exe");
    add(Cmd, cmd.clone());
    for root in reg.git {
        add(GitBash, PathBuf::from(root).join(r"bin\bash.exe"));
    }
    for dir in &loc.path {
        add(Nu, dir.join("nu.exe"));
        if executable(&dir.join("git.exe"))
            && let Some(root) = dir.parent()
        {
            add(GitBash, root.join(r"bin\bash.exe"));
        }
    }
    let mut distributions = reg.distributions;
    distributions.sort_by_key(|(name, ..)| name.to_lowercase());
    for (name, guid, state) in distributions {
        if let Some(id) = ShellId::distribution(name, guid, state) {
            add(id, loc.system.join("wsl.exe"));
        }
    }
    if config::check_launcher(&loc.msys, MSYS_SCRIPT).is_ok() {
        add(Msys2, cmd);
    }
    for root in reg.cygwin {
        add(Cygwin, PathBuf::from(root).join(r"bin\bash.exe"));
    }
    for dir in &loc.path {
        let apps = dir
            .components()
            .map(|p| p.as_os_str().to_ascii_lowercase())
            .eq(loc
                .apps
                .components()
                .map(|p| p.as_os_str().to_ascii_lowercase()));
        for exe in ["pwsh.exe", "pwsh-preview.exe"] {
            let path = dir.join(exe);
            if apps && packaged
                || !executable(&path)
                || !seen.insert(path.to_string_lossy().to_lowercase())
            {
                continue;
            }
            let id = if apps {
                OtherPowerShell(path.to_string_lossy().into_owned())
            } else {
                classify(&path, None)
            };
            found.push((id, path));
        }
    }
    let resolved = prefs
        .manual
        .iter()
        .filter_map(|m| resolve(&m.program, &loc.path).map(|path| (m.program.clone(), path)))
        .collect();
    Probe { found, resolved }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local_shell::{Manual, Target};

    #[test]
    fn fixed_launcher_requires_a_trusted_directory_and_script() {
        use super::super::storage::Storage;
        use std::fs;
        use windows_sys::Win32::{
            Foundation::LocalFree,
            Security::{Authorization::*, *},
        };
        let root = std::env::temp_dir().join(crate::new_id().unwrap());
        fs::create_dir(&root).unwrap();
        let store = Storage::open_profile(&root).unwrap();
        let dir = root.join(".moke");
        let file = dir.join("msys2_shell.cmd");
        fs::write(&file, []).unwrap();
        fs::write(dir.join("cmd.exe"), []).unwrap();
        let loc = Locations {
            system: dir.clone(),
            program_files: dir.clone(),
            apps: dir.clone(),
            scoop: dir.clone(),
            tools: dir.clone(),
            path: vec![],
            msys: dir.clone(),
        };
        let offered = || {
            scan(&Preferences::default(), &loc, Default::default())
                .found
                .iter()
                .any(|(id, _)| *id == ShellId::Msys2)
        };
        assert!(offered());
        for (path, right) in [(&file, "0x2"), (&dir, "0x40")] {
            let path = wide(path.as_os_str());
            let mut saved = std::ptr::null_mut();
            let mut changed = std::ptr::null_mut();
            // A grant to the null SID exercises the policy without giving
            // another account write or delete-child access to the fixture.
            let sddl = wide(format!("D:P(A;;FR;;;WD)(A;;{right};;;S-1-0-0)").as_ref());
            let flags = DACL_SECURITY_INFORMATION;
            // SAFETY: both descriptors live until the original ACL is restored.
            unsafe {
                assert_eq!(
                    GetNamedSecurityInfoW(
                        path.as_ptr(),
                        SE_FILE_OBJECT,
                        flags,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        &mut saved
                    ),
                    0
                );
                assert_ne!(
                    ConvertStringSecurityDescriptorToSecurityDescriptorW(
                        sddl.as_ptr(),
                        SDDL_REVISION_1,
                        &mut changed,
                        std::ptr::null_mut()
                    ),
                    0
                );
                assert_ne!(
                    SetFileSecurityW(
                        path.as_ptr(),
                        flags | PROTECTED_DACL_SECURITY_INFORMATION,
                        changed
                    ),
                    0
                );
                let allowed = offered();
                assert_ne!(SetFileSecurityW(path.as_ptr(), flags, saved), 0);
                LocalFree(saved);
                LocalFree(changed);
                assert!(!allowed);
            }
            assert!(offered());
        }
        drop(store);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn executable_suffix_is_appended_even_after_a_dot() {
        let dir = std::env::temp_dir().join(format!("moke-suffix-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        for f in [
            "tool",
            "tool.exe",
            "tool.3",
            "tool.3.exe",
            "script",
            "only.cmd",
            "only.bat",
        ] {
            std::fs::write(dir.join(f), []).unwrap();
        }
        for (name, expected) in [
            ("tool", "tool.exe"),
            ("tool.3", "tool.3.exe"),
            ("only", "only.bat"),
            ("only.cmd", "only.cmd"),
            ("only.bat", "only.bat"),
        ] {
            assert_eq!(
                resolve(name, std::slice::from_ref(&dir)).unwrap(),
                dir.join(expected)
            );
        }
        assert!(resolve("script", std::slice::from_ref(&dir)).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn preview_and_unidentified_paths_cannot_become_stable() {
        let root = std::env::temp_dir().join(format!("moke-preview-{}", std::process::id()));
        let loc = Locations {
            system: root.clone(),
            program_files: root.clone(),
            apps: root.join("WindowsApps"),
            scoop: root.clone(),
            tools: root.join("tools"),
            path: vec![
                root.join(r"pwsh-preview\bin"),
                root.join(r"apps\pwsh-preview\current"),
                root.join("WindowsApps"),
                root.join("other"),
            ],
            msys: root.clone(),
        };
        for dir in &loc.path {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join("pwsh.exe"), []).unwrap();
        }
        let package = loc.apps.join("Microsoft.PowerShellPreview_8wekyb3d8bbwe");
        std::fs::create_dir(&package).unwrap();
        std::fs::write(package.join("pwsh.exe"), []).unwrap();
        std::fs::write(root.join("cmd.exe"), []).unwrap();
        let mut p = Preferences::default();
        let c = scan(&p, &loc, Default::default()).merge(&mut p);
        assert_eq!(c.automatic, Some(ShellId::Cmd));
        assert_eq!(c.shells.len(), 3);
        assert_eq!(c.shells[0].id, ShellId::Preview);
        assert!(matches!(c.shells[1].id, ShellId::OtherPowerShell(_)));
        assert_eq!(
            classify(Path::new("pwsh.exe"), Some("7.8.0-preview.1")),
            ShellId::Preview
        );
        assert_eq!(
            classify(Path::new("pwsh.exe"), Some("7.7.1+build")),
            ShellId::PowerShell
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn isolated_locations_and_registry_snapshot() {
        let root = std::env::temp_dir().join(format!("moke-scan-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let loc = Locations {
            system: root.clone(),
            program_files: root.clone(),
            apps: root.clone(),
            scoop: root.clone(),
            tools: root.clone(),
            path: vec![root.join(r"Git\cmd")],
            msys: root.clone(),
        };
        let mut p = Preferences::default();
        let alias = r"Microsoft.PowerShell_8wekyb3d8bbwe\pwsh.exe";
        for f in [
            alias,
            r"other\pwsh.exe",
            r"test\pwsh.exe",
            r"Git\cmd\git.exe",
            r"Git\bin\bash.exe",
            r"Git\usr\bin\bash.exe",
            "wsl.exe",
        ] {
            std::fs::create_dir_all(root.join(f).parent().unwrap()).unwrap();
            std::fs::write(root.join(f), []).unwrap();
        }
        let first = scan(&p, &loc, Default::default()).merge(&mut p);
        assert_eq!(first.shells[0].program, Some(root.join(alias)));
        assert_eq!(
            first.shells[1].program,
            Some(root.join(r"Git\bin\bash.exe"))
        );
        p.manual.push(Manual {
            id: "1".into(),
            name: "tool".into(),
            program: "git".into(),
            arguments: "--help".into(),
            directory: None,
            hidden: false,
            icon: "T".into(),
            extra: Default::default(),
        });
        p.default = Target::Local(ShellId::Manual("1".into()));
        let reg = registry::Registry {
            powershell: vec![
                (root.join("test").into(), "7-preview".into()),
                (root.join("other").into(), "7".into()),
            ],
            distributions: registry::modern_snapshot(&root),
            ..Default::default()
        };
        let c = scan(&p, &loc, reg).merge(&mut p);
        assert_eq!(c.shells.len(), 5);
        assert_eq!(c.shells[0].program, Some(root.join(r"other\pwsh.exe")));
        assert_eq!(c.shells[1].id, ShellId::Preview);
        assert_eq!(c.shells[3].id.intrinsic_name(), Some("Test"));
        assert_eq!(c.shells[4].program, Some(root.join(r"Git\cmd\git.exe")));
        assert_eq!(c.menu(&p.default, &[])[0], p.default);
        std::fs::remove_dir_all(root).unwrap();
    }
}
