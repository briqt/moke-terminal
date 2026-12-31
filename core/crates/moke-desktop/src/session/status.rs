// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

pub use crate::status::{End, Foreground, Names, Status};
use moke_domain::session_row_field;
use serde_json::Value;

/// The second line of a row in words, so long after an app was given the row.
pub fn detail(row: &Value, elapsed: u64, chinese: bool) -> String {
    let word = |zh: &str, en: &str| if chinese { zh } else { en }.to_owned();
    let field = |key: &str| row[key].as_str().unwrap_or_default();
    if !field("message").is_empty() {
        return field("message").into();
    }
    let seconds = row["seconds"].as_u64().unwrap_or_default() + elapsed;
    let duration = match (seconds, chinese) {
        (..60, true) => format!("{seconds} 秒"),
        (..60, false) => format!("{seconds} s"),
        (..3600, true) => format!("{} 分钟", seconds / 60),
        (..3600, false) => format!("{} min", seconds / 60),
        (_, true) => format!("{} 小时", seconds / 3600),
        (_, false) => format!("{} h", seconds / 3600),
    };
    let program = field("program");
    let text = match field("detail") {
        "running" => format!("{program} · {duration}"),
        "working" if row["percent"].is_u64() => format!("{}%", row["percent"]),
        "working" | "fullScreen" => program.into(),
        "blocked" => word("需要处理", "Needs attention"),
        "permission" => word("等待授权", "Waiting for permission"),
        "answer" => word("等待回答", "Waiting for an answer"),
        "login" => word("等待登录", "Waiting for login"),
        "bell" => word("响铃", "Bell"),
        "notification" => word("通知", "Notification"),
        "done" if chinese => format!("已完成 · {duration}前"),
        "done" => format!("Done · {duration} ago"),
        "finished" => word("命令已结束", "Command finished"),
        "failed" => word("失败", "Failed"),
        "disconnected" => word("已断开", "Disconnected"),
        "ended" => word("已结束", "Ended"),
        _ => String::new(),
    };
    match &*text {
        "" if field("idle").is_empty() => session_row_field(field("directory")).into(),
        "" => field("idle").into(),
        _ => text,
    }
}

/// The same for an app that has the row as JSON and wants UTF-16. Returns how many units that
/// takes, and copies them if there is room for all. Zero if there is no such row.
#[cfg(any(windows, target_os = "macos"))]
pub fn copy_detail(row: &[u8], elapsed: u64, chinese: bool, out: &mut [u16]) -> usize {
    serde_json::from_slice(row).map_or(0, |row| {
        super::copy_text(&detail(&row, elapsed, chinese), out)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_second_line_says_what_the_program_says_first() {
        let path = "/".repeat(900);
        let row = json!({"detail":"output","directory":path});
        assert_eq!(detail(&row, 0, false).len(), path.len());
        for (row, zh, en) in [
            (
                json!({"detail":"blocked","message":"Continue?"}),
                "Continue?",
                "Continue?",
            ),
            (
                json!({"detail":"working","program":"build","percent":0}),
                "0%",
                "0%",
            ),
            (
                json!({"detail":"working","program":"build","percent":null}),
                "build",
                "build",
            ),
            (
                json!({"detail":"directory","idle":"","directory":"oops\nnext"}),
                "",
                "",
            ),
            (
                json!({"detail":"directory","idle":"","directory":"   "}),
                "",
                "",
            ),
            (
                json!({"detail":"output","idle":"","directory":"D:/src"}),
                "D:/src",
                "D:/src",
            ),
            (
                json!({"detail":"output","idle":"~","directory":"D:/src"}),
                "~",
                "~",
            ),
            (
                json!({"detail":"running","program":"make","seconds":30}),
                "make · 40 秒",
                "make · 40 s",
            ),
            (
                json!({"detail":"running","program":"make","seconds":170}),
                "make · 3 分钟",
                "make · 3 min",
            ),
            (
                json!({"detail":"done","seconds":7190}),
                "已完成 · 2 小时前",
                "Done · 2 h ago",
            ),
            (
                json!({"detail":"permission"}),
                "等待授权",
                "Waiting for permission",
            ),
        ] {
            assert_eq!(
                (detail(&row, 10, true), detail(&row, 10, false)),
                (zh.into(), en.into())
            );
        }
    }
}
