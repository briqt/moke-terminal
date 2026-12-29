// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Hosts share navigation and capture. Each platform still decides when
//! the candidate becomes the visible frame.
use super::{Change, Context, Highlights, Report, Search, Status, Update, capture};
use crate::{
    pointer,
    protocol::{Events, Op, Wake},
};
use moke_kernel::session::{Display, Find, Session, VtError};
use moke_vt::{Frame, Size, engine::FrozenFrame};
use serde_json::{Value, json};

#[derive(Default)]
pub struct Finder {
    query: Option<Search>,
    published: Option<Report>,
    staged: Option<Report>,
    pub marks: Highlights,
    pub paging: bool,
    pub tmux: bool,
}

impl Finder {
    pub fn request(&self, covered: i32) -> Option<(Search, i32)> {
        if matches!(
            self.published.map(|r| r.status),
            Some(Status::Limit | Status::Failed)
        ) {
            return None;
        }
        Some((self.query.clone()?, covered.max(0)))
    }

    pub fn command(
        &mut self,
        context: Context,
        id: u64,
        op: Op,
        args: &Value,
    ) -> Result<Change, &'static str> {
        match op {
            Op::Find => {
                if !context.available()
                    || args["attempt"] != context.attempt
                    || args["paneSample"] != context.pane
                {
                    return Err("stale");
                }
                let id = i64::try_from(id)
                    .ok()
                    .filter(|id| *id > 0)
                    .ok_or("invalid")?;
                self.query = Some(Search::new(
                    id,
                    args["text"].as_str().ok_or("invalid")?,
                    context,
                ));
                self.reset();
            }
            Op::FindStep | Op::FindClose => {
                let q = self
                    .query
                    .as_mut()
                    .filter(|q| args["query"] == q.id)
                    .ok_or("stale")?;
                if op == Op::FindClose {
                    return Ok(Change::Close);
                }
                q.step(args["newer"].as_bool().ok_or("invalid")?);
                self.staged = None;
            }
            _ => return Err("invalid"),
        }
        Ok(Change::Restart)
    }

    fn reset(&mut self) {
        self.paging = false;
        self.marks = Default::default();
        self.published = None;
        self.staged = None;
    }

    pub fn sync(&mut self, next: Context) -> Change {
        let Some(q) = &mut self.query else {
            return Change::Keep;
        };
        let change = q.context.transition(next);
        if change == Change::Restart {
            q.restart(next);
            self.reset();
        }
        change
    }

    pub fn close<W: Wake>(&mut self, events: &Events<W>, view: u64) -> Option<i64> {
        let query = self.query.take()?;
        self.reset();
        events.notify(view, "find", json!({"query":query.id,"closed":true}));
        Some(query.id)
    }

    pub async fn clear(session: &Session, binding: i64, id: i64) {
        let _ = session
            .turn(move |d| d.terminal().find_bound(binding, id, Find::Clear))
            .await;
    }

    /// One page per host turn. Return to the event loop before continuing
    /// so that typing, navigation and closing are not blocked by history.
    pub async fn page(&mut self, session: &Session, binding: i64) -> Change {
        let Some(q) = self.query.clone().filter(|_| self.paging) else {
            return Change::Keep;
        };
        let id = q.id;
        let result = session
            .turn(move |d| {
                d.terminal()
                    .find_live(binding, id, &q.text, q.context.tmux, 0)
            })
            .await;
        match result {
            Ok(Ok(result)) if !result.complete => Change::Keep,
            Ok(Ok(_)) | Ok(Err(VtError::Stale)) => {
                self.paging = false;
                Change::Restart
            }
            Ok(Err(error)) => {
                Self::clear(session, binding, id).await;
                self.staged = Some(Report {
                    window: self.published.is_some_and(|r| r.window),
                    status: error.into(),
                });
                self.paging = false;
                self.marks = Default::default();
                Change::Keep
            }
            Err(_) => Change::Close,
        }
    }

    /// A completed step is already effective in the terminal. Save the
    /// progress immediately, but withhold its count until confirmation.
    pub fn stage(&mut self, update: Update) {
        self.query = Some(update.query);
        self.marks = update.marks;
        self.staged = Some(update.report);
    }

    pub fn unconfirmed(&mut self, error: VtError) {
        if let Some(r) = &mut self.staged {
            r.unconfirmed(error);
        }
        self.marks = Default::default();
    }

    /// Returns whether another capture is needed after the first base or
    /// temporary frame pressure. Scanning pages itself needs no repaint.
    pub fn publish<W: Wake>(&mut self, events: &Events<W>, view: u64) -> bool {
        let Some(report) = self.staged.take() else {
            return false;
        };
        self.paging = report.status == Status::Searching;
        let retry = report.status == Status::AwaitingFrame;
        if self.published == Some(report) {
            return retry;
        }
        let Some(q) = &self.query else { return false };
        self.published = Some(report);
        let mut value = json!({"query":q.id,"screenOnly":report.window});
        match report.status {
            Status::AwaitingFrame | Status::Searching => value["pending"] = true.into(),
            Status::Found(current, total) => {
                value["current"] = current.into();
                value["total"] = total.into();
            }
            Status::Limit => value["error"] = "limit".into(),
            Status::Failed => value["error"] = "failed".into(),
        }
        events.notify(view, "find", value);
        retry
    }
}

