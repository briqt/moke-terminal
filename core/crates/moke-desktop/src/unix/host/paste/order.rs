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
        let (mode, opening, closing) = if bracketed {
            ("h", "\x1b[200~", "\x1b[201~")
        } else {
            ("l", "", "")
        };
        let (part, count) = (2048 + opening.len(), closing.len() + 1);
        let command = format!(
            r#"stty raw -echo; printf '\033[?2004{mode}rea%s\n' dy; head -c {part} > first; printf 'par%s\n' t; head -c {count} > tail; printf 'fin%s\n' ished; exec cat"#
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
            format!("{opening}{}", "x".repeat(2048)).as_bytes()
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

/// Ends what is compared. No key and no bracket has it.
const END: char = '¶';

async fn wire(w: &mut Window<'_, Bell>, f: Focus) -> String {
    w.write(f, None, Some(END.to_string().into()))
        .await
        .unwrap();
    let path = w.isolated_home.as_ref().unwrap().join("wire");
    loop {
        if let Ok(mut bytes) = std::fs::read_to_string(&path)
            && bytes.ends_with(END)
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

/// A question of the window refuses whatever was pasted before.
fn question(ui: &Host<Bell>, f: Focus, id: u64) {
    let no = json!({"op":"pasteDecision","view":f.view,"token":0,"accept":false});
    assert_eq!(ui.command(id, no.to_string().as_bytes()), OK);
}

async fn settle(w: &mut Window<'_, Bell>, rx: &mut mpsc::Receiver<Work>) {
    while w.panes[&1].transfer.is_some() || !rx.is_empty() {
        assert!(!w.panes[&1].asks());
        let work = rx.recv().await.unwrap();
        w.handle(work).await;
    }
}

#[test]
fn a_question_of_the_window_refuses_a_paste_before_and_after_it_asks() {
    with_shell(async |w, ui, rx, f| {
        record(w, f).await;
        for (id, (text, asks)) in [("a\nb", true), ("a\nb", false), ("c", false)]
            .into_iter()
            .enumerate()
        {
            assert_eq!(ui.text(f, text, true), OK);
            w.handle(rx.try_recv().unwrap()).await;
            let mut prepared = rx.recv().await;
            if asks {
                w.handle(prepared.take().unwrap()).await;
                assert!(w.panes[&1].asks());
            }
            // Typed before, so it belongs to the paste.
            assert_eq!(ui.key(f, enter()), OK);
            question(ui, f, 1 + id as u64);
            assert_eq!(ui.text(f, "new", false), OK);
            assert_eq!(ui.key(f, enter()), OK);
            while let Ok(work) = rx.try_recv() {
                w.handle(work).await;
            }
            if let Some(work) = prepared {
                w.handle(work).await;
            }
            settle(w, rx).await;
        }
        assert_eq!(wire(w, f).await, "new\rnew\rc\rnew\r");
    });
}

#[test]
fn a_command_is_not_run_without_what_was_typed_before_the_second_question() {
    with_shell(async |w, ui, rx, f| {
        record(w, f).await;
        ui.activity(1, 1, false);
        w.handle(rx.try_recv().unwrap()).await;
        w.refresh().await;
        let mut expected = String::new();
        #[derive(PartialEq)]
        enum Window {
            Stays,
            /// Another window takes the keyboard for a while, and the worker sees that at once.
            Leaves,
            /// The worker sees it once the paste has given way.
            LeavesUnseen,
        }
        let mut n = 1;
        for (round, window) in [Window::Stays, Window::Leaves, Window::LeavesUnseen]
            .into_iter()
            .enumerate()
        {
            let id = round as u64 * 2 + 1;
            assert_eq!(ui.text(f, "a\nb", true), OK);
            w.handle(rx.try_recv().unwrap()).await;
            let prepared = rx.recv().await.unwrap();
            question(ui, f, id);
            assert_eq!(ui.text(f, "echo ", false), OK);
            if window != Window::LeavesUnseen {
                question(ui, f, id + 1);
            }
            while let Ok(work) = rx.try_recv() {
                w.handle(work).await;
            }
            if window != Window::Stays {
                n += 1;
                ui.activity(0, 2 * n, false);
                ui.activity(n, 2 * n + 1, false);
            }
            if window == Window::Leaves {
                w.refresh().await;
            }
            assert_eq!(ui.text(f, "reboot", false), OK);
            assert_eq!(ui.key(f, enter()), OK);
            // Some of it can still be in the channel when the paste gives way.
            let taken = match window {
                Window::Stays => 1,
                _ => 0,
            };
            for _ in 0..taken {
                w.handle(rx.try_recv().unwrap()).await;
            }
            w.handle(prepared).await;
            settle(w, rx).await;
            if window != Window::Leaves {
                expected.push_str("echo reboot\r");
            }
            assert_eq!(ui.text(f, "|", false), OK);
            settle(w, rx).await;
            expected.push('|');
        }
        assert_eq!(wire(w, f).await, expected);
    });
}

#[test]
fn a_refused_read_does_not_ask_after_the_window_was_left() {
    with_shell(async |w, ui, rx, f| {
        record(w, f).await;
        ui.activity(1, 1, false);
        w.handle(rx.try_recv().unwrap()).await;
        w.refresh().await;
        assert_eq!(ui.begin_read(f, 1), OK);
        assert_eq!(ui.key(f, enter()), OK);
        question(ui, f, 2);
        while let Ok(work) = rx.try_recv() {
            w.handle(work).await;
        }
        ui.finish_read(1, Ok(ClipboardData::Text("a\nb".to_owned().into())));
        let loaded = rx.recv().await.unwrap();
        ui.activity(0, 2, false);
        ui.activity(2, 3, false);
        w.handle(loaded).await;
        w.refresh().await;
        assert_eq!(ui.text(f, "new", false), OK);
        settle(w, rx).await;
        assert_eq!(wire(w, f).await, "new");
    });
}

#[test]
fn input_after_the_question_is_new_even_if_the_worker_is_behind() {
    with_shell(async |w, ui, rx, f| {
        record(w, f).await;
        assert_eq!(ui.text(f, "a\nb", true), OK);
        w.handle(rx.try_recv().unwrap()).await;
        w.handle(rx.recv().await.unwrap()).await;
        assert!(w.panes[&1].asks());
        // This withdraws the question of the paste, with all that is in the channel.
        assert_eq!(ui.key(f, enter()), OK);
        question(ui, f, 1);
        assert_eq!(ui.text(f, "new", false), OK);
        while let Ok(work) = rx.try_recv() {
            w.handle(work).await;
        }
        assert_eq!(wire(w, f).await, "new");
    });
}

#[test]
fn refused_lines_never_arrive_and_new_input_always_does() {
    for seed in [7, 149, 303] {
        with_shell(async |w, ui, rx, f| {
            record(w, f).await;
            let mut dice = model::Dice(seed);
            let mut rounds = vec![];
            let mut id = 0;
            for _ in 0..40 {
                let acts = dice.acts();
                exercise_questions(w, ui, rx, f, &mut dice, &acts, &mut id).await;
                assert_eq!(ui.text(f, "|", false), OK);
                w.handle(rx.recv().await.unwrap()).await;
                rounds.push(acts);
            }
            let got = wire(w, f).await;
            assert_eq!(got.matches('|').count(), rounds.len());
            for (acts, got) in rounds.iter().zip(got.split('|')) {
                model::verify(acts, got);
            }
        });
    }
}

/// The dice alone decide when the worker sees an act and when it sees that a read, a
/// preparation or a send has come to its end.
async fn exercise_questions(
    w: &mut Window<'_, Bell>,
    ui: &Host<Bell>,
    rx: &mut mpsc::Receiver<Work>,
    f: Focus,
    dice: &mut model::Dice,
    acts: &[model::Act],
    id: &mut u64,
) {
    let mut acts = acts.iter();
    let (mut posted, mut ended) = (std::collections::VecDeque::new(), None);
    loop {
        // Wait for the end that the current paste will have, and leave out older ones.
        loop {
            let p = w.panes.get_mut(&1).unwrap();
            let current = |work: &Work, p: &mut Pane| match work {
                Work::Loaded(_, c, _) | Work::Prepared(_, c, _) | Work::Pasted(_, c, _) => {
                    Some(p.transfer(c).is_some())
                }
                _ => None,
            };
            ended = ended.take().filter(|work| current(work, p) == Some(true));
            let due = ended.is_none() && p.transfer.is_some() && !p.asks();
            let work = match rx.try_recv() {
                Ok(work) => work,
                Err(_) if due => rx.recv().await.unwrap(),
                Err(_) => break,
            };
            match current(&work, p) {
                Some(true) => ended = Some(work),
                Some(false) => (),
                None => posted.push_back(work),
            }
        }
        let (mut data, mut n) = ([0; 8192], 0);
        while ui.poll(&mut data, &mut n) == OK {}
        let choice = dice.roll(3);
        if choice == 0
            && let Some(act) = acts.next()
        {
            *id += 1;
            let text = match *act {
                model::Act::Key(c) => {
                    assert_eq!(ui.text(f, &c.to_string(), false), OK);
                    continue;
                }
                model::Act::Question => {
                    question(ui, f, *id);
                    continue;
                }
                model::Act::Line(c) => c.to_string(),
                model::Act::Lines(a, b) => format!("{a}\n{b}"),
            };
            if dice.roll(2) == 0 {
                assert_eq!(ui.text(f, &text, true), OK);
            } else {
                assert_eq!(ui.begin_read(f, *id), OK);
                ui.finish_read(*id, Ok(ClipboardData::Text(text.into())));
            }
        } else if choice == 1
            && let Some(work) = ended.take()
        {
            w.handle(work).await;
        } else if let Some(work) = posted.pop_front() {
            w.handle(work).await;
        } else if acts.len() == 0 && ended.is_none() {
            return;
        }
    }
}

const ON: &str = "\x1b[?2004l\x1b[?2004h";
const OFF: &str = "\x1b[?2004h\x1b[?2004l";

/// The program repeats all it gets, so that it sets the modes that it is sent.
async fn repeat(w: &mut Window<'_, Bell>, f: Focus) -> Session {
    let session = w.panes[&f.view].session.clone();
    let reader = r#"stty raw -echo; printf 'rea%s\n' dy; exec tee wire"#;
    w.write(f, None, Some(reader.to_owned().into()))
        .await
        .unwrap();
    w.write(f, Some(enter()), None).await.unwrap();
    output(&session, "ready").await;
    session
}

/// Like a reply of the terminal, this also gets between the parts of a paste.
async fn set(session: &Session, modes: &'static str) {
    use moke_kernel::{rules::Source, session::Input};
    let before = session.turn(|d| d.encoding_revision()).await.unwrap();
    let sent = session.turn(|d| d.input(Input::Bytes(modes.into()), Source::Reply));
    assert_eq!(sent.await, Ok(InputResult::Accepted));
    while session.turn(|d| d.encoding_revision()).await.unwrap() == before {
        tokio::task::yield_now().await;
    }
}

fn errors(ui: &Host<Bell>) -> Vec<String> {
    let (mut data, mut n) = ([0; 8192], 0);
    let mut codes = vec![];
    while ui.poll(&mut data, &mut n) == OK {
        let event: serde_json::Value = serde_json::from_slice(&data[..n]).unwrap();
        if event["event"] == "error" {
            codes.push(event["code"].as_str().unwrap().to_owned());
        }
    }
    codes
}

#[test]
fn a_program_that_changes_its_modes_gets_the_paste_and_the_typing_behind_it() {
    const KEYS: &str = "\x1b[?1l\x1b[?1h";
    with_shell(async |w, ui, rx, f| {
        let session = repeat(w, f).await;
        let mut expected = String::new();
        for (before, after, text, got) in [
            (OFF, ON, "one", "\x1b[200~one\x1b[201~"),
            (ON, OFF, "one", "one"),
            (ON, ON, "a\nb", "\x1b[200~a\rb\x1b[201~"),
            (ON, KEYS, "a\nb", "\x1b[200~a\rb\x1b[201~"),
        ] {
            set(&session, before).await;
            assert_eq!(ui.text(f, text, true), OK);
            w.handle(rx.try_recv().unwrap()).await;
            let prepared = rx.recv().await.unwrap();
            set(&session, after).await;
            assert_eq!(ui.text(f, "typed", false), OK);
            w.handle(prepared).await;
            settle(w, rx).await;
            expected.extend([before, after, got, "typed"]);
        }
        assert_eq!(wire(w, f).await, expected);
        assert!(errors(ui).is_empty());
    });
}

#[test]
fn lines_that_would_run_one_by_one_after_all_wait_for_an_answer() {
    with_shell(async |w, ui, rx, f| {
        let session = repeat(w, f).await;
        for refused in [false, true] {
            set(&session, ON).await;
            assert_eq!(ui.text(f, "a\nb", true), OK);
            w.handle(rx.try_recv().unwrap()).await;
            let prepared = rx.recv().await.unwrap();
            if refused {
                question(ui, f, 3);
                w.handle(rx.try_recv().unwrap()).await;
            }
            set(&session, OFF).await;
            w.handle(prepared).await;
            // The attempt to send it comes back with it.
            w.handle(rx.recv().await.unwrap()).await;
            assert_eq!(w.panes[&1].asks(), !refused);
            if !refused {
                let asked = &w.panes[&1].transfer.as_ref().unwrap().asked;
                let token = asked.as_ref().unwrap().0;
                let yes = json!({"op":"pasteDecision","view":1,"token":token,"accept":true});
                assert_eq!(ui.command(2, yes.to_string().as_bytes()), OK);
                w.handle(rx.try_recv().unwrap()).await;
            }
            assert_eq!(ui.text(f, "typed", false), OK);
            settle(w, rx).await;
        }
        let expected = [ON, OFF, "a\rb", "typed", ON, OFF, "typed"].concat();
        assert_eq!(wire(w, f).await, expected);
    });
}

#[test]
fn a_paste_that_the_program_cuts_off_says_so_and_takes_the_return_along() {
    with_shell(async |w, ui, rx, f| {
        let session = w.panes[&1].session.clone();
        let command = r#"stty raw -echo; printf '\033[?2004hrea%s\n' dy; head -c 2054 > first; printf '\033[?2004lpar%s\n' t; exec cat > wire"#;
        w.write(f, None, Some(command.to_owned().into()))
            .await
            .unwrap();
        w.write(f, Some(enter()), None).await.unwrap();
        output(&session, "ready").await;
        assert_eq!(ui.text(f, &"x\n".repeat(5000), true), OK);
        w.handle(rx.try_recv().unwrap()).await;
        let Work::Prepared(_, cancel, Ok((paste, _))) = rx.recv().await.unwrap() else {
            panic!()
        };
        let opened = w.panes[&1].transfer.as_ref().unwrap().opened.clone();
        let sending = crate::transfer::send(paste, cancel.clone(), Flag::default(), opened);
        let mut sending = Box::pin(sending);
        // Let the program see the first part, and close the bracket, before the next one.
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(sending.as_mut().poll(&mut cx).is_pending());
        output(&session, "part").await;
        assert_eq!(ui.key(f, enter()), OK);
        w.handle(rx.try_recv().unwrap()).await;
        let sent = sending.await.map(|back| assert!(back.is_none()));
        assert_eq!(sent, Err("interrupted"));
        w.handle(Work::Pasted(f, cancel, sent)).await;
        assert_eq!(errors(ui), ["paste.interrupted"]);
        assert_eq!(ui.text(f, "new", false), OK);
        settle(w, rx).await;
        assert_eq!(wire(w, f).await, "new");
    });
}

/// The modes change before a paste leaves, while the window asks about it, and between its parts.
/// The program must get each paste in the form that it asked for as that left, with the keys that
/// were typed behind it, or nothing at all if the user did not agree.
#[test]
fn random_modes_never_lose_a_paste_or_send_its_lines_unasked() {
    /// The bracketed paste that was on before stays the same one.
    const SAME: &str = "\x1b[?2004h\x1b[?1l\x1b[?1h";
    const KEYS: &str = "\x1b[?1l\x1b[?1h";
    const PART: usize = 2048;
    for seed in [7, 149, 303] {
        with_shell(async |w, ui, rx, f| {
            let session = repeat(w, f).await;
            let mut dice = model::Dice(seed);
            let mut rounds = vec![];
            for id in 0..60 {
                let mut expected = String::new();
                // Another mode, and whether the program then takes a paste as a whole.
                let change = |dice: &mut model::Dice, whole: bool| match dice.roll(5) {
                    0 => (ON, true),
                    1 | 2 => (OFF, false),
                    3 => (SAME, true),
                    _ => (KEYS, whole),
                };
                let (before, mut whole) = [(ON, true), (ON, true), (OFF, false)][dice.roll(3)];
                set(&session, before).await;
                expected.push_str(before);
                // The return of the last one is beyond its first part.
                let long = "0123456789abcdef".repeat(300);
                let rows = format!("{long}\nx\n");
                let text = ["p", "q\nr", "s\n", "t\r\nu\nv", &long, &rows][dice.roll(6)];
                let plain = text.replace("\r\n", "\r").replace('\n', "\r");
                let lines = plain.contains('\r');
                assert_eq!(ui.text(f, text, true), OK);
                w.handle(rx.try_recv().unwrap()).await;
                let prepared = rx.recv().await.unwrap();
                let behind = dice.roll(2) == 0;
                if behind {
                    assert_eq!(ui.text(f, "k", false), OK);
                    assert_eq!(ui.key(f, enter()), OK);
                    while let Ok(work) = rx.try_recv() {
                        w.handle(work).await;
                    }
                }
                let at_once = lines && !whole;
                if dice.roll(4) != 0 {
                    let modes;
                    (modes, whole) = change(&mut dice, whole);
                    set(&session, modes).await;
                    expected.push_str(modes);
                }
                let asks = at_once || lines && !whole;
                let (mut arrives, mut cut) = (true, false);
                let form = |whole| match whole {
                    true => format!("\x1b[200~{plain}\x1b[201~"),
                    false => plain.clone(),
                };
                let mut got = form(whole);
                if asks {
                    w.handle(prepared).await;
                    if !at_once {
                        // The attempt to send it comes back with it.
                        w.handle(rx.recv().await.unwrap()).await;
                    }
                    assert!(w.panes[&1].asks(), "round {id}");
                    if dice.roll(2) == 0 {
                        let modes;
                        (modes, whole) = change(&mut dice, whole);
                        set(&session, modes).await;
                        expected.push_str(modes);
                        assert!(w.panes[&1].asks(), "round {id}");
                    }
                    let asked = &w.panes[&1].transfer.as_ref().unwrap().asked;
                    let token = asked.as_ref().unwrap().0;
                    let answer = dice.roll(5);
                    arrives = answer < 2;
                    match answer {
                        3 => assert_eq!(ui.key(f, enter()), OK),
                        4 => assert_eq!(ui.key(f, interrupt()), OK),
                        n => {
                            let c =
                                json!({"op":"pasteDecision","view":1,"token":token,"accept":n < 2});
                            assert_eq!(ui.command(id + 1, c.to_string().as_bytes()), OK);
                        }
                    }
                    w.handle(rx.try_recv().unwrap()).await;
                    got = form(whole);
                } else if plain.len() <= PART {
                    w.handle(prepared).await;
                } else {
                    let Work::Prepared(_, cancel, Ok((paste, _))) = prepared else {
                        panic!()
                    };
                    let opened = w.panes[&1].transfer.as_ref().unwrap().opened.clone();
                    let sending =
                        crate::transfer::send(paste, cancel.clone(), Flag::default(), opened);
                    let mut sending = Box::pin(sending);
                    // The first part leaves. The program sees it before the next one.
                    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
                    assert!(sending.as_mut().poll(&mut cx).is_pending());
                    let (modes, _) = change(&mut dice, whole);
                    set(&session, modes).await;
                    cut = whole && matches!(modes, ON | OFF);
                    let head = got.find(&plain).unwrap() + PART;
                    got.insert_str(head, modes);
                    if cut {
                        got.truncate(head + modes.len());
                    }
                    let sent = sending.await.map(|back| assert!(back.is_none()));
                    assert_eq!(sent.is_err(), cut, "round {id}: {sent:?}");
                    w.handle(Work::Pasted(f, cancel, sent)).await;
                }
                settle(w, rx).await;
                if arrives {
                    expected.push_str(&got);
                }
                if arrives && !cut && behind {
                    expected.push_str("k\r");
                }
                assert_eq!(errors(ui), vec!["paste.interrupted"; usize::from(cut)]);
                assert_eq!(ui.text(f, "|", false), OK);
                settle(w, rx).await;
                rounds.push(expected);
            }
            let got = wire(w, f).await;
            assert_eq!(got.matches('|').count(), rounds.len());
            for (id, (got, expected)) in got.split('|').zip(&rounds).enumerate() {
                assert_eq!(got, expected, "round {id}");
            }
        });
    }
}
