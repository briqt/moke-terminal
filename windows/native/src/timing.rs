// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Optional timings in isolated development runs. Record fixed stage names
//! only, in memory. No terminal contents, commands or key values.
#[cfg(debug_assertions)]
mod trace {
    use std::{
        io::Write,
        path::PathBuf,
        sync::{Mutex, OnceLock},
        time::SystemTime,
    };
    static HOME: OnceLock<Option<PathBuf>> = OnceLock::new();
    static LOG: Mutex<Vec<(u128, &'static str)>> = Mutex::new(Vec::new());

    fn home() -> Option<&'static PathBuf> {
        HOME.get_or_init(|| {
            if std::env::var_os("MOKE_TEST_TIMING")?.is_empty() {
                return None;
            }
            std::env::var_os("MOKE_TEST_HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        })
        .as_ref()
    }
    pub fn mark(stage: &'static str) {
        if home().is_none() {
            return;
        }
        let time = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_micros();
        if let Ok(mut rows) = LOG.lock()
            && rows.len() < 65_536
        {
            rows.push((time, stage));
        }
    }
    pub fn finish() {
        let Some(root) = home() else { return };
        let Ok(file) = std::fs::File::create_new(root.join("timings.csv")) else {
            return;
        };
        let mut writer = std::io::BufWriter::new(file);
        if let Ok(mut rows) = LOG.lock() {
            for (time, name) in rows.drain(..) {
                let _ = writeln!(writer, "{time},{name}");
            }
        }
    }
}
#[cfg(debug_assertions)]
pub use trace::*;
#[cfg(not(debug_assertions))]
pub fn mark(_: &'static str) {}
#[cfg(not(debug_assertions))]
pub fn finish() {}
