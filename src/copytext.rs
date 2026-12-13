//! Turns a text selection into the string that goes on the clipboard.
//!
//! PDFium gives the page's characters in reading order, with "\r\n" at the end of every printed
//! line and U+0002 where a word was hyphenated across a line break. Copied as is, a paragraph
//! pastes as ragged lines with invisible control characters inside words, and a review copy
//! (ACL, `lineno`) pastes with its margin line numbers inside the sentences. This module:
//!
//! - drops margin line numbers: digit-only tokens that count up down a strip of the page where
//!   nothing else is printed (a numbered column inside a table is crossed by the body text above
//!   and below it, so it stays);
//! - repairs words hyphenated at a line break ("of\u{2}fers" → "offers", also when PDFium kept
//!   the printed hyphen), keeping the hyphen of a compound ("state-of-the-art");
//! - expands typographic ligatures (ﬁ → fi) and drops control and replacement characters;
//! - rejoins the lines of a paragraph. A line break is kept unless the page geometry shows the
//!   line simply wrapped: it is prose (no table-sized gaps), ends where its column or its
//!   neighbouring lines end, and the next line continues it without an indent or a gap; or the
//!   next line sits on the same row (PDFium splits a line at a raised footnote mark). Headings,
//!   table rows, list items and a paragraph's last line keep their breaks: when in doubt the
//!   copy keeps the printed layout rather than running text together.
//!
//! Positions are display points (y down), as in `PageText::boxes`.

use egui::Rect;

/// One page's text and the part of it that is selected (`from..=to`, character indices).
pub struct PageSel<'a> {
    pub chars: &'a [char],
    pub boxes: &'a [Rect],
    pub from: usize,
    pub to: usize,
}

/// The clipboard text for a selection that may span several pages, in page order.
pub fn copy_text(pages: &[PageSel]) -> String {
    let mut out = String::new();
    // The last line written and its page, to decide how the next one joins it.
    let mut prev: Option<(usize, Line)> = None;
    for (pi, sel) in pages.iter().enumerate() {
        let n = sel.chars.len().min(sel.boxes.len());
        let (chars, boxes) = (&sel.chars[..n], &sel.boxes[..n]);
        let skip = margin_numbers(chars, boxes);
        let lines = page_lines(chars, boxes, &skip);
        for line in &lines {
            let (a, b) = (line.start.max(sel.from), line.end.min(sel.to.saturating_add(1)));
            if a >= b {
                continue;
            }
            let text = clean(&chars[a..b], &boxes[a..b], &skip[a..b]);
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            if let Some((pp, p)) = &prev {
                if !join(p, line, *pp == pi) {
                    out.push('\n');
                } else if out.ends_with('-') {
                    // A hyphen at a wrap: a word broken in two, or a compound broken at its hyphen.
                    if !compound(&out) && text.starts_with(char::is_lowercase) {
                        out.pop();
                    }
                } else {
                    out.push(' ');
                }
            }
            out.push_str(text);
            prev = Some((pi, line.clone()));
        }
    }
    if cfg!(windows) {
        out = out.replace('\n', "\r\n");
    }
    out
}

/// The text ends with a word that, before its final hyphen, already has one ("state-of-the-").
fn compound(s: &str) -> bool {
    let word = s.rsplit(char::is_whitespace).next().unwrap_or("");
    word.strip_suffix('-').is_some_and(|w| w.contains('-'))
}

/// A printed line of a page: its characters (`start..end`, line break excluded) and where it sits.
#[derive(Clone)]
struct Line {
    start: usize,
    end: usize,
    /// Every visible character. PDFium sometimes merges two printed rows into one line (at a
    /// hyphenated word), so the joins look at the first and last characters instead.
    rect: Rect,
    first: Rect,
    last: Rect,
    /// Typical character height: the unit for every tolerance.
    em: f32,
    /// The line's first and last printed rows are words at word spacing, not cells of a table
    /// (PDFium can merge a line with the next row, even with a figure's labels beside it).
    prose_first: bool,
    prose_last: bool,
    /// The text wrapped here: the line ends at its column's end edge (right, or left in
    /// right-to-left text), or where the lines around it end (an indented block, an abstract).
    full: bool,
    /// Starts after its column's start edge: a paragraph's first line.
    indented: bool,
    /// Rows and columns can't be judged: rotated or vertical text, or no character positions.
    no_layout: bool,
    /// The page's text runs right to left.
    rtl: bool,
}

