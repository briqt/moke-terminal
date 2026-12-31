// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

/// The shell measures both labels with its current fonts. Only the second
/// line competes for space: the name and activity have their own row.
pub fn route_below(available: f64, address: f64, route: f64, gap: f64) -> bool {
    address > 0.0 && route > 0.0 && address + gap + route > available
}

#[cfg(any(windows, target_os = "macos"))]
#[unsafe(no_mangle)]
extern "C" fn moke_route_below(available: f64, address: f64, route: f64, gap: f64) -> i32 {
    route_below(available, address, route, gap).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keep_the_route_beside_the_address_only_when_both_fit() {
        assert!(!route_below(200., 118., 72., 10.));
        assert!(route_below(199.5, 118., 72., 10.));
        assert!(!route_below(100., 118., 0., 10.));
        assert!(!route_below(100., 0., 118., 10.));
    }
}
