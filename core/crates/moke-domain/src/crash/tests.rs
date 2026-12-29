// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

const ID: &str = "12345678123456781234567812345678";
const UTC: &str = "2026-01-01T00:00:00.000Z";

fn capture(fault: Fault) -> Capture {
    Capture {
        build: Build {
            version: [1, 2, 3, 4],
            os: [10, 0, 12345],
            arch: Architecture::X64,
            debug: false,
        },
        fault,
    }
}

#[test]
fn only_numeric_evidence_can_cross_both_boundaries() {
    let source = source_key("/home/private/build/worker.rs");
    assert_eq!(source, source_key(r"C:\Users\private\build\worker.rs"));
    let mut fingerprints = Vec::new();
    for (fault, kind) in [
        (Fault::Panic { source, line: 24 }, "uncaught"),
        (Fault::Panic { source, line: 38 }, "uncaught"),
        (Fault::Native { code: 0xc0000005 }, "native_crash"),
        (
            Fault::Managed {
                code: 1,
                exception: ManagedClass::OutOfMemoryException,
                offsets: vec![],
            },
            "oom",
        ),
        (
            Fault::Managed {
                code: 2,
                exception: ManagedClass::Exception,
                offsets: vec![u32::MAX; MAX_FRAMES],
            },
            "uncaught",
        ),
    ] {
        let bytes = capture(fault).encode(ID, UTC).unwrap();
        let wire = Capture::read(&bytes, ID, UTC).unwrap();
        assert_eq!(wire["kind"], kind);
        assert_eq!(wire["appVersion"], "1.2.3.4");
        assert_eq!(wire["abi"], "x64");
        assert!(!wire.to_string().contains("private"));
        assert!(wire.get("_capture").is_none());
        assert!(
            bytes.len() <= MAX_BYTES && wire["stackTrace"].as_str().unwrap().len() <= 32 * 1024
        );
        fingerprints.push(wire["fingerprint"].clone());
        let mut disk: Value = serde_json::from_slice(&bytes).unwrap();
        for key in [
            "stackTrace",
            "summary",
            "breadcrumbs",
            "abi",
            "reportId",
            "extra",
        ] {
            let mut edited = disk.clone();
            edited[key] = json!("token=private");
            assert!(Capture::read(&serde_json::to_vec(&edited).unwrap(), ID, UTC).is_none());
        }
        disk["_capture"]["secret"] = json!("private");
        assert!(Capture::read(&serde_json::to_vec(&disk).unwrap(), ID, UTC).is_none());
    }
    assert_eq!(fingerprints[0], fingerprints[1]);
    assert_ne!(fingerprints[1], fingerprints[2]);
    assert!(
        capture(Fault::Managed {
            code: 0,
            exception: ManagedClass::Exception,
            offsets: vec![0; MAX_FRAMES + 1]
        })
        .encode(ID, UTC)
        .is_none()
    );
}

#[test]
fn cooldown_suppresses_only_consecutive_failures() {
    for (times, show) in [
        (&[20_000, 10_000][..], true),
        (&[20_000, 10_000, 0], false),
        (&[20_001, 10_000, 0], true),
        (&[20_000, 10_001, 0], true),
    ] {
        assert_eq!(allow_notice(times), show);
    }
}