/// Whether line `n` continues line `l` (joined with a space) rather than starting a new line.
fn join(l: &Line, n: &Line, same_page: bool) -> bool {
    if l.no_layout || n.no_layout {
        return false;
    }
    if same_page && same_row(l.last, n.first) && after(l, n) {
        return true;
    }
    // Below `l` in the same column, or at the top of the next column or page.
    let below = same_page
        && n.first.top() >= l.last.bottom() - l.em * 0.5
        && overlap(l.rect.left(), l.rect.right(), n.rect.left(), n.rect.right()) > 0.0;
    if below && n.first.top() - l.last.bottom() > 1.2 * l.em.max(n.em) {
        return false; // a gap: a new block
    }
    // In the same column, a paragraph's first line is indented from the line above it; at the
    // top of a column there is only the column itself to measure against.
    let indented = if below {
        if l.rtl {
            n.first.right() < l.rect.right() - 0.5 * l.em
        } else {
            n.first.left() > l.rect.left() + 0.5 * l.em
        }
    } else {
        n.indented
    };
    l.full && n.prose_first && !indented
}

/// Two characters on the same printed row: they share part of their height.
fn same_row(a: Rect, b: Rect) -> bool {
    a.bottom().min(b.bottom()) - a.top().max(b.top()) > 0.25 * a.height().min(b.height())
}

/// `n` starts where `l` ends or further along the row.
fn after(l: &Line, n: &Line) -> bool {
    if l.rtl {
        n.first.right() <= l.last.left() + l.em * 0.5
    } else {
        n.first.left() >= l.last.right() - l.em * 0.5
    }
}

fn overlap(a0: f32, a1: f32, b0: f32, b1: f32) -> f32 {
    a1.min(b1) - a0.max(b0)
}

/// The gap between two characters along a row, whichever comes first (negative if they overlap).
fn gap(a: Rect, b: Rect) -> f32 {
    (b.left() - a.right()).max(a.left() - b.right())
}

/// Vertical text: most characters sit under the previous one rather than beside it. (A line's
/// outline can't tell: PDFium may merge a line with the rows below it, beside a figure.)
fn vertical(ink: &[usize], boxes: &[Rect]) -> bool {
    let pairs = ink.len().saturating_sub(1);
    let stacked = ink
        .windows(2)
        .filter(|w| {
            let (p, q) = (boxes[w[0]], boxes[w[1]]);
            !same_row(p, q) && overlap(p.left(), p.right(), q.left(), q.right()) > 0.5 * p.width().min(q.width())
        })
        .count();
    pairs >= 3 && stacked * 2 > pairs
}

fn is_ink(c: char, b: Rect) -> bool {
    !c.is_whitespace() && !c.is_control() && placed(b)
}

/// A usable character position. A crafted PDF can make PDFium report infinite or NaN boxes:
/// those count as no position at all, so no arithmetic below ever sees them.
fn placed(b: Rect) -> bool {
    b.is_finite() && b.is_positive()
}

/// The characters of one line as clipboard text. `skip` marks margin line numbers.
fn clean(chars: &[char], boxes: &[Rect], skip: &[bool]) -> String {
    let mut s = String::with_capacity(chars.len());
    let mut squeeze = false; // after a dropped line number: no double space
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if skip[i] {
            squeeze = s.is_empty() || s.ends_with(char::is_whitespace);
            i += 1;
            continue;
        }
        if squeeze && c.is_whitespace() {
            i += 1;
            continue;
        }
        squeeze = false;
        match c {
            // A hyphen where the text wraps to another row. PDFium writes U+0002 for one it
            // recognised; a printed '-' followed by text on another row is the same thing.
            '\u{2}' | '-' | '\u{2010}' => {
                let next = (i + 1..chars.len())
                    .find(|&j| !skip[j] && !chars[j].is_whitespace() && !chars[j].is_control());
                let wraps = c == '\u{2}'
                    || next.is_some_and(|j| {
                        placed(boxes[i]) && placed(boxes[j]) && !same_row(boxes[i], boxes[j])
                    });
                if !wraps {
                    s.push(c);
                    i += 1;
                    continue;
                }
                // Keep it in a compound or before a capital or digit ("COVID-19"); never twice.
                let lower = next.is_some_and(|j| chars[j].is_lowercase());
                if !s.ends_with('-') && (compound(&format!("{s}-")) || !lower) {
                    s.push(if c == '\u{2}' { '-' } else { c });
                }
                // Resume at the next character: no space inside the word.
                i = next.unwrap_or(chars.len());
                continue;
            }
            '\u{FB00}' => s.push_str("ff"),
            '\u{FB01}' => s.push_str("fi"),
            '\u{FB02}' => s.push_str("fl"),
            '\u{FB03}' => s.push_str("ffi"),
            '\u{FB04}' => s.push_str("ffl"),
            '\u{FB05}' | '\u{FB06}' => s.push_str("st"),
            // Soft hyphens are invisible unless a line breaks there; the line is being rejoined.
            '\u{00AD}' | '\u{FFFD}' | '\u{FFFE}' | '\u{FEFF}' => {}
            '\t' => s.push('\t'),
            c if c.is_control() => {}
            c => s.push(c),
        }
        i += 1;
    }
    s
}

