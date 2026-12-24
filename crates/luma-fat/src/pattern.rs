// SPDX-License-Identifier: LicenseRef-FatFs
// Copyright (C) 2022, ChaN, all right reserved.

use crate::unicode::upper_case;

/// Groups of wildcards that a pattern can have.
#[doc(alias = "FIND_RECURS")]
const MAX_GROUPS: u32 = 4;

/// Whether `name` fits `pattern`, in which `*` stands for any characters and `?` for one. Case does
/// not matter. A pattern with more than four groups of wildcards fits nothing.
#[doc(alias = "pattern_match")]
pub(crate) fn matches(pattern: &str, name: &str) -> bool {
    matches_after(pattern, name, 0, false, MAX_GROUPS)
}

fn next(rest: &mut &str) -> Option<char> {
    let mut chars = rest.chars();
    let c = chars.next()?;
    *rest = chars.as_str();
    Some(match u16::try_from(u32::from(c)) {
        Ok(unit) => char::from_u32(upper_case(unit).into()).unwrap_or(c),
        Err(_) => c,
    })
}

/// Matches what follows a group of wildcards that stands for `skip` characters, or for more of them
/// if it is `open`.
fn matches_after(pattern: &str, mut name: &str, skip: u32, open: bool, groups: u32) -> bool {
    for _ in 0..skip {
        if next(&mut name).is_none() {
            return false;
        }
    }
    if pattern.is_empty() && open {
        return true;
    }
    loop {
        let (mut pattern, mut rest) = (pattern, name);
        let at_end = loop {
            if pattern.starts_with(['?', '*']) {
                if groups == 0 {
                    return false;
                }
                let end = pattern
                    .find(|c| !matches!(c, '?' | '*'))
                    .unwrap_or(pattern.len());
                let (group, after) = pattern.split_at(end);
                let skip = group.matches('?').count() as u32;
                if matches_after(after, rest, skip, group.contains('*'), groups - 1) {
                    return true;
                }
                break rest.is_empty();
            }
            match (next(&mut pattern), next(&mut rest)) {
                (None, None) => return true,
                (expected, found) if expected != found => break found.is_none(),
                _ => {}
            }
        };
        if !open || at_end {
            return false;
        }
        next(&mut name);
    }
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn matches_like_a_shell() {
        for (pattern, name) in [
            ("left_*.firm", "left_GodMode9.firm"),
            ("left_*.firm", "LEFT_.FIRM"),
            ("crash_dump_00000000.dmp", "crash_dump_00000000.dmp"),
            ("?b*d?", "abcde"),
            ("*", ""),
            ("*.*.*", "a.b.c"),
            ("\u{e4}*", "\u{c4}pfel"),
        ] {
            assert!(matches(pattern, name), "{pattern} {name}");
        }
        for (pattern, name) in [
            ("left_*.firm", "left.firm"),
            ("left_*.firm", "left_a.firm2"),
            ("a?", "a"),
            ("", "a"),
            // Five groups.
            ("*a*b*c*d*", "abcd"),
        ] {
            assert!(!matches(pattern, name), "{pattern} {name}");
        }
    }
}
