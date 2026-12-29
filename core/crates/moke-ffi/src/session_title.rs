// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use moke_domain::{self as domain, *};

#[uniffi::remote(Enum)]
pub enum SessionTmuxPresence {
    Pending,
    Shell,
    Attached {
        binding: TmuxBinding,
    },
    Unknown,
    Ended {
        last_binding: Option<TmuxBinding>,
        remote_ended: bool,
    },
}

#[uniffi::remote(Record)]
pub struct SessionTmuxState {
    pub snapshot: Option<TmuxSnapshot>,
    pub presence: SessionTmuxPresence,
    pub last_binding: Option<TmuxBinding>,
    pub sessions: Vec<TmuxWireSession>,
    pub restore_missing: bool,
    pub target_changed: bool,
    pub not_installed: bool,
    pub can_manage: bool,
}

#[uniffi::remote(Record)]
pub struct SessionTitleOverrides {
    pub prefix: Option<String>,
    pub title: Option<String>,
}

#[uniffi::remote(Record)]
pub struct SessionTitleEntry {
    pub target_stamp: String,
    pub custom_prefix: Option<String>,
    pub custom_title: Option<String>,
    pub automatic_prefix: String,
    pub automatic_title: String,
    pub copy_mark: Option<String>,
}

#[uniffi::remote(Record)]
pub struct SessionCloseDecision {
    pub selection: Option<TmuxSelection>,
    pub other_clients: i32,
    pub unknown: bool,
}

#[uniffi::remote(Enum)]
pub enum RemoteCloseAction {
    Ask,
    Disconnect,
    End,
}

#[uniffi::remote(Enum)]
pub enum SessionCloseAction {
    Close,
    Ask,
    EndRemote,
}

#[uniffi::export]
pub fn session_safe_text(value: String, limit: i32) -> bool {
    usize::try_from(limit).is_ok_and(|limit| domain::session_safe_text(&value, limit))
}

#[uniffi::export]
pub fn session_user_value(value: Option<String>) -> Option<String> {
    domain::session_user_value(value.as_deref())
}

#[uniffi::export]
pub fn session_same_target(
    source: Option<TmuxScope>,
    target: TmuxScope,
    source_target_changed: bool,
) -> bool {
    domain::session_same_target(source.as_ref(), &target, source_target_changed)
}

#[uniffi::export]
pub fn session_inherit_titles(
    source: Option<SessionTitleOverrides>,
    same_target: bool,
) -> SessionTitleOverrides {
    domain::session_inherit_titles(source.as_ref(), same_target)
}

#[uniffi::export]
pub fn session_osc_title(use_mosh: bool, raw: String) -> String {
    domain::session_osc_title(use_mosh, &raw)
}

#[uniffi::export]
pub fn session_automatic_prefix(scope: TmuxScope, state: SessionTmuxState, alive: bool) -> String {
    domain::session_automatic_prefix(&scope, &state, alive)
}

#[uniffi::export]
pub fn session_title_fallback(
    host_label: String,
    directory_label: Option<String>,
    directory_path: Option<String>,
) -> String {
    let directory = directory_label.as_deref().zip(directory_path.as_deref());
    domain::session_title_fallback(&host_label, directory)
}

#[uniffi::export]
pub fn session_automatic_title(
    use_mosh: bool,
    pane_title: Option<String>,
    osc: String,
) -> Option<String> {
    domain::session_automatic_title(use_mosh, pane_title.as_deref(), &osc)
}

#[uniffi::export]
pub fn session_main_title(
    automatic: String,
    custom: Option<String>,
    mark: Option<String>,
    has_collision: bool,
) -> String {
    domain::session_main_title(
        &automatic,
        custom.as_deref(),
        mark.as_deref(),
        has_collision,
    )
}

#[uniffi::export]
pub fn session_display_title(
    prefix: Option<String>,
    title: Option<String>,
    automatic_prefix: String,
    automatic_title: String,
    mark: Option<String>,
    has_collision: bool,
) -> String {
    domain::session_display_title(
        prefix.as_deref(),
        title.as_deref(),
        &automatic_prefix,
        &automatic_title,
        mark.as_deref(),
        has_collision,
    )
}

#[uniffi::export]
pub fn session_display_titles(entries: Vec<SessionTitleEntry>) -> Vec<String> {
    domain::session_display_titles(&entries)
}

#[uniffi::export]
pub fn session_next_copy_mark(marks: Vec<Option<String>>) -> String {
    domain::session_next_copy_mark(marks.iter().map(Option::as_deref))
}

