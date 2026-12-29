// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

async fn sample(kernel: &Kernel, body: &str) -> View {
    let bytes = format!("\x1b[H\x1b[2J$ hit\r\n{body}done").into_bytes();
    let mut v = shown(async |size| Shell::sample(kernel, 1, size, bytes).await).await;
    // Wait for the actual output without confirming a frame along the way.
    let shell = v.shell.as_mut().unwrap();
    while !shell
        .session
        .turn(|d| d.terminal().transcript_text().unwrap().contains("done"))
        .await
        .unwrap()
    {
        let snapshot = session::next(Some(shell)).await.unwrap();
        assert!(!snapshot.stage.terminal());
        shell.through = snapshot.through;
    }
    v
}

async fn search(v: &mut View) {
    v.find_command(
        1,
        Op::Find,
        &json!({"text":"hit","attempt":0,"paneSample":0}),
    )
    .await
    .unwrap();
    v.dirty = false;
    v.refresh().await.unwrap();
}

#[test]
fn finding_the_first_row_without_history_keeps_following_output() {
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(5), async {
            let mut v = sample(&kernel, "").await;
            v.refresh().await.unwrap();
            assert_eq!(v.frame.as_ref().unwrap().history, 0);
            search(&mut v).await;
            assert!(!v.find.marks.is_empty());
            v.close_find().await;
            let pinned = v
                .shell
                .as_ref()
                .unwrap()
                .session
                .turn(|d| d.terminal().reading())
                .await
                .unwrap();
            v.close(&kernel).await;
            assert_eq!(pinned, None);
        })
        .await
        .unwrap()
    })
}

#[test]
fn search_before_the_first_confirmed_frame_recovers_without_an_edit() {
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(5), async {
            let mut v = sample(&kernel, "hit\r\n").await;
            assert_eq!(v.shell.as_ref().unwrap().published, 0);
            search(&mut v).await;
            if v.dirty {
                v.dirty = false;
                v.refresh().await.unwrap();
            }
            let events = crate::tests::drain(&v.shared.events);
            let value = &events.iter().find(|e| e["event"] == "find").unwrap()["value"];
            assert_eq!(value["total"], 2, "{events:?}");
            assert!(!v.find.marks.is_empty());
            v.close(&kernel).await;
        })
        .await
        .unwrap()
    })
}

#[test]
fn jumping_to_the_oldest_hit_discards_the_fractional_scroll() {
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(5), async {
            let mut v = sample(&kernel, &format!("{}hit\r\n", "row\r\n".repeat(40))).await;
            v.refresh().await.unwrap();
            search(&mut v).await;
            let f = v.frame.as_ref().unwrap();
            let (lines, crop) = advance(f.first, f.history, 0, 8);
            v.shell.as_ref().unwrap().scroll(lines, f).await.unwrap();
            v.cropped = crop;
            v.refresh().await.unwrap();
            assert_eq!(v.cropped, 112);
            v.find_command(2, Op::FindStep, &json!({"query":1,"newer":false}))
                .await
                .unwrap();
            v.refresh().await.unwrap();
            let f = v.frame.as_ref().unwrap();
            assert!(f.first < -1);
            assert_eq!(f.first, -(f.history as i32));
            assert_eq!(v.cropped, 0);
            v.close(&kernel).await;
        })
        .await
        .unwrap()
    })
}
