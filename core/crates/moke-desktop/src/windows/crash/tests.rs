// Copyright (C) 2026 郑州墨客智能科技有限公司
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
        let report = Capture::read(&bytes, ID, UTC).unwrap();
        assert_eq!(report["kind"], kind);
        assert_eq!(report["appVersion"], "1.2.3.4");
        assert_eq!(report["abi"], "x64");
        assert!(!report.to_string().contains("private"));
        assert!(report.get("_capture").is_none());
        assert!(
            bytes.len() <= MAX_BYTES && report["stackTrace"].as_str().unwrap().len() <= 32 * 1024
        );
        fingerprints.push(report["fingerprint"].clone());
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
fn v1_matches_the_shared_example() {
    let example: Value = serde_json::from_str(include_str!(
        "../../../../../../app/src/test/resources/diag/crash-v1.json"
    ))
    .unwrap();
    let mut capture = capture(Fault::Native { code: 0xc0000005 });
    capture.build.version = [0, 1, 0, 0];
    capture.build.os = [10, 0, 26100];
    assert_eq!(capture.render(ID, UTC).unwrap(), example);
}