#[uniffi::export]
pub fn session_title_preview(
    prefix: String,
    title: String,
    automatic_prefix: String,
    automatic_title: String,
) -> String {
    domain::session_title_preview(&prefix, &title, &automatic_prefix, &automatic_title)
}

#[uniffi::export]
pub fn tmux_is_current_row(state: SessionTmuxState, row: TmuxWireSession) -> bool {
    domain::tmux_is_current_row(&state, &row)
}

#[uniffi::export]
pub fn tmux_current_selection(state: SessionTmuxState) -> Option<TmuxSelection> {
    domain::tmux_current_selection(&state)
}

#[uniffi::export]
pub fn session_close_target(
    state: SessionTmuxState,
    observe_current: bool,
) -> SessionCloseDecision {
    domain::session_close_target(&state, observe_current)
}

#[uniffi::export]
pub fn session_close_action(
    state: SessionTmuxState,
    confirm_close: bool,
    remote_close: RemoteCloseAction,
    observe_current: bool,
    alive: bool,
) -> SessionCloseAction {
    domain::session_close_action(&state, confirm_close, remote_close, observe_current, alive)
}

#[uniffi::export]
pub fn session_close_hides_message(
    state: SessionTmuxState,
    has_selection: bool,
    unknown: bool,
    observe_current: bool,
) -> bool {
    domain::session_close_hides_message(&state, has_selection, unknown, observe_current)
}

#[derive(uniffi::Record)]
pub struct SessionRowRequest {
    pub label: String,
    pub address: String,
    pub user: String,
    pub custom: String,
    pub remote_session: String,
    pub program_title: String,
    pub directory: String,
    pub home: String,
    pub mosh: bool,
    pub telnet: bool,
    pub ungrouped: bool,
}

#[uniffi::remote(Record)]
pub struct SessionRowText {
    pub title: String,
    pub before: String,
    pub idle: String,
    pub after: String,
}

#[uniffi::export]
pub fn session_row(input: SessionRowRequest) -> SessionRowText {
    domain::session_row(SessionRowInput {
        label: &input.label,
        address: &input.address,
        user: &input.user,
        custom: &input.custom,
        remote_session: &input.remote_session,
        program_title: &input.program_title,
        directory: &input.directory,
        home: &input.home,
        mosh: input.mosh,
        telnet: input.telnet,
        ungrouped: input.ungrouped,
    })
}

#[uniffi::export]
pub fn session_row_directory(uri: String) -> Option<String> {
    domain::session_row_directory(&uri)
}

#[derive(uniffi::Record)]
pub struct SessionRowName {
    pub opened: u64,
    pub target: String,
    pub title: String,
}

#[derive(uniffi::Object, Default)]
pub struct SessionRowNumbers(std::sync::Mutex<SessionRowMarks>);

#[uniffi::export]
impl SessionRowNumbers {
    #[uniffi::constructor]
    pub fn new() -> Self {
        Self::default()
    }

    /// Pass all live rows, including rows hidden by a collapsed group.
    pub fn titles(&self, rows: Vec<SessionRowName>) -> Vec<String> {
        numbered_titles(&mut self.0.lock().unwrap(), rows)
    }

    /// Resolve an edit against the current assignments without reserving a number.
    pub fn preview(&self, rows: Vec<SessionRowName>) -> Vec<String> {
        let mut draft = self.0.lock().unwrap().clone();
        numbered_titles(&mut draft, rows)
    }
}

fn numbered_titles(marks: &mut SessionRowMarks, rows: Vec<SessionRowName>) -> Vec<String> {
    let mut entries = rows
        .into_iter()
        .map(|row| {
            (
                row.opened,
                row.target,
                SessionRowText {
                    title: row.title,
                    ..Default::default()
                },
            )
        })
        .collect::<Vec<_>>();
    marks.apply(&mut entries);
    entries.into_iter().map(|(_, _, text)| text.title).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_uses_retained_numbers_without_changing_them() {
        let numbers = SessionRowNumbers::new();
        let row = |opened, title: &str| SessionRowName {
            opened,
            target: "same".into(),
            title: title.into(),
        };
        numbers.titles(vec![row(1, "api"), row(2, "api"), row(3, "api")]);
        assert_eq!(numbers.titles(vec![row(3, "api")]), ["api (3)"]);
        assert_eq!(
            numbers.preview(vec![row(3, "api"), row(4, "api")]),
            ["api (3)", "api (2)"]
        );
        assert_eq!(numbers.preview(vec![row(3, "db")]), ["db"]);
        assert_eq!(numbers.titles(vec![row(3, "api")]), ["api (3)"]);
    }
}