/// Margin line numbers of a review copy: which characters to leave out.
///
/// A token qualifies when it is 1-4 ASCII digits standing alone (nothing glued on either side
/// on its row). Tokens sharing a left or right edge form a strip, which counts as line numbers
/// when it has at least five, they count up from top to bottom in a regular step (1, or 5 for
/// `\modulolinenumbers[5]`), and no line of text starts or ends in the strip's band. Text may
/// pass through the band (a full-width abstract over a strip between the columns), but a line
/// that starts there lines up with the numbers: they are the first column of a table, not a
/// margin.
fn margin_numbers(chars: &[char], boxes: &[Rect]) -> Vec<bool> {
    let mut skip = vec![false; chars.len()];
    let ink = |k: usize| is_ink(chars[k], boxes[k]);
    let glued =
        |p: usize, q: usize| ink(p) && ink(q) && same_row(boxes[p], boxes[q]) && gap(boxes[p], boxes[q]) < 0.4 * boxes[p].height();
    struct Tok {
        a: usize,
        b: usize,
        rect: Rect,
        value: u32,
    }
    let mut toks = vec![];
    let mut k = 0;
    while k < chars.len() {
        if !(chars[k].is_ascii_digit() && ink(k)) {
            k += 1;
            continue;
        }
        let a = k;
        while k + 1 < chars.len() && chars[k + 1].is_ascii_digit() && glued(k, k + 1) {
            k += 1;
        }
        let b = k + 1;
        k = b;
        let alone = !(a > 0 && glued(a - 1, a)) && !(b < chars.len() && glued(b - 1, b));
        if alone && b - a <= 4 {
            let rect = (a..b).fold(Rect::NOTHING, |r, j| r.union(boxes[j]));
            let value = chars[a..b].iter().fold(0u32, |v, c| v * 10 + c.to_digit(10).unwrap_or(0));
            toks.push(Tok { a, b, rect, value });
        }
    }
    if toks.len() < 5 {
        return skip;
    }
    let mut strip = vec![false; toks.len()];
    for edge in [Rect::left as fn(&Rect) -> f32, Rect::right] {
        let mut order: Vec<usize> = (0..toks.len()).collect();
        order.sort_by(|&x, &y| edge(&toks[x].rect).total_cmp(&edge(&toks[y].rect)));
        // Runs of tokens whose edge is within 1.5 pt of the previous one.
        let mut groups: Vec<Vec<usize>> = vec![];
        for &t in &order {
            match groups.last_mut() {
                Some(g) if (edge(&toks[t].rect) - edge(&toks[*g.last().unwrap()].rect)).abs() <= 1.5 => g.push(t),
                _ => groups.push(vec![t]),
            }
        }
        for mut g in groups.into_iter().filter(|g| g.len() >= 5) {
            g.sort_by(|&x, &y| toks[x].rect.top().total_cmp(&toks[y].rect.top()));
            let steps: Vec<i64> = g.windows(2).map(|w| toks[w[1]].value as i64 - toks[w[0]].value as i64).collect();
            if steps.iter().any(|&d| d <= 0) {
                continue; // not counting up the page
            }
            let mut sorted = steps.clone();
            sorted.sort_unstable();
            let modal = sorted[sorted.len() / 2];
            if !(1..=10).contains(&modal) || steps.iter().filter(|&&d| d == modal).count() * 5 < steps.len() * 3 {
                continue;
            }
            // Nothing else on the page may be printed in the strip's band.
            let (lo, hi) = g.iter().fold((f32::MAX, f32::MIN), |(lo, hi), &t| {
                (lo.min(toks[t].rect.left()), hi.max(toks[t].rect.right()))
            });
            let mine = |j: usize| g.iter().any(|&t| (toks[t].a..toks[t].b).contains(&j));
            let in_band = |j: usize| overlap(lo + 0.5, hi - 0.5, boxes[j].left(), boxes[j].right()) > 0.0;
            let mut aligned = false;
            let mut start = 0;
            for i in 0..=chars.len() {
                if i < chars.len() && chars[i] != '\n' && chars[i] != '\r' {
                    continue;
                }
                let mut text = (start..i).filter(|&j| ink(j) && !mine(j));
                let (first, last) = (text.next(), text.next_back()); // one character: `first` covers it
                aligned |= first.is_some_and(in_band) || last.is_some_and(in_band);
                start = i + 1;
            }
            if !aligned {
                for t in g {
                    strip[t] = true;
                }
            }
        }
    }
    for (t, tok) in toks.iter().enumerate() {
        if strip[t] {
            skip[tok.a..tok.b].fill(true);
        }
    }
    skip
}

