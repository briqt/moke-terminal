// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    pub(super) async fn link_command(&self, c: &Command) -> Result<Option<Value>> {
        let get = |key: &str| c.args[key].as_u64().ok_or("invalid");
        let f = Focus {
            view: c.view,
            binding: get("binding")?,
            attempt: get("attempt")?,
            question: 0,
        };
        let pane = self.target(f)?;
        let shown = pane.mouse.shown.as_ref().ok_or("stale")?;
        if !pane.matches_screen(shown, f) || shown.serial != get("serial")? {
            return Err("stale");
        }
        let coord = |key: &str| {
            c.args[key]
                .as_i64()
                .and_then(|v| i32::try_from(v).ok())
                .ok_or("invalid")
        };
        let link = shown
            .grid
            .link(&pane.session, (coord("x")?, coord("y")?))
            .await;
        if c.cancel.load(Ordering::Acquire) || !pane.matches_screen(shown, f) {
            return Err("stale");
        }
        if c.op == Op::CopyLink {
            let text = link.filter(|l| c.args["url"] == l.url).ok_or("stale")?.url;
            return Ok(Some(json!({"text":text})));
        }
        Ok(Some(
            json!({"link":link.map(|l|json!({"url":l.url,"opens":l.opens}))}),
        ))
    }
}
