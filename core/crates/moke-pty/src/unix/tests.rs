// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::time::Duration;
use tokio::time::timeout;

fn script(text: &str) -> Program {
    Program {
        program: "/bin/sh".into(),
        clear_environment: true,
        args: vec!["-c".into(), text.into()],
        directory: Some(std::env::temp_dir()),
        environment: vec![
            ("HOME".into(), std::env::temp_dir().into()),
            ("ENV".into(), "".into()),
        ],
    }
}
const SIZE: Size = Size { cols: 85, rows: 27 };
const LIMIT: Duration = Duration::from_secs(10);

async fn through(output: &mut Output, end: &str) -> String {
    let mut data = vec![];
    while let Some(chunk) = output.read().await.unwrap() {
        data.extend(chunk);
        if data.windows(end.len()).any(|w| w == end.as_bytes()) {
            break;
        }
    }
    String::from_utf8(data).unwrap()
}

#[tokio::test]
async fn controlling_terminal_resizes_edits_utf8_and_drains_the_final_write() {
    timeout(LIMIT, async {
        let program = script("test -t 0 && test -t 1 && test -t 2 || exit 1; stty size </dev/tty; stty -echo erase '^?'; printf READY; IFS= read -r line; stty size; printf '<%s>' \"$line\"; exit 17");
        let (control, mut output, mut input) = spawn(&program,SIZE).unwrap();
        let start = through(&mut output, "READY").await;
        assert!(start.contains("27 85"), "{start:?}");
        assert_eq!(control.foreground().await, Foreground::Idle);
        let process = control.process();
        assert_eq!(process.directory().await.unwrap().canonicalize().unwrap(), std::env::temp_dir().canonicalize().unwrap());
        control.resize(Size {cols: 91, rows: 32}).await.unwrap();
        input.write("正常删\x7f\r".as_bytes()).await.unwrap();
        assert_eq!(control.exited().await,17);
        assert!(process.directory().await.is_none());
        control.finish();
        assert_eq!(through(&mut output, "<正常>").await, "32 91\r\n<正常>");
        assert!(output.read().await.unwrap().is_none());
    }).await.unwrap()
}

#[tokio::test]
async fn the_program_in_front_has_a_name_even_if_the_first_of_a_pipeline_has_ended() {
    timeout(LIMIT, async {
        let program = script("set -m; printf READY; read -r line; true | sleep 1; printf AGAIN; read -r line");
        let (control, mut output, mut input) = spawn(&program, SIZE).unwrap();
        through(&mut output, "READY").await;
        let process = control.process();
        assert_eq!(process.program().await.as_deref(), Some(""));
        input.write(b"\r").await.unwrap();
        while process.program().await.as_deref() != Some("sleep") {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(process.program().await.as_deref(), Some("sleep"));
        through(&mut output, "AGAIN").await;
        assert_eq!(process.program().await.as_deref(), Some(""));
        control.close();
        control.exited().await;
        assert_eq!(process.program().await, None);
    }).await.unwrap()
}

#[tokio::test]
async fn closing_bypasses_blocked_io_and_reaps_a_child_ignoring_hangup() {
    timeout(LIMIT, async {
        let program = script("trap '' HUP; printf READY; while :; do printf '0123456789'; done");
        let (control, mut output, mut input) = spawn(&program, SIZE).unwrap();
        assert!(through(&mut output, "READY").await.contains("READY"));
        let mut write = std::pin::pin!(input.write(&[1; 1 << 20]));
        tokio::select! {
            biased;
            result = &mut write => panic!("unexpected write: {result:?}"),
            _ = output.read() => {}
        }
        control.close();
        control.close();
        let _ = write.await;
        assert_eq!(control.exited().await, 128 + libc::SIGKILL as u32);
        let mut status = 0;
        // SAFETY: this worker's child must have been reaped before publication.
        assert_eq!(
            unsafe { libc::waitpid(control.process_id() as _, &mut status, libc::WNOHANG) },
            -1
        );
        assert_eq!(
            io::Error::last_os_error().raw_os_error(),
            Some(libc::ECHILD)
        );
    })
    .await
    .unwrap()
}
