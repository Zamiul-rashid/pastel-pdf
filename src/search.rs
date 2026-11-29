//! Text normalization and exact/fuzzy substring search.
//!
//! Fuzzy search is approximate substring matching (Sellers) using Myers' bit-parallel
//! algorithm over `char`s, so it works for any script (Latin, Bengali, CJK, ...).

use std::collections::HashMap;
use unicode_normalization::UnicodeNormalization;

/// Normalized page text plus, for every normalized char, the index of the source char it came from.
#[derive(Default, Clone, Debug)]
pub struct Normalized {
    pub chars: Vec<char>,
    pub map: Vec<u32>,
}

/// Lowercase, NFKD (expands ligatures), strip Latin combining accents, join line-break
/// hyphenation, collapse whitespace. Marks of other scripts (e.g. Bengali vowel signs) are kept.
pub fn normalize(src: &[char]) -> Normalized {
    let mut out = Normalized::default();
    let is_break = |c: char| c == '\r' || c == '\n';
    let mut i = 0;
    while i < src.len() {
        let c = src[i];
        if matches!(c, '-' | '\u{00AD}' | '\u{2010}')
            && src.get(i + 1).is_some_and(|&n| is_break(n))
        {
            i += 1;
            while i < src.len() && is_break(src[i]) {
                i += 1;
            }
            continue;
        }
        if c == '\u{00AD}' {
            i += 1;
            continue;
        }
        if c.is_whitespace() || c.is_control() {
            if out.chars.last().is_some_and(|&l| l != ' ') {
                out.chars.push(' ');
                out.map.push(i as u32);
            }
            i += 1;
            continue;
        }
        for d in std::iter::once(c).nfkd() {
            if ('\u{0300}'..='\u{036F}').contains(&d) {
                continue;
            }
            for l in d.to_lowercase() {
                out.chars.push(l);
                out.map.push(i as u32);
            }
        }
        i += 1;
    }
    out
}

pub fn normalize_str(s: &str) -> Vec<char> {
    let v: Vec<char> = s.chars().collect();
    let mut n = normalize(&v).chars;
    while n.last() == Some(&' ') {
        n.pop();
    }
    n
}

/// Edits allowed for a pattern: none when exact or very short, else len/3 clamped to 1..=4.
pub fn max_edits(pat_len: usize, fuzzy: bool) -> u32 {
    if !fuzzy || pat_len <= 3 {
        0
    } else {
        (pat_len / 3).clamp(1, 4) as u32
    }
}

/// A match in normalized-char coordinates: `start..end`, with its edit distance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    pub start: usize,
    pub end: usize,
    pub dist: u32,
}

/// Non-overlapping matches of `pat` in `text` with at most `k` edits, in text order.
pub fn find_all(text: &[char], pat: &[char], k: u32) -> Vec<Hit> {
    let m = pat.len();
    if m == 0 || text.is_empty() {
        return vec![];
    }
    if k == 0 || m > 64 {
        // ponytail: patterns over 64 chars fall back to exact match (one u64 word for Myers).
        let mut out = vec![];
        let mut i = 0;
        while i + m <= text.len() {
            if text[i..i + m] == *pat {
                out.push(Hit {
                    start: i,
                    end: i + m,
                    dist: 0,
                });
                i += m;
            } else {
                i += 1;
            }
        }
        return out;
    }

    // Myers ends with score <= k; keep the best end of each run of consecutive ends.
    let ends = myers_ends(text, pat, k);
    let word = |c: &char| c.is_alphanumeric();
    let ends_word = |j: usize| text.get(j + 1).is_none_or(|c| !word(c));
    let starts_word = |s: usize| s == 0 || !word(&text[s - 1]);
    let mut best_ends: Vec<(usize, u32)> = vec![];
    let mut prev = None;
    for (j, sc) in ends {
        match best_ends.last_mut() {
            Some(last) if prev == Some(j - 1) => {
                if sc < last.1 || (sc == last.1 && ends_word(j) && !ends_word(last.0)) {
                    *last = (j, sc);
                }
            }
            _ => best_ends.push((j, sc)),
        }
        prev = Some(j);
    }

    let mut out: Vec<Hit> = vec![];
    for (e, _) in best_ends {
        let end = e + 1;
        let lo = end.saturating_sub(m + k as usize);
        let hi = end.saturating_sub(m.saturating_sub(k as usize).max(1));
        let mut best: Option<Hit> = None;
        for s in lo..=hi {
            let d = lev(pat, &text[s..end]);
            let better = match best {
                None => true,
                Some(b) => {
                    d < b.dist
                        || (d == b.dist
                            && (starts_word(s), std::cmp::Reverse((end - s).abs_diff(m)))
                                > (
                                    starts_word(b.start),
                                    std::cmp::Reverse((b.end - b.start).abs_diff(m)),
                                ))
                }
            };
            if better {
                best = Some(Hit {
                    start: s,
                    end,
                    dist: d,
                });
            }
        }
        if let Some(h) = best.filter(|h| h.dist <= k) {
            if out.last().is_none_or(|l| h.start >= l.end) {
                out.push(h);
            }
        }
    }
    out
}