/// Splits a page's text at its line breaks and works out each line's place in its column.
fn page_lines(chars: &[char], boxes: &[Rect], skip: &[bool]) -> Vec<Line> {
    let mut lines = vec![];
    let mut start = 0;
    for i in 0..=chars.len() {
        if i < chars.len() && chars[i] != '\n' && chars[i] != '\r' {
            continue;
        }
        let ink: Vec<usize> = (start..i).filter(|&k| !skip[k] && is_ink(chars[k], boxes[k])).collect();
        let text = (start..i).any(|k| !skip[k] && !chars[k].is_whitespace() && !chars[k].is_control());
        if ink.is_empty() && text {
            // Text PDFium gave no positions for: copied as its own line, never joined.
            let r = Rect::NOTHING;
            lines.push(Line {
                start,
                end: i,
                rect: r,
                first: r,
                last: r,
                em: 1.0,
                prose_first: false,
                prose_last: false,
                full: false,
                indented: false,
                no_layout: true,
                rtl: false,
            });
        }
        if let (Some(&f), Some(&l)) = (ink.first(), ink.last()) {
            let rect = ink.iter().fold(Rect::NOTHING, |r, &k| r.union(boxes[k]));
            let mut heights: Vec<f32> = ink.iter().map(|&k| boxes[k].height()).collect();
            heights.sort_by(f32::total_cmp);
            let em = heights[heights.len() / 2].max(1.0);
            // Split into printed rows; a row is prose if no gap in it is wider than a word space.
            let mut rows: Vec<&[usize]> = vec![];
            let mut r0 = 0;
            for k in 1..=ink.len() {
                if k == ink.len() || !same_row(boxes[ink[k - 1]], boxes[ink[k]]) {
                    rows.push(&ink[r0..k]);
                    r0 = k;
                }
            }
            let prose = |row: &[usize]| row.windows(2).all(|w| gap(boxes[w[0]], boxes[w[1]]) <= 1.5 * em);
            let (prose_first, prose_last) = (prose(rows[0]), prose(rows[rows.len() - 1]));
            lines.push(Line {
                start,
                end: i,
                rect,
                first: boxes[f],
                last: boxes[l],
                em,
                prose_first,
                prose_last,
                full: false,
                indented: false,
                no_layout: vertical(&ink, boxes),
                rtl: false,
            });
        }
        start = i + 1;
    }
    let rtl = is_rtl(chars);
    for i in 0..lines.len() {
        if lines[i].no_layout {
            continue; // never joined
        }
        let l = &lines[i];
        let (left, right, em) = (l.rect.left(), l.rect.right(), l.em);
        // The line's column: lines starting near the same edge. Its edges are percentiles of
        // theirs, so one wide caption or a short last line can't move them.
        let peers: Vec<&Line> = lines
            .iter()
            .filter(|m| !m.no_layout)
            .filter(|m| if rtl { (m.rect.right() - right).abs() } else { (m.rect.left() - left).abs() } <= 3.0 * em)
            .collect();
        let mut lefts: Vec<f32> = peers.iter().map(|m| m.rect.left()).collect();
        let mut rights: Vec<f32> = peers.iter().map(|m| m.rect.right()).collect();
        lefts.sort_by(f32::total_cmp);
        rights.sort_by(f32::total_cmp);
        // The line is always its own peer, but never index on that: fall back to its own edges.
        let col_left = lefts.get(lefts.len() / 4).copied().unwrap_or(left);
        let col_right = rights.get(rights.len() * 3 / 4).copied().unwrap_or(right);
        // Where the line ends, not its extent: a merged two-row line's last row may be short.
        let end = |m: &Line| if rtl { m.last.left() } else { m.last.right() };
        let at_edge = peers.len() >= 2
            && if rtl { end(l) <= col_left + em } else { end(l) >= col_right - em };
        // Inside an indented block (an abstract, a quotation) the column edge is never reached:
        // a long line that ends where a neighbouring prose line ends has wrapped too.
        let long = l.rect.width() >= 0.5 * (col_right - col_left);
        let with_neighbour = long
            && [i.wrapping_sub(1), i + 1].iter().filter_map(|&j| lines.get(j)).any(|m| {
                !m.no_layout
                    && m.prose_last
                    && overlap(m.rect.left(), m.rect.right(), left, right) >= 0.5 * m.rect.width().min(l.rect.width())
                    && (end(m) - end(l)).abs() <= 0.5 * em
            });
        let full = l.prose_last && (at_edge || with_neighbour);
        let indented = if rtl {
            l.first.right() < col_right - 0.5 * em
        } else {
            l.first.left() > col_left + 0.5 * em
        };
        let line = &mut lines[i];
        (line.full, line.indented, line.rtl) = (full, indented, rtl);
    }
    lines
}

