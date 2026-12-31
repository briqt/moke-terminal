# Copyright (C) 2026 郑州墨客智能科技有限公司
# SPDX-License-Identifier: GPL-3.0-or-later

"""Verify individual safety checks against disposable copies of this crate."""
import os
import shutil
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
CASES = [
    ("barrier", "self.barrier(raw);", "self.clear();",
     "tab_and_enter_hold_only_the_proven_line"),
    ("question", "self.answering = true;", "self.answering = false;",
     "answer_then_eleven_real_echoes"),
    ("input provenance", "source != Source::Key", "false",
     "secrets_and_discontinuities_invalidate_trust"),
    ("verified echo", "self.proof.witness.is_some_and(|end| self.ack >= end)", "true",
     "late_lower_bound_never_duplicates_or_authorizes_early"),
    ("lower bound", "n >= required && (work.agrees", "(work.agrees",
     "late_lower_bound_never_duplicates_or_authorizes_early"),
    ("ambiguity", "self.authorized() && !self.ambiguous", "self.authorized()",
     "insertion_backspace_cursor_styles_and_duplicate_prefixes"),
    ("hysteresis", " || (self.enabled && self.rtt > DISABLE)", "",
     "threshold_hysteresis_and_unbounded_wait"),
    ("pending indication", "cell.underline = true", "cell.underline = false",
     "threshold_hysteresis_and_unbounded_wait"),
    ("healthy delay", "self.rtt.saturating_mul(2)", "self.rtt",
     "steady_typing_on_a_healthy_link_is_never_marked"),
    ("other scripts", "(source == Source::Key && beyond_ascii(bytes))", "false",
     "other_scripts_follow_what_is_shown_without_taking_it_back"),
    ("bound", "self.queue.len() == CAPACITY", "false",
     "limits_and_invalid_reports_fail_closed"),
]


def main():
    with tempfile.TemporaryDirectory() as temp:
        work = Path(temp)
        for name in ("Cargo.toml", "Cargo.lock", "rust-toolchain.toml"):
            shutil.copyfile(ROOT / name, work / name)
        shutil.copytree(ROOT / "crates", work / "crates")
        source = work / "crates/moke-mosh/src/predict/echo.rs"
        original = source.read_text(encoding="utf-8")
        for rule, old, new, test in CASES:
            if original.count(old) != 1:
                raise RuntimeError(f"Expected one mutation site for {rule}")
            source.write_text(original.replace(old, new), encoding="utf-8")
            group = "redraw" if rule == "question" else "behavior"
            path = f"predict::tests::{group}::{test}"
            result = subprocess.run(
                ["cargo", "test", "--locked", "--offline", "-p", "moke-mosh",
                 "--lib", "--", "--exact", path],
                cwd=work, env=dict(os.environ, CARGO_TARGET_DIR=str(work / "target")),
                text=True, capture_output=True, timeout=180,
            )
            if result.returncode == 0 or f"test {path} ... FAILED" not in result.stdout:
                raise RuntimeError((rule, result.stdout, result.stderr))
            print(f"{rule}: detected by {test}")


if __name__ == "__main__":
    main()
