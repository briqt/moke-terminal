// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

pub use crate::list::*;
#[cfg(any(windows, target_os = "macos"))]
use serde_json::Value;

/// The same for an app that has its list in JSON, `[{view,host,folded}]`. Zero for none.
#[cfg(any(windows, target_os = "macos"))]
pub fn neighbor_in(list: &[u8], gone: u64) -> u64 {
    let list: Vec<Value> = serde_json::from_slice(list).unwrap_or_default();
    let places = list.iter().map(|line| Place {
        view: line["view"].as_u64().unwrap_or_default(),
        host: line["host"].as_str().unwrap_or_default(),
        folded: line["folded"] == true,
    });
    neighbor(&places.collect::<Vec<_>>(), gone).unwrap_or(0)
}

#[cfg(all(test, any(windows, target_os = "macos")))]
mod tests {
    use super::*;

    #[test]
    fn a_list_in_json_reads_alike() {
        let list = br#"[{"view":1,"host":"","folded":true},{"view":2,"host":"a","folded":false},{"view":3,"host":"b"}]"#;
        assert_eq!([1, 2, 3].map(|gone| neighbor_in(list, gone)), [2, 3, 2]);
        assert_eq!(neighbor_in(b"{}", 1), 0);
    }
}
