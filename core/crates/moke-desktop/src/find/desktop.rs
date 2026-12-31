// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Hosts share navigation and capture. Each platform still decides when
//! the candidate becomes the visible frame.
use super::{Change, Context, Search, Status, Update, capture};
use crate::{
    pointer,
    protocol::{Events, Op, Wake},
};
use moke_kernel::session::{Display, Session, VtError};
use moke_vt::{Frame, Size, engine::FrozenFrame};
use serde_json::{Value, json};

#[derive(Default)]
pub struct Finder(crate::search::Finder);

impl std::ops::Deref for Finder {
    type Target = crate::search::Finder;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl std::ops::DerefMut for Finder {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}
impl Finder {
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
                self.0.start(Search::new(
                    id,
                    args["text"].as_str().ok_or("invalid")?,
                    context,
                ));
            }
            Op::FindStep | Op::FindClose => {
                return self.0.navigate(
                    args["query"].as_i64(),
                    op == Op::FindClose,
                    args["newer"].as_bool(),
                );
            }
            _ => return Err("invalid"),
        }
        Ok(Change::Restart)
    }

    pub fn close<W: Wake>(&mut self, events: &Events<W>, view: u64) -> Option<i64> {
        let id = self.0.close()?;
        events.notify(view, "find", json!({"query":id,"closed":true}));
        Some(id)
    }
    pub async fn clear(session: &Session, binding: i64, id: i64) {
        crate::search::Finder::clear(session, binding, id).await
    }
    pub fn publish<W: Wake>(&mut self, events: &Events<W>, view: u64) -> bool {
        self.0.publish(|id, report| {
            let mut value = json!({"query":id,"screenOnly":report.window});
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
        })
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
    let frame = t.draw_rows(first, count)?;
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
    use crate::find::Report;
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
        let next_frame = update(&finder);
        finder.stage(next_frame);
        assert!(next().is_null());
        // Replacement and a late presentation must not relabel the old count.
        finder.command(ctx, 3, Op::Find, &args).unwrap();
        assert!(!finder.publish(&events, 9));
        assert!(next().is_null());
        assert_eq!(
            finder.command(ctx, 4, Op::FindStep, &json!({"query":2,"newer":false})),
            Err("stale")
        );
        let next_frame = update(&finder);
        finder.stage(next_frame);
        finder.unconfirmed(VtError::FrameBusy);
        assert!(finder.publish(&events, 9));
        assert_eq!(next(), json!({"query":3,"screenOnly":false,"pending":true}));
        let next_frame = update(&finder);
        finder.stage(next_frame);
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
