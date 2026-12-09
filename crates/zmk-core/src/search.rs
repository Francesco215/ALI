//! Shared scoring for normalized keycode and keyboard names.

const TIER_EXACT: i32 = 6000;
const TIER_PREFIX: i32 = 4000;
pub(crate) const TIER_SUBSTRING: i32 = 3000;
pub(crate) const TIER_FUZZY: i32 = 1000;
const SEGMENT_BONUS: i32 = 10;
const FUZZY_GAP_WEIGHT: i32 = 5;
const FUZZY_GAP_CAP: i32 = 150;

pub(crate) fn name_score(name: &str, query: &str, fuzzy: &[char]) -> Option<i32> {
    if name == query {
        Some(TIER_EXACT)
    } else if name.starts_with(query) {
        Some(TIER_PREFIX)
    } else if let Some(pos) = find_substring(name, query) {
        Some(TIER_SUBSTRING + if name.as_bytes()[pos - 1] == b'_' { SEGMENT_BONUS } else { 0 })
    } else {
        fuzzy_gaps(name, fuzzy).map(|gaps| TIER_FUZZY - (gaps * FUZZY_GAP_WEIGHT).min(FUZZY_GAP_CAP))
    }
}

/// Byte offset of `needle` in `hay` (both ASCII uppercase), skipping offset 0
/// (that is a prefix match, handled separately).
fn find_substring(hay: &str, needle: &str) -> Option<usize> {
    hay.get(1..)?.find(needle).map(|p| p + 1)
}

/// If `query` is a subsequence of `name`, the number of skipped characters
/// between the first and last matched character (greedy, left to right).
fn fuzzy_gaps(name: &str, query: &[char]) -> Option<i32> {
    if query.len() < 2 {
        return None; // a single character is covered by the substring tier
    }
    let mut chars = name.chars().enumerate();
    let mut first = None;
    let mut last = 0;
    for &qc in query {
        let (i, _) = chars.by_ref().find(|&(_, c)| c == qc)?;
        first.get_or_insert(i);
        last = i;
    }
    let first = first?;
    Some((last - first + 1 - query.len()) as i32)
}


/// A single insertion, deletion, substitution or adjacent swap in ASCII names.
pub(crate) fn one_typo(a: &str, b: &str) -> bool {
    if a.len() < 3 || !a.is_ascii() || !b.is_ascii() || a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let i = a.iter().zip(b).take_while(|(a, b)| a == b).count();
    match a.len().cmp(&b.len()) {
        std::cmp::Ordering::Less => a[i..] == b[i + 1..],
        std::cmp::Ordering::Greater => a[i + 1..] == b[i..],
        std::cmp::Ordering::Equal => i == a.len() || a[i+1..] == b[i+1..]
            || (i+1 < a.len() && a[i] == b[i+1] && a[i+1] == b[i] && a[i+2..] == b[i+2..]),
    }
}