/// Mostly right-to-left script (Hebrew, Arabic, Syriac, Thaana, N'Ko and their presentation forms).
fn is_rtl(chars: &[char]) -> bool {
    let (mut rtl, mut ltr) = (0, 0);
    for &c in chars {
        if matches!(c, '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}') {
            rtl += 1;
        } else if c.is_alphabetic() {
            ltr += 1;
        }
    }
    rtl > ltr
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2};

    /// A page laid out from rows of (x, y, text): one box per character, 6 pt wide, 10 pt tall,
    /// with "\r\n" between rows the way PDFium reports them.
    fn page(rows: &[(f32, f32, &str)]) -> (Vec<char>, Vec<Rect>) {
        let (mut chars, mut boxes) = (vec![], vec![]);
        for (i, &(x, y, text)) in rows.iter().enumerate() {
            if i > 0 {
                chars.extend(['\r', '\n']);
                boxes.extend([Rect::NOTHING, Rect::NOTHING]);
            }
            push_row(&mut chars, &mut boxes, x, y, text);
        }
        (chars, boxes)
    }

    /// Characters of one printed row, left to right; spaces get no box, as from PDFium.
    fn push_row(chars: &mut Vec<char>, boxes: &mut Vec<Rect>, x: f32, y: f32, text: &str) {
        for (k, c) in text.chars().enumerate() {
            chars.push(c);
            boxes.push(if c == ' ' {
                Rect::NOTHING
            } else {
                Rect::from_min_size(pos2(x + 6.0 * k as f32, y), vec2(6.0, 10.0))
            });
        }
    }

    fn all(chars: &[char], boxes: &[Rect]) -> String {
        let sel = PageSel { chars, boxes, from: 0, to: chars.len().saturating_sub(1) };
        copy_text(&[sel]).replace("\r\n", "\n")
    }

    fn copy_all(rows: &[(f32, f32, &str)]) -> String {
        let (chars, boxes) = page(rows);
        all(&chars, &boxes)
    }

    fn clean_str(s: &str) -> String {
        let chars: Vec<char> = s.chars().collect();
        clean(&chars, &vec![Rect::NOTHING; chars.len()], &vec![false; chars.len()])
    }

    #[test]
    fn wrapped_paragraph_joins_but_paragraphs_and_headings_stay() {
        let text = copy_all(&[
            (72.0, 60.0, "1 Introduction"),
            (87.0, 80.0, "The quick brown fox jumps over"), // indented first line, full
            (72.0, 92.0, "the lazy dog and then it runs to"),
            (72.0, 104.0, "the end."), // short: the paragraph ends
            (87.0, 116.0, "Next paragraph starts here ok."),
            (72.0, 128.0, "and wraps once more to the edge"),
        ]);
        assert_eq!(
            text,
            "1 Introduction\nThe quick brown fox jumps over the lazy dog and then it runs to the end.\n\
             Next paragraph starts here ok. and wraps once more to the edge"
        );
    }

    #[test]
    fn hyphenation_at_line_break() {
        assert_eq!(clean_str("of\u{2}fers"), "offers");
        assert_eq!(clean_str("state-of-the-\u{2}art"), "state-of-the-art");
        assert_eq!(clean_str("state-of-the\u{2}art"), "state-of-the-art");
        assert_eq!(clean_str("COVID\u{2}19"), "COVID-19");
        // A visible hyphen ending a full line: a compound keeps it, a broken word loses it.
        let text = copy_all(&[(72.0, 80.0, "a very well-known state-of-"), (72.0, 92.0, "the-art method is used here")]);
        assert_eq!(text, "a very well-known state-of-the-art method is used here");
        let text = copy_all(&[(72.0, 80.0, "results are statistically sig-"), (72.0, 92.0, "nificant across all the tests")]);
        assert_eq!(text, "results are statistically significant across all the tests");
    }

    #[test]
    fn ligatures_and_control_characters() {
        assert_eq!(
            clean_str("\u{FB01}nal o\u{FB03}ce e\u{FB00}ort\u{0}\u{FFFD} co\u{00AD}operate"),
            "final office effort cooperate"
        );
    }

    #[test]
    fn table_rows_keep_their_line_breaks() {
        // Short rows in a column of full lines: not "full", so not joined.
        let text = copy_all(&[
            (72.0, 60.0, "Results are summarized in the table below:"),
            (72.0, 84.0, "Model A 0.91"), // tables sit apart from the text above
            (72.0, 96.0, "Model B 0.88"),
            (72.0, 108.0, "Model C 0.79"),
        ]);
        assert_eq!(text, "Results are summarized in the table below:\nModel A 0.91\nModel B 0.88\nModel C 0.79");
        // Wide rows with cells far apart are not prose, even when they end at the same place.
        let text = copy_all(&[
            (72.0, 60.0, "Model A           0.91      0.88"),
            (72.0, 72.0, "Model B           0.79      0.80"),
            (72.0, 84.0, "Model C           0.60      0.71"),
        ]);
        assert_eq!(text.lines().count(), 3, "{text}");
    }

    #[test]
    fn same_row_split_rejoins() {
        // PDFium ends a line at a raised footnote mark and resumes on the same row.
        let (mut chars, mut boxes) = page(&[(72.0, 80.0, "in multilingual"), (168.0, 80.0, "settings.")]);
        chars.insert(15, '1');
        boxes.insert(15, Rect::from_min_size(pos2(162.0, 76.0), vec2(4.0, 7.0)));
        assert_eq!(all(&chars, &boxes), "in multilingual1 settings.");
    }

    #[test]
    fn partial_selection_and_gap_between_blocks() {
        let rows = [
            (72.0, 80.0, "alpha beta gamma delta epsilon"),
            (72.0, 92.0, "zeta eta theta iota kappa lamb"),
            (72.0, 140.0, "mu nu xi omicron pi rho sigma t"), // far below: a new block
        ];
        let (chars, boxes) = page(&rows);
        let from = chars.iter().position(|&c| c == 'g').unwrap(); // starts at "gamma"
        let to = chars.len() - 1;
        let text = copy_text(&[PageSel { chars: &chars, boxes: &boxes, from, to }]).replace("\r\n", "\n");
        assert_eq!(text, "gamma delta epsilon zeta eta theta iota kappa lamb\nmu nu xi omicron pi rho sigma t");
    }

    #[test]
    fn paragraph_continues_across_pages() {
        let (c1, b1) = page(&[(72.0, 700.0, "the first page ends in the middle"), (72.0, 712.0, "of a sentence that goes on and on")]);
        let (c2, b2) = page(&[(72.0, 60.0, "and finishes on the next page.."), (72.0, 72.0, "Short.")]);
        let text = copy_text(&[
            PageSel { chars: &c1, boxes: &b1, from: 0, to: c1.len() - 1 },
            PageSel { chars: &c2, boxes: &b2, from: 0, to: c2.len() - 1 },
        ])
        .replace("\r\n", "\n");
        assert_eq!(
            text,
            "the first page ends in the middle of a sentence that goes on and on and finishes on the next page.. Short."
        );
    }

    #[test]
    fn abstract_lines_ending_together_join() {
        let text = copy_all(&[
            (90.0, 76.0, "Fine-tuning a multimodal model."),
            (90.0, 88.0, "on something new can make it fo"),
            (90.0, 100.0, "already does. We see this in tw"),
            (90.0, 112.0, "Short end."),
            (72.0, 140.0, "Body text runs the full width of the column ok."),
            (72.0, 152.0, "And so it wraps here at the column edge, yes ok"),
        ]);
        assert_eq!(
            text,
            "Fine-tuning a multimodal model. on something new can make it fo already does. We see this in tw Short end.\n\
             Body text runs the full width of the column ok. And so it wraps here at the column edge, yes ok"
        );
    }

    #[test]
    fn margin_line_numbers_are_dropped() {
        // An ACL review copy: zero-padded numbers in the left margin, text from x = 72.
        let body = [
            "We study what a model forgets when it learns",
            "something new and how to repair it without",
            "labels. The fix is one linear solve per layer",
            "and runs in seconds on a laptop with no GPU.",
            "Results hold on five models and two tasks ok.",
        ];
        let (mut chars, mut boxes) = (vec![], vec![]);
        push_row(&mut chars, &mut boxes, 30.0, 60.0, "001");
        chars.push(' ');
        boxes.push(Rect::NOTHING);
        push_row(&mut chars, &mut boxes, 72.0, 60.0, "Abstract");
        for (i, t) in body.iter().enumerate() {
            chars.extend(['\r', '\n']);
            boxes.extend([Rect::NOTHING, Rect::NOTHING]);
            let y = 76.0 + 12.0 * i as f32;
            push_row(&mut chars, &mut boxes, 30.0, y, &format!("{:03}", i + 2));
            chars.push(' ');
            boxes.push(Rect::NOTHING);
            push_row(&mut chars, &mut boxes, 72.0, y, t);
        }
        let text = all(&chars, &boxes);
        assert!(!text.contains("00"), "{text}");
        assert!(text.starts_with("Abstract\nWe study what a model forgets when it learns something new"), "{text}");
    }

    #[test]
    fn line_number_inside_a_hyphenated_word() {
        // PDFium merged "ques-" with the next row, whose margin number came between: "ques-008 tions".
        let (mut chars, mut boxes) = (vec![], vec![]);
        for (i, (num, text)) in [("006", "and vision models that learn"), ("007", "Bangla answer English ques-")].iter().enumerate() {
            if i > 0 {
                chars.extend(['\r', '\n']);
                boxes.extend([Rect::NOTHING, Rect::NOTHING]);
            }
            let y = 60.0 + 12.0 * i as f32;
            push_row(&mut chars, &mut boxes, 30.0, y, num);
            chars.push(' ');
            boxes.push(Rect::NOTHING);
            push_row(&mut chars, &mut boxes, 72.0, y, text);
        }
        push_row(&mut chars, &mut boxes, 30.0, 84.0, "008");
        chars.push(' ');
        boxes.push(Rect::NOTHING);
        push_row(&mut chars, &mut boxes, 72.0, 84.0, "tions worse. Retraining is the");
        for (i, (num, text)) in [("009", "usual remedy but it needs labels"), ("010", "of the old skill before training")].iter().enumerate() {
            chars.extend(['\r', '\n']);
            boxes.extend([Rect::NOTHING, Rect::NOTHING]);
            let y = 96.0 + 12.0 * i as f32;
            push_row(&mut chars, &mut boxes, 30.0, y, num);
            chars.push(' ');
            boxes.push(Rect::NOTHING);
            push_row(&mut chars, &mut boxes, 72.0, y, text);
        }
        let text = all(&chars, &boxes);
        assert!(text.contains("English questions worse."), "{text}");
        assert!(!text.contains("00"), "{text}");
    }

    #[test]
    fn numbered_table_column_is_kept() {
        // Row numbers inside the body: prose lines above and below cross their band.
        let text = copy_all(&[
            (72.0, 40.0, "Body text above the table runs across it."),
            (72.0, 64.0, "1     Alpha    0.91"),
            (72.0, 76.0, "2     Beta     0.88"),
            (72.0, 88.0, "3     Gamma    0.79"),
            (72.0, 100.0, "4     Delta    0.70"),
            (72.0, 112.0, "5     Eps      0.61"),
            (72.0, 136.0, "Body text below the table runs across it."),
        ]);
        for n in ["1 ", "2 ", "3 ", "4 ", "5 "] {
            assert!(text.contains(&format!("\n{n}")), "{n:?} lost: {text}");
        }
    }

    #[test]
    fn right_to_left_paragraph() {
        // Hebrew set right to left from x = 282: full lines also reach the left edge at 120.
        let rows = ["אבגדה ובזחט יכלמנ סעפצק רשת", "אבגדה ובזחט יכלמנ סעפצק רשת", "אבגדה ובזח", "אבגדה ובזחט יכלמנ סעפצק רשת"];
        let (mut chars, mut boxes) = (vec![], vec![]);
        for (i, row) in rows.iter().enumerate() {
            if i > 0 {
                chars.extend(['\r', '\n']);
                boxes.extend([Rect::NOTHING, Rect::NOTHING]);
            }
            for (k, c) in row.chars().enumerate() {
                chars.push(c);
                boxes.push(if c == ' ' {
                    Rect::NOTHING
                } else {
                    Rect::from_min_size(pos2(276.0 - 6.0 * k as f32, 80.0 + 12.0 * i as f32), vec2(6.0, 10.0))
                });
            }
        }
        let text = all(&chars, &boxes);
        assert_eq!(text.lines().count(), 2, "{text}"); // the short line ends the paragraph
    }

    #[test]
    fn line_merged_through_a_figure_still_joins() {
        // PDFium merged a line with figure labels far below it: its outline is taller than wide,
        // but its characters run along rows, so it is not vertical text.
        let (mut chars, mut boxes) = page(&[(72.0, 80.0, "the error on English goes from 17.5")]);
        chars.extend(['\r', '\n']);
        boxes.extend([Rect::NOTHING, Rect::NOTHING]);
        push_row(&mut chars, &mut boxes, 72.0, 92.0, "to 28.3 on the new task, all in En");
        for (k, label) in ["GLM", "Hindi", "GOT", "Chinese", "0", "20", "40", "60", "80"].iter().enumerate() {
            push_row(&mut chars, &mut boxes, 72.0, 300.0 + 20.0 * k as f32, label);
        }
        let text = all(&chars, &boxes);
        assert!(text.starts_with("the error on English goes from 17.5 to 28.3"), "{text}");
    }

    #[test]
    fn vertical_text_keeps_line_breaks() {
        let (mut chars, mut boxes) = (vec![], vec![]);
        for (col, word) in ["縦書き文章", "次の行です"].iter().enumerate() {
            if col > 0 {
                chars.extend(['\r', '\n']);
                boxes.extend([Rect::NOTHING, Rect::NOTHING]);
            }
            for (k, c) in word.chars().enumerate() {
                chars.push(c);
                boxes.push(Rect::from_min_size(pos2(300.0 - 12.0 * col as f32, 80.0 + 12.0 * k as f32), vec2(10.0, 10.0)));
            }
        }
        assert_eq!(all(&chars, &boxes), "縦書き文章\n次の行です");
    }

    #[test]
    fn hostile_positions_never_panic() {
        // Infinite and NaN boxes, as a crafted PDF could make PDFium report.
        let bad = [
            Rect::from_min_max(pos2(f32::NEG_INFINITY, 0.0), pos2(f32::INFINITY, 10.0)),
            Rect::from_min_max(pos2(f32::NAN, f32::NAN), pos2(f32::NAN, f32::NAN)),
            Rect::from_min_max(pos2(-3e38, -3e38), pos2(3e38, 3e38)),
            Rect::from_min_max(pos2(0.0, 0.0), pos2(f32::MAX, f32::MAX)),
        ];
        for b in bad {
            let (mut chars, mut boxes) = page(&[(72.0, 80.0, "a normal line of text here"), (72.0, 92.0, "001 and another one ends -")]);
            for k in (0..chars.len()).step_by(3) {
                boxes[k] = b;
            }
            chars.extend(['\r', '\n', '0', '0', '2', ' ', 'x', '\u{2}', 'y']);
            boxes.extend([Rect::NOTHING, Rect::NOTHING, b, b, b, Rect::NOTHING, b, b, b]);
            let text = all(&chars, &boxes);
            assert!(text.contains("ormal"), "{b:?}: {text}");
        }
    }

    #[test]
    fn empty_and_whitespace_selections() {
        assert_eq!(copy_text(&[]), "");
        let (chars, boxes) = page(&[(72.0, 80.0, "   ")]);
        assert_eq!(all(&chars, &boxes), "");
        // Mismatched lengths (never from PDFium, but never a panic either).
        let sel = PageSel { chars: &['a', 'b', 'c'], boxes: &[Rect::NOTHING], from: 0, to: 99 };
        assert_eq!(copy_text(&[sel]), "a");
    }
}
