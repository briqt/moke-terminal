// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Drive the UI queue one message at a time. The real PTY and clipboard
//! provider run independently, but neither decides when the worker resumes.
use super::*;
use crate::unix::host::choices::tests::{Bell, alone, open};
use moke_kernel::session::Session;

const LIMIT: Duration = Duration::from_secs(12);

fn with_shell(
    test: impl AsyncFn(&mut Window<'_, Bell>, &Host<Bell>, &mut mpsc::Receiver<Work>, Focus),
) {
    for split in [false, true] {
        alone(async |w| {
            tokio::time::timeout(LIMIT, async {
                open(w, 1).await;
                if split {
                    open(w, 2).await;
                }
                let focus = Focus {
                    view: 1,
                    binding: 1,
                    attempt: w.panes[&1].attempt,
                    question: 0,
                };
                // The session monitor has its own queue. Only the UI and
                // completions of these paste requests use this channel.
                let (tx, mut rx) = mpsc::channel(8);
                w.tx = tx.clone();
                let ui = Host {
                    tx,
                    shared: w.shared.clone(),
                    worker: None,
                };
                assert_eq!(ui.surface(focus, INITIAL_SIZE), OK);
                assert_eq!(ui.current(focus), OK);
                if split {
                    let other = Focus {
                        view: 2,
                        binding: 2,
                        attempt: w.panes[&2].attempt,
                        question: 0,
                    };
                    assert_eq!(ui.surface(other, INITIAL_SIZE), OK);
                }
                while let Ok(work) = rx.try_recv() {
                    w.handle(work).await;
                }
                assert!(w.input_target(focus).is_ok());
                test(w, &ui, &mut rx, focus).await;
                if split {
                    assert!(w.panes[&2].context.visible);
                    assert!(w.panes[&2].transfer.is_none() && w.panes[&2].early.is_empty());
                }
            })
            .await
            .unwrap();
        });
    }
}

// Exercise both a disappearing terminal and a switch between visible ones.
fn leave(w: &Window<'_, Bell>, ui: &Host<Bell>, f: Focus) -> i32 {
    if let Some(other) = w.surface(2) {
        ui.current(other.focus)
    } else {
        ui.withdraw(f)
    }
}

fn return_to(w: &Window<'_, Bell>, ui: &Host<Bell>, mut f: Focus) -> Focus {
    if w.surface(2).is_none() {
        f.binding += 1;
        assert_eq!(ui.surface(f, INITIAL_SIZE), OK);
    }
    assert_eq!(ui.current(f), OK);
    f
}

fn enter() -> VtInput {
    VtInput::Physical {
        key: "ENTER".into(),
        modifiers: 0,
    }
}

fn interrupt() -> VtInput {
    VtInput::Character {
        scalar: 99,
        physical: true,
        modifiers: 4,
    }
}

#[derive(Clone, Copy)]
enum Stop {
    Reading,
    Loaded,
    Sent,
    Encoding,
    AlreadyQueued,
    Interrupt,
}

fn interrupted(at: Stop) {
    with_shell(async |w, ui, rx, f| {
        let session = w.panes[&1].session.clone();
        // Wait until a real reader owns the terminal. Interrupting the
        // login shell during startup could end the session instead.
        w.write(
            f,
            None,
            Some("stty raw -echo; printf rea''dy; exec cat".to_owned().into()),
        )
        .await
        .unwrap();
        w.write(f, Some(enter()), None).await.unwrap();
        output(&session, "ready").await;
        let (release, held) = std::sync::mpsc::channel::<()>();
        let mut completion = None;
        match at {
            Stop::Encoding => {
                let (entered, ready) = oneshot::channel();
                assert_eq!(
                    ui.picture(f, move || {
                        let _ = entered.send(());
                        let _ = held.recv_timeout(LIMIT);
                        Err("paste.clipboard")
                    }),
                    OK
                );
                w.handle(rx.try_recv().unwrap()).await;
                ready.await.unwrap();
            }
            Stop::Sent => {
                assert_eq!(ui.text(f, "fragment", true), OK);
                w.handle(rx.try_recv().unwrap()).await;
                // A failed send can be waiting for the same worker as Enter.
                let Work::Prepared(_, cancel, _) = rx.recv().await.unwrap() else {
                    panic!()
                };
                completion = Some(Work::Pasted(f, cancel, Err("cancelled")));
            }
            _ => {
                assert_eq!(ui.begin_read(f, 7), OK);
                w.handle(rx.try_recv().unwrap()).await;
                if matches!(at, Stop::Loaded) {
                    ui.finish_read(7, Ok(ClipboardData::Text("item".to_owned().into())));
                    completion = Some(rx.recv().await.unwrap());
                    assert!(matches!(completion, Some(Work::Loaded(..))));
                }
            }
        }
        let before = session.place().await.unwrap();
        assert_eq!(ui.key(f, enter()), OK);
        if matches!(at, Stop::AlreadyQueued) {
            w.handle(rx.try_recv().unwrap()).await;
            assert_eq!(w.panes[&1].early.len(), 1);
            assert_eq!(ui.text(f, "suffix", false), OK);
        }
        if matches!(at, Stop::Interrupt) {
            assert_eq!(ui.key(f, interrupt()), OK);
        } else {
            assert_eq!(leave(w, ui, f), OK);
        }
        if let Some(done) = completion {
            w.handle(done).await;
        }
        w.handle(rx.try_recv().unwrap()).await;
        assert_eq!(
            session.place().await.unwrap(),
            before,
            "Enter reached the shell"
        );
        w.handle(rx.try_recv().unwrap()).await;
        drop(release);
        assert!(w.panes[&1].transfer.is_none() && w.panes[&1].early.is_empty());
        let back = return_to(w, ui, f);
        loop {
            let work = rx.try_recv().unwrap();
            let showing = matches!(work, Work::Current(..));
            w.handle(work).await;
            if showing {
                break;
            }
        }
        let before = session.place().await;
        w.write(back, Some(enter()), None).await.unwrap();
        assert_ne!(session.place().await, before);
    });
}

#[test]
fn switch_during_clipboard_read() {
    interrupted(Stop::Reading);
}
#[test]
fn switch_after_clipboard_result_before_enter() {
    interrupted(Stop::Loaded);
}
#[test]
fn switch_after_send_result_before_enter() {
    interrupted(Stop::Sent);
}
#[test]
fn switch_during_picture_encoding() {
    interrupted(Stop::Encoding);
}
#[test]
fn switch_after_enter_was_deferred() {
    interrupted(Stop::AlreadyQueued);
}
#[test]
fn interrupt_after_enter_during_read() {
    interrupted(Stop::Interrupt);
}

#[test]
fn full_queue_does_not_cancel_a_paste_without_its_stop() {
    with_shell(async |w, ui, rx, f| {
        assert_eq!(ui.begin_read(f, 1), OK);
        w.handle(rx.try_recv().unwrap()).await;
        for _ in 0..8 {
            assert_eq!(ui.post(Work::Check), OK);
        }
        assert_eq!(ui.key(f, interrupt()), BUSY);
        assert_eq!(leave(w, ui, f), BUSY);
        assert!(
            !w.panes[&1]
                .transfer
                .as_ref()
                .unwrap()
                .cancel
                .load(Ordering::Acquire)
        );
    });
}

async fn output(session: &Session, needle: &'static str) {
    let mut through = 0;
    loop {
        let snapshot = session.next(through).await.unwrap();
        through = snapshot.through;
        if session
            .turn(move |d| d.terminal().transcript_text().unwrap().contains(needle))
            .await
            .unwrap()
        {
            return;
        }
    }
}

#[test]
fn switching_after_the_first_chunk_closes_the_bracket_without_enter() {
    partial_paste(true);
    partial_paste(false);
}

fn partial_paste(bracketed: bool) {
    with_shell(async |w, ui, rx, f| {
        let session = w.panes[&1].session.clone();
        let (mode, count, opening, closing) = if bracketed {
            ("h", 7, "\x1b[200~", "\x1b[201~")
        } else {
            ("l", 1, "", "")
        };
        let command = format!(
            r#"stty raw -echo; printf '\033[?2004{mode}rea%s\n' dy; head -c 2048 > first; printf 'par%s\n' t; head -c {count} > tail; printf 'fin%s\n' ished; exec cat"#
        );
        w.write(f, None, Some(command.into())).await.unwrap();
        w.write(f, Some(enter()), None).await.unwrap();
        output(&session, "ready").await;
        assert_eq!(ui.text(f, &"x".repeat(10000), true), OK);
        w.handle(rx.try_recv().unwrap()).await;
        let Work::Prepared(_, cancel, Ok((paste, _))) = rx.recv().await.unwrap() else {
            panic!()
        };
        let opened = w.panes[&1].transfer.as_ref().unwrap().opened.clone();
        // Poll only the first chunk. Wait for the reader to take it, never
        // for an estimated interval between two writes.
        let mut send = Box::pin(crate::transfer::send(
            paste,
            cancel,
            Flag::default(),
            opened.clone(),
        ));
        assert!(
            send.as_mut()
                .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
                .is_pending()
        );
        output(&session, "part").await;
        assert_eq!(opened.load(Ordering::Acquire), bracketed);
        assert_eq!(ui.key(f, enter()), OK);
        assert_eq!(leave(w, ui, f), OK);
        let back = return_to(w, ui, f);
        assert_eq!(ui.text(back, "!", false), OK);
        while let Ok(work) = rx.try_recv() {
            w.handle(work).await;
        }
        assert!(send.await.is_err());
        output(&session, "finished").await;
        let home = w.isolated_home.as_ref().unwrap();
        assert_eq!(
            std::fs::read(home.join("first")).unwrap(),
            format!("{opening}{}", "x".repeat(2048 - opening.len())).as_bytes()
        );
        assert_eq!(
            std::fs::read(home.join("tail")).unwrap(),
            format!("{closing}!").as_bytes()
        );
    });
}

#[test]
fn clipboard_failure_cannot_release_an_enter_still_in_the_worker_queue() {
    with_shell(async |w, ui, rx, f| {
        let session = w.panes[&1].session.clone();
        ui.activity(1, 1, false);
        w.handle(rx.try_recv().unwrap()).await;
        w.refresh().await;
        assert_eq!(ui.begin_read(f, 1), OK);
        w.handle(rx.try_recv().unwrap()).await;
        ui.finish_read(1, Err("paste.clipboard"));
        let failed = rx.recv().await.unwrap();
        let before = session.place().await;
        assert_eq!(ui.key(f, enter()), OK);
        ui.activity(0, 2, false);
        w.handle(failed).await;
        w.handle(rx.try_recv().unwrap()).await;
        assert_eq!(session.place().await, before);
        w.handle(rx.try_recv().unwrap()).await;
        ui.activity(2, 3, false);
        w.handle(rx.try_recv().unwrap()).await;
        assert_eq!(ui.key(f, enter()), OK);
        w.handle(rx.try_recv().unwrap()).await;
        assert_ne!(session.place().await, before);
    });
}

#[test]
fn a_return_only_follows_a_complete_line() {
    for seed in [7, 149, 303] {
        exercise_order(seed);
    }
}

fn exercise_order(seed: u64) {
    use model::Event::*;
    with_shell(async |w, ui, rx, mut f| {
        record(w, f).await;
        ui.activity(1, 1, false);
        w.handle(rx.try_recv().unwrap()).await;
        w.refresh().await;

        let mut expected = String::new();
        let mut history = vec![];
        for (i, line) in model::lines(seed).enumerate() {
            let n = i as u64 * 2 + 2;
            history.push(line);
            assert_eq!(ui.text(f, "a", false), OK);
            w.handle(rx.try_recv().unwrap()).await;
            expected.push('a');
            assert_eq!(ui.begin_read(f, n), OK);
            w.handle(rx.try_recv().unwrap()).await;
            let reply = match line.event {
                Failed => Err("paste.clipboard"),
                Empty => Ok(""),
                Prompt => Ok("b\nc"),
                _ => Ok("b"),
            };
            ui.finish_read(n, reply.map(|s| ClipboardData::Text(s.to_owned().into())));
            let mut ready = rx.recv().await.unwrap();
            assert!(matches!(ready, Work::Loaded(..)));
            if line.event == Prompt {
                w.handle(ready).await;
                ready = rx.recv().await.unwrap();
                assert!(matches!(ready, Work::Prepared(..)));
            }
            if line.second {
                assert_eq!(ui.begin_read(f, n + 1), OK);
                ui.finish_read(n + 1, Ok(ClipboardData::Text("c".to_owned().into())));
            }
            for _ in 0..line.letters {
                assert_eq!(ui.text(f, "x", false), OK);
            }
            assert_eq!(ui.key(f, enter()), OK);
            for _ in 0..line.taken {
                w.handle(rx.try_recv().unwrap()).await;
            }
            match line.event {
                Blur => {
                    ui.activity(0, n, false);
                    ui.activity(n + 1, n + 1, false);
                    assert_eq!(ui.text(f, "z", false), OK);
                    if line.refresh {
                        w.refresh().await;
                    }
                    expected.push_str("bz");
                }
                Interrupt => {
                    assert_eq!(ui.key(f, interrupt()), OK);
                    expected.push('\x03');
                }
                Rebind => {
                    if w.surface(2).is_some() && line.refresh {
                        assert_eq!(leave(w, ui, f), OK);
                        f = return_to(w, ui, f);
                    } else {
                        f.binding += 2;
                        assert_eq!(ui.surface(f, INITIAL_SIZE), OK);
                        assert_eq!(ui.current(f), OK);
                    }
                }
                Complete => {
                    expected.push('b');
                    if line.second {
                        expected.push('c');
                    }
                    expected.push_str(&"x".repeat(line.letters));
                    expected.push('\r');
                }
                Empty | Failed | Prompt => {}
            }
            w.handle(ready).await;
            if line.event == Blur {
                w.refresh().await;
            }
            while w.panes[&1].transfer.is_some() || !rx.is_empty() {
                let work = rx.recv().await.unwrap();
                w.handle(work).await;
            }
            // Fresh input is a delimiter, including after cancellation.
            assert_eq!(ui.text(f, "|", false), OK);
            w.handle(rx.try_recv().unwrap()).await;
            expected.push('|');
        }
        let actual = wire(w, f).await;
        for (index, (got, want)) in actual.split('|').zip(expected.split('|')).enumerate() {
            assert_eq!(
                got,
                want,
                "seed {seed}, line {index}: {:?}",
                history.get(index)
            );
        }
        assert_eq!(actual, expected, "seed {seed}");
    });
}

async fn record(w: &mut Window<'_, Bell>, f: Focus) {
    let session = w.panes[&f.view].session.clone();
    let reader = r#"stty raw -echo; printf '\033[?2004lrea%s\n' dy; exec cat > wire"#;
    w.write(f, None, Some(reader.to_owned().into()))
        .await
        .unwrap();
    w.write(f, Some(enter()), None).await.unwrap();
    output(&session, "ready").await;
}

async fn wire(w: &mut Window<'_, Bell>, f: Focus) -> String {
    w.write(f, None, Some("~".to_owned().into())).await.unwrap();
    let path = w.isolated_home.as_ref().unwrap().join("wire");
    loop {
        if let Ok(mut bytes) = std::fs::read_to_string(&path)
            && bytes.ends_with('~')
        {
            bytes.pop();
            return bytes;
        }
        tokio::task::yield_now().await;
    }
}

#[test]
fn a_paste_decision_precedes_the_next_word_in_the_same_queue() {
    with_shell(async |w, ui, rx, f| {
        record(w, f).await;
        let mut expected = String::new();
        for (i, r) in model::rounds(7).enumerate() {
            assert_eq!(ui.text(f, "b\nc", true), OK);
            w.handle(rx.try_recv().unwrap()).await;
            w.handle(rx.recv().await.unwrap()).await;
            let token = w.panes[&1]
                .transfer
                .as_ref()
                .unwrap()
                .asked
                .as_ref()
                .unwrap()
                .0;
            let answer = json!({"op":"pasteDecision","view":1,"token":token,"accept":r.accept});
            assert_eq!(
                ui.command(1 + i as u64, &serde_json::to_vec(&answer).unwrap()),
                OK
            );
            assert_eq!(ui.text(f, &r.after, false), OK);
            assert_eq!(ui.key(f, enter()), OK);
            while w.panes[&1].transfer.is_some() || !rx.is_empty() {
                w.handle(rx.recv().await.unwrap()).await;
            }
            if r.accept {
                expected.push_str("b\rc");
            }
            expected.push_str(&r.after);
            expected.push('\r');
        }
        assert_eq!(wire(w, f).await, expected);
    });
}

#[test]
fn a_full_queue_keeps_its_prefix_and_discards_return_up_to_completion() {
    with_shell(async |w, ui, rx, f| {
        record(w, f).await;
        let mut expected = String::new();
        for (i, r) in model::rounds(149).enumerate() {
            let id = 1 + i as u64;
            assert_eq!(ui.begin_read(f, id), OK);
            w.handle(rx.try_recv().unwrap()).await;
            for index in 0..EARLY + r.excess {
                // A paste in the retained prefix is older than the refusal.
                let paste = (r.accept && index == 17) || (index == EARLY && r.paste_at_limit);
                assert_eq!(ui.text(f, "x", paste), OK);
                w.handle(rx.try_recv().unwrap()).await;
            }
            ui.finish_read(id, Ok(ClipboardData::Text("a".to_owned().into())));
            // Complete the clipboard read, then hold the final send result.
            for _ in 0..2 {
                w.handle(rx.recv().await.unwrap()).await;
            }
            let sent = rx.recv().await.unwrap();
            assert!(matches!(sent, Work::Pasted(..)));
            assert_eq!(ui.key(f, enter()), OK);
            w.handle(sent).await;
            assert_eq!(ui.text(f, &r.after, false), OK);
            assert_eq!(ui.key(f, enter()), OK);
            while w.panes[&1].transfer.is_some() || !rx.is_empty() {
                w.handle(rx.recv().await.unwrap()).await;
            }
            expected.push('a');
            expected.push_str(&"x".repeat(EARLY));
            expected.push_str(&r.after);
            expected.push('\r');
        }
        let actual = wire(w, f).await;
        assert_eq!(actual.len(), expected.len());
        assert_eq!(actual, expected);
    });
}

#[test]
fn switching_back_separates_new_input_even_when_no_transfer_started() {
    with_shell(async |w, ui, rx, f| {
        record(w, f).await;
        assert_eq!(ui.begin_read(f, 1), OK);
        assert_eq!(ui.key(f, enter()), OK);
        assert_eq!(leave(w, ui, f), OK);
        let back = return_to(w, ui, f);
        assert_eq!(ui.text(back, "z", false), OK);

        // A temporarily unavailable destination refuses the read before
        // it can reserve a transfer. Returning can reuse the same binding.
        w.panes.get_mut(&f.view).unwrap().stage = Stage::Connecting;
        w.handle(rx.try_recv().unwrap()).await;
        w.panes.get_mut(&f.view).unwrap().stage = Stage::Ready;
        while let Ok(work) = rx.try_recv() {
            w.handle(work).await;
        }
        assert_eq!(wire(w, back).await, "z");
    });
}

#[test]
fn the_first_word_after_a_withdrawn_question_is_new_input() {
    with_shell(async |w, ui, rx, f| {
        record(w, f).await;
        assert_eq!(ui.text(f, "one\ntwo", true), OK);
        w.handle(rx.try_recv().unwrap()).await;
        w.handle(rx.recv().await.unwrap()).await;
        assert!(w.panes[&1].asks());
        let closed = || {
            let (mut data, mut n) = ([0; 8192], 0);
            while ui.poll(&mut data, &mut n) == OK {
                let event: Value = serde_json::from_slice(&data[..n]).unwrap();
                if event["event"] == "pasteConfirm" && event["value"]["closed"] == true {
                    return true;
                }
            }
            false
        };
        // Keep the session busy while a queued key dismisses the question.
        let session = w.panes[&1].session.clone();
        let (entered, ready) = oneshot::channel();
        let (release, held) = std::sync::mpsc::channel();
        let turn = tokio::spawn(async move {
            session
                .turn(move |_| {
                    let _ = entered.send(());
                    held.recv_timeout(LIMIT).is_ok()
                })
                .await
        });
        ready.await.unwrap();
        assert_eq!(ui.text(f, "x", false), OK);
        assert_eq!(ui.key(f, enter()), OK);
        let mut stop = Box::pin(w.handle(rx.try_recv().unwrap()));
        assert!(
            stop.as_mut()
                .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
                .is_pending()
        );
        // Type as soon as the UI is told to return the keyboard.
        let early = closed();
        if early {
            assert_eq!(ui.text(f, "new", false), OK);
        }
        release.send(()).unwrap();
        assert!(turn.await.unwrap().unwrap());
        stop.await;
        if !early {
            assert!(closed());
            assert_eq!(ui.text(f, "new", false), OK);
        }
        while let Ok(work) = rx.try_recv() {
            w.handle(work).await;
        }
        assert_eq!(wire(w, f).await, "new");
    });
}