/// A platform may still present the terminal rows if the optional gesture
/// registration failed. A match count requires successful registration.
pub struct Candidate {
    pub frame: Frame,
    pub frozen: Result<FrozenFrame, VtError>,
    pub update: Option<Update>,
}

/// Navigate, read the whole visible grid and register those exact rows
/// before the session can accept another mutation.
pub fn read_frame(
    d: &mut Display,
    id: String,
    binding: i64,
    size: Size,
    has_base: bool,
    query: Option<(Search, i32)>,
    extra: bool,
) -> Result<Candidate, VtError> {
    let t = d.terminal();
    let mut update =
        query.map(|(q, covered)| capture(t, q, binding, has_base, i32::from(size.rows), covered));
    let first = t.reading().map_or(0, |r| r.row.min(0));
    let mut count = usize::from(size.rows);
    if extra && first < 0 && (count + 1) * usize::from(size.cols) <= 1_048_576 {
        count += 1
    }
    let batch = 256.min(65536 / usize::from(size.cols));
    let mut frame = t.read_rows(t.version(), first, count.min(batch))?;
    while frame.rows.len() < count {
        let offset = frame.rows.len();
        let mut more = t.read_rows(
            frame.version,
            first + offset as i32,
            (count - offset).min(batch),
        )?;
        for row in &mut more.rows {
            for cell in &mut row.cells {
                if let Some(index) = &mut cell.link_index {
                    *index += frame.links.len()
                }
            }
        }
        frame.rows.extend(more.rows);
        frame.links.extend(more.links);
    }
    let frozen = d.frame(pointer::request(id, binding, &frame));
    if let Ok(snapshot) = &frozen
        && let Some(u) = &mut update
        && matches!(u.report.status, Status::Found(..))
    {
        u.marks = snapshot.find_highlights().into();
    }
    Ok(Candidate {
        frame,
        frozen,
        update,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{EMPTY, OK};

    struct Bell;
    impl Wake for Bell {
        fn signal(&self) {}
    }

    #[test]
    fn only_the_current_query_can_publish_a_confirmed_count() {
        let events = Events::new(Bell);
        let mut finder = Finder::default();
        let ctx = Context {
            attached: true,
            ready: true,
            attempt: 4,
            pane: 2,
            ..Context::default()
        };
        let args = json!({"attempt":4,"paneSample":2,"text":"needle"});
        let update = |f: &Finder| {
            let (query, _) = f.request(0).unwrap();
            Update {
                query,
                report: Report {
                    window: false,
                    status: Status::Found(3, 3),
                },
                marks: Default::default(),
                align_top: false,
            }
        };
        let next = || {
            let mut buffer = [0; 256];
            let mut n = 0;
            match events.poll(&mut buffer, &mut n) {
                EMPTY => Value::Null,
                OK => serde_json::from_slice::<Value>(&buffer[..n]).unwrap()["value"].clone(),
                _ => panic!("unexpected message"),
            }
        };
        assert_eq!(
            finder.command(Context { attempt: 5, ..ctx }, 1, Op::Find, &args),
            Err("stale")
        );
        finder.command(ctx, 2, Op::Find, &args).unwrap();
        finder.stage(update(&finder));
        assert!(next().is_null());
        // Replacement and a late presentation must not relabel the old count.
        finder.command(ctx, 3, Op::Find, &args).unwrap();
        assert!(!finder.publish(&events, 9));
        assert!(next().is_null());
        assert_eq!(
            finder.command(ctx, 4, Op::FindStep, &json!({"query":2,"newer":false})),
            Err("stale")
        );
        finder.stage(update(&finder));
        finder.unconfirmed(VtError::FrameBusy);
        assert!(finder.publish(&events, 9));
        assert_eq!(next(), json!({"query":3,"screenOnly":false,"pending":true}));
        finder.stage(update(&finder));
        assert!(!finder.publish(&events, 9));
        assert_eq!(
            next(),
            json!({"query":3,"screenOnly":false,"current":3,"total":3})
        );
        assert_eq!(finder.sync(Context { pane: 3, ..ctx }), Change::Close);
        assert_eq!(finder.close(&events, 9), Some(3));
        assert_eq!(next(), json!({"query":3,"closed":true}));
        assert_eq!(finder.close(&events, 9), None);
        assert!(next().is_null());
    }
}