fn myers_ends(text: &[char], pat: &[char], k: u32) -> Vec<(usize, u32)> {
    let m = pat.len();
    let mut ascii = [0u64; 128];
    let mut other: HashMap<char, u64> = HashMap::new();
    for (i, &c) in pat.iter().enumerate() {
        let bit = 1u64 << i;
        if (c as u32) < 128 {
            ascii[c as usize] |= bit;
        } else {
            *other.entry(c).or_default() |= bit;
        }
    }
    let high = 1u64 << (m - 1);
    let (mut pv, mut mv, mut score) = (!0u64, 0u64, m as u32);
    let mut out = vec![];
    for (j, &c) in text.iter().enumerate() {
        let eq = if (c as u32) < 128 {
            ascii[c as usize]
        } else {
            other.get(&c).copied().unwrap_or(0)
        };
        let xv = eq | mv;
        let xh = ((eq & pv).wrapping_add(pv) ^ pv) | eq;
        let mut ph = mv | !(xh | pv);
        let mut mh = pv & xh;
        if ph & high != 0 {
            score += 1;
        } else if mh & high != 0 {
            score -= 1;
        }
        ph <<= 1; // no carry-in: a match may start anywhere in the text
        mh <<= 1;
        pv = mh | !(xv | ph);
        mv = ph & xv;
        if score <= k {
            out.push((j, score));
        }
    }
    out
}

/// Plain Levenshtein distance.
pub fn lev(a: &[char], b: &[char]) -> u32 {
    let mut row: Vec<u32> = (0..=b.len() as u32).collect();
    for i in 1..=a.len() {
        let mut prev = row[0];
        row[0] = i as u32;
        for j in 1..=b.len() {
            let tmp = row[j];
            row[j] = (row[j] + 1)
                .min(row[j - 1] + 1)
                .min(prev + u32::from(a[i - 1] != b[j - 1]));
            prev = tmp;
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    fn found(text: &str, pat: &str, fuzzy: bool) -> Vec<String> {
        let n = normalize(&chars(text));
        let p = normalize_str(pat);
        find_all(&n.chars, &p, max_edits(p.len(), fuzzy))
            .into_iter()
            .map(|h| n.chars[h.start..h.end].iter().collect())
            .collect()
    }

    #[test]
    fn normalization() {
        let src = chars("Ca\u{0301}fe\u{0301}  ﬁne re-\r\nnder");
        let n = normalize(&src);
        assert_eq!(n.chars.iter().collect::<String>(), "cafe fine render");
        assert_eq!(n.map.len(), n.chars.len());
        // the "ﬁ" ligature (source index 8) expands to "fi", both mapping back to it
        assert_eq!((n.map[5], n.map[6]), (8, 8));
    }

    #[test]
    fn exact() {
        assert_eq!(
            found("The Renderer renders; RENDERER.", "renderer", false),
            vec!["renderer", "renderer"]
        );
        assert!(found("The renderer", "rendrer", false).is_empty());
    }

    #[test]
    fn fuzzy_typos() {
        assert_eq!(
            found("the renderer keeps", "rendrer", true),
            vec!["renderer"]
        );
        assert_eq!(found("the baseline uses", "baslin", true), vec!["baselin"]); // 2 inserts → best window
        assert_eq!(
            found("routine maintenance of", "maintenence", true),
            vec!["maintenance"]
        );
        assert_eq!(found("I receive mail", "recieve", true), vec!["receive"]); // transposition = 2 edits
        assert!(found("completely different words", "renderer", true).is_empty());
    }

    #[test]
    fn fuzzy_multibyte_script() {
        // Bengali: one wrong consonant still matches; vowel signs are not stripped.
        let hits = found("আমার সোনার বাংলা আমি তোমায় ভালোবাসি", "বাংলো", true);
        assert_eq!(hits.first().map(String::as_str), Some("বাংলা"));
    }

    #[test]
    fn myers_agrees_with_dp() {
        let text = chars("abcdefghij kitten sitting mitten");
        let pat = chars("sittn");
        for (e, s) in myers_ends(&text, &pat, 2) {
            let best = (0..=e).map(|st| lev(&pat, &text[st..=e])).min().unwrap();
            assert_eq!(best, s, "end {e}");
        }
    }
}
