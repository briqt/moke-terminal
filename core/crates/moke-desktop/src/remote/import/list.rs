// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Transient choices for one desktop import panel. The catalog still checks
//! the revision, permitted actions and dependencies when it saves the hosts.
#[cfg(any(windows, target_os = "macos", test))]
mod abi;
mod text;

use crate::selection::{self, Row};
use serde_json::{Value, json};

fn items(value: &Value) -> impl Iterator<Item = &Value> + Clone {
    value.as_array().into_iter().flatten()
}

#[derive(Default)]
pub struct ImportList {
    choices: selection::ImportList,
    chinese: bool,
    notes: Vec<String>,
}

impl ImportList {
    pub fn edit(&mut self, change: &Value) -> Option<Value> {
        if let Some(preview) = change.get("preview") {
            self.chinese = change["chinese"] == true;
            self.notes = text::notes(preview, self.chinese);
        }
        let mut result = self.choices.edit(change, |row, waiting| {
            (
                text::target(&row.data),
                text::status(row, waiting, self.chinese),
                text::extras(row, self.chinese),
            )
        })?;
        result["notes"] = json!(self.notes);
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_rows_only_accompany_a_selection_and_new_key_paths_need_new_consent() {
        let preview = json!({"groups":[{"rows":[
            {"id":1,"name":"app","checked":true,"actions":["add"],"brings":0},
            {"id":2,"name":"docs","actions":["add","update"]}]}],
            "codeHosts":[{"id":0,"name":"jump","checked":true,"actions":["add"]}],
            "keys":[{"path":"/first","rows":[1]},{"path":"/second","rows":[2]}]});
        let mut plan = ImportList::default();
        let edited = plan.edit(&json!({"preview":preview})).unwrap();
        assert_eq!(
            edited["choices"],
            json!([{"row":0,"action":"add"},{"row":1,"action":"add"}])
        );
        assert_eq!(
            plan.edit(&json!({"withKeys":true})).unwrap()["agreed"],
            json!(["/first"])
        );
        let next = plan.edit(&json!({"row":2,"action":"update"})).unwrap();
        assert_eq!(next["agreed"], json!([]));
        let next = plan.edit(&json!({"row":1,"on":false})).unwrap();
        assert_eq!(next["choices"], json!([{"row":2,"action":"update"}]));
    }
}
