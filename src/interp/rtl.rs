//! Arabic and Hebrew: PDFs hold text as it is drawn, so either whole strings
//! read backwards, or letter after letter sits to the left of the one before,
//! and vowel marks come whenever it suits the program that made the file. So a
//! page with such letters is read again with the place of every character, and
//! its lines are put together from those.

use crate::layout::Char;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Right,
    Left,
    Digit,
    Other,
}

fn kind(c: char) -> Kind {
    match c as u32 {
        0x660..=0x669 | 0x6f0..=0x6f9 => Kind::Digit,
        0x66a..=0x66c | 0x60c | 0x61b | 0x61f => Kind::Other,
        0x590..=0x8ff | 0xfb1d..=0xfdff | 0xfe70..=0xfefc | 0x10800..=0x10fff | 0x1e800..=0x1efff => Kind::Right,
        0x30..=0x39 => Kind::Digit,
        _ if c.is_alphabetic() => Kind::Left,
        _ => Kind::Other,
    }
}

pub fn is_right(c: char) -> bool {
    kind(c) == Kind::Right
}

/// Are there right-to-left letters in this (valid UTF-8) text? Every page is
/// asked, so 32 bytes at a time are searched for the lead bytes of such letters
/// (D6..E0, EF, F0), and only where there are any is it looked at closely.
pub(super) fn any_right(b: &[u8]) -> bool {
    let at = |i: usize| b.get(i).copied().unwrap_or(0);
    let close = |i: usize| match b[i] {
        0xd6..=0xdf => true,
        0xe0 => at(i + 1) < 0xa4,
        0xef => match at(i + 1) {
            0xac => at(i + 2) >= 0x9d, // before that: fi, fl and the like
            0xb9 => at(i + 2) >= 0xb0,
            c => matches!(c, 0xad..=0xb7 | 0xba | 0xbb),
        },
        0xf0 => matches!(at(i + 1), 0x90 | 0x9e) && at(i + 2) >= 0xa0,
        _ => false,
    };
    b.chunks(32).enumerate().any(|(k, c)| {
        // Lanes of a byte each: this must stay a loop the compiler vectorises.
        let lead = |x: u8| (x.wrapping_sub(0xd6) < 10) as u8 | (x.wrapping_sub(0xef) < 2) as u8 | (x == 0xe0) as u8;
        let hit = match <&[u8; 32]>::try_from(c) {
            Ok(c) => c.iter().fold(0, |a, &x| a | lead(x)),
            Err(_) => c.iter().fold(0, |a, &x| a | lead(x)),
        };
        hit != 0 && (k * 32..k * 32 + c.len()).any(close)
    })
}

/// The text of one glyph as it is kept in the font: backwards if it is
/// right-to-left, so that turning the line around puts it right.
pub fn glyph_text(s: &str) -> Option<String> {
    (s.chars().nth(1).is_some() && s.chars().all(is_right)).then(|| s.chars().rev().collect())
}

fn mirror(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '«' => '»',
        '»' => '«',
        c => c,
    }
}

/// A letter with the marks that stand on it.
#[derive(Clone, Debug, PartialEq)]
struct Letter {
    c: char,
    marks: String,
    /// Its line runs from right to left here.
    turned: bool,
}

impl Letter {
    fn new(c: char) -> Letter {
        Letter { c, marks: String::new(), turned: false }
    }
}

/// Is this a sign that belongs to a number it touches ("25%", "$3")? The rules
/// for drawing text of both directions say so, but not behind Arabic letters:
/// there it stands on the other side.
fn unit(c: char, arabic: bool) -> bool {
    !arabic && matches!(c, '%' | '‰' | '$' | '€' | '£' | '¥' | '#' | '°')
}

/// End of the left-to-right run that starts at `i`: words with what is between
/// them, or a number.
fn run_end(c: &[Letter], i: usize, arabic: bool) -> usize {
    let word = kind(c[i].c) == Kind::Left;
    let ascii = |k: usize| c.get(k).is_some_and(|c| c.c.is_ascii_digit());
    let (mut end, mut k) = (i + 1, i + 1);
    while k < c.len() {
        match kind(c[k].c) {
            Kind::Right => break,
            Kind::Left | Kind::Digit => end = k + 1,
            Kind::Other if word => {}
            // Inside a number, one separator at a time.
            Kind::Other if end == k && matches!(c[k].c, '.' | ',' | ':' | '/' | '\u{66b}' | '\u{66c}') => {}
            Kind::Other if end == k && c[k].c == '-' && !arabic && ascii(k - 1) => {}
            Kind::Other => break,
        }
        k += 1;
    }
    if c.get(end).is_some_and(|x| unit(x.c, arabic)) && ascii(end - 1) {
        end += 1;
    }
    end
}

/// Turns around text of right-to-left direction, except runs of the other one.
fn turn_around(c: &mut [Letter]) {
    let (n, mut i) = (c.len(), 0);
    let arabic = c.iter().any(|x| is_right(x.c) && (0x600..0xfb1d).contains(&(x.c as u32)) || (x.c as u32) >= 0xfb50 && is_right(x.c));
    let (mut inside, mut outside) = (Vec::new(), Vec::new());
    while i < n {
        let number = |k: usize| c.get(k).is_some_and(|c| c.c.is_ascii_digit());
        if matches!(kind(c[i].c), Kind::Left | Kind::Digit) || unit(c[i].c, arabic) && number(i + 1) {
            let e = run_end(c, i + unit(c[i].c, arabic) as usize, arabic);
            inside.push(n - e..n - i);
            i = e;
        } else {
            outside.push(n - 1 - i);
            i += 1;
        }
    }
    c.reverse();
    for r in inside {
        c[r].reverse();
    }
    outside.iter().for_each(|&i| c[i].turned = true);
}

/// Brackets are stored by their look or by their sense. How many find no
/// partner if they are left as they are, less how many if they are mirrored?
fn misfits(c: &[Letter]) -> isize {
    let unmatched = |open: fn(char) -> bool, close: fn(char) -> bool| {
        let (mut depth, mut bad) = (0, 0);
        for x in c.iter().filter(|x| x.turned) {
            if open(x.c) {
                depth += 1;
            } else if close(x.c) {
                if depth > 0 { depth -= 1 } else { bad += 1 }
            }
        }
        bad + depth
    };
    let open = |c| matches!(c, '(' | '[' | '{' | '«');
    let close = |c| matches!(c, ')' | ']' | '}' | '»');
    unmatched(open, close) - unmatched(close, open)
}

/// Puts a line, given from left to right, into reading order.
fn reading_order(c: &mut [Letter], page_right: bool) {
    let count = |k: Kind| c.iter().filter(|c| kind(c.c) == k).count();
    let (right, left) = (count(Kind::Right), count(Kind::Left));
    if right == 0 {
        return;
    }
    if right >= left || page_right && right * 4 >= left {
        return turn_around(c);
    }
    // Quotations in other text.
    let mut i = 0;
    while i < c.len() {
        let mut end = i;
        if is_right(c[i].c) {
            for k in i..c.len() {
                match kind(c[k].c) {
                    Kind::Right => end = k + 1,
                    Kind::Left => break,
                    _ => {}
                }
            }
            turn_around(&mut c[i..end]);
        }
        i = end.max(i + 1);
    }
}

/// Vowel marks and points, which stand on a letter and take no room.
fn is_mark(c: char) -> bool {
    matches!(c as u32,
        0x300..=0x36f | 0x591..=0x5bd | 0x5bf | 0x5c1 | 0x5c2 | 0x5c4 | 0x5c5 | 0x5c7
        | 0x610..=0x61a | 0x64b..=0x65f | 0x670 | 0x6d6..=0x6dc | 0x6df..=0x6e4 | 0x6e7 | 0x6e8 | 0x6ea..=0x6ed
        | 0x8d3..=0x8e1 | 0x8e3..=0x8ff | 0xfb1e)
}

/// Fonts with a wrong table call letters marks, but those take room. Of a glyph
/// with several characters each has a share of its width.
fn is_mark_on(all: &[&Char], k: usize) -> bool {
    let c = all[k];
    let part = |j: usize| all.get(j).is_some_and(|o| o.code == c.code && o.font == c.font && o.y == c.y && !is_mark(o.ch));
    is_mark(c.ch) && (c.x1 - c.x0 < 0.12 * c.size || part(k + 1) && all[k + 1].x0 == c.x1 || k > 0 && part(k - 1) && all[k - 1].x1 == c.x0)
}

/// The text of a page with right-to-left letters, in reading order. None if it
/// has no such letters, or is better read in the usual way.
pub(super) fn page<'d>(doc: &'d crate::doc::Doc<'d>, p: &crate::doc::Page<'d>) -> Option<String> {
    let all = crate::layout::letters(doc, p);
    all.iter().any(|c| is_right(c.ch)).then(|| compose(&all)).flatten()
}

/// The text of a page from its characters, in the order they were drawn. None
/// if much of it is not horizontal: that is beyond this.
pub(super) fn compose(all: &[Char]) -> Option<String> {
    let all: Vec<&Char> = all.iter().filter(|c| !c.hidden).collect();
    let level = |c: &Char| c.angle.abs() < 10;
    if all.iter().filter(|c| !level(c)).count() * 5 > all.len() {
        return None;
    }
    let count = |k: Kind| all.iter().filter(|c| kind(c.ch) == k).count();
    let page_right = count(Kind::Right) >= count(Kind::Left);
    let touch = |a: &Char, b: &Char| (a.x0 - b.x1).abs().min((a.x1 - b.x0).abs()) < 0.1 * a.size;
    let (mut page, mut misfit): (Vec<Letter>, _) = (Vec::with_capacity(all.len() * 5 / 4), 0);
    let mut from = 0;
    while from < all.len() {
        // A line: what is drawn one after the other at about one height.
        let (mut y, mut size) = (all[from].y, all[from].size);
        let mut to = from + 1;
        while to < all.len() {
            let c = all[to];
            let apart = match level(all[from]) {
                // A word of Nastaliq script goes down step by step.
                true if (c.y - y).abs() < 1.1 * size && (c.y - all[to - 1].y).abs() < 0.5 * size && is_right(c.ch) && touch(c, all[to - 1]) => false,
                true => (c.y - y).abs() > 0.5 * size.max(c.size) && !(is_mark(c.ch) && (c.y - y).abs() < size),
                false => c.gap == crate::layout::Gap::Jump,
            };
            if apart || level(c) != level(all[from]) {
                break;
            }
            // The larger letters say where the line is.
            if c.size > size * 1.05 {
                (y, size) = (c.y, c.size);
            }
            to += 1;
        }
        let mut row = line(&all[from..to], page_right);
        misfit += misfits(&row);
        if from > 0 {
            page.push(Letter::new('\n'));
        }
        page.append(&mut row);
        from = to;
    }
    let mut out = String::with_capacity(page.len() * 2);
    // What the font has no name for only takes its place.
    for l in page.iter().filter(|l| l.c != '\0') {
        // One program made the page: all its brackets are of one kind.
        out.push(if l.turned && misfit > 0 { mirror(l.c) } else { l.c });
        out.push_str(&l.marks);
    }
    Some(out)
}

/// One line in reading order, given in the order it was drawn.
fn line(all: &[&Char], page_right: bool) -> Vec<Letter> {
    let mut row: Vec<Letter> = Vec::with_capacity(all.len() * 5 / 4);
    if all[0].angle.abs() >= 10 {
        for c in all {
            if c.gap == crate::layout::Gap::Space {
                row.push(Letter::new(' '));
            }
            row.push(Letter::new(c.ch));
        }
        return row;
    }
    let mark: Vec<bool> = (0..all.len()).map(|k| is_mark_on(all, k)).collect();
    // From left to right; where each was in the order of drawing.
    let mut base: Vec<usize> = (0..all.len()).filter(|&k| !mark[k]).collect();
    if base.is_empty() {
        return all.iter().map(|c| Letter::new(c.ch)).collect();
    }
    let mid = |k: usize| (all[k].x0 + all[k].x1) / 2.0;
    // Letters may overlap (Nastaliq script runs downhill), so what was drawn in
    // one go stays in that order, forwards or backwards; only such runs are sorted.
    let mut runs: Vec<Vec<usize>> = Vec::new();
    let mut way = 0; // 1: to the right, -1: to the left
    for k in std::mem::take(&mut base) {
        let c = all[k];
        if let Some(run) = runs.last_mut() {
            let p = all[run[run.len() - 1]];
            let near = 0.12 * p.size.max(c.size); // less than a full stop
            let (on, back) = ((c.x0 - p.x1).abs() < near, (c.x1 - p.x0).abs() < near);
            let next = match (on, back) {
                (true, true) if way != 0 => way,
                (true, true) => if mid(k) >= (p.x0 + p.x1) / 2.0 { 1 } else { -1 },
                (true, false) => 1,
                (false, true) => -1,
                _ => 0,
            };
            if next != 0 && (way == 0 || way == next) {
                run.push(k);
                way = next;
                continue;
            }
            if way < 0 {
                run.reverse();
            }
        }
        way = 0;
        runs.push(vec![k]);
    }
    if way < 0 {
        runs.last_mut().unwrap().reverse();
    }
    let place = |r: &Vec<usize>| r.iter().map(|&k| mid(k)).sum::<f32>() / r.len() as f32;
    runs.sort_by(|a, b| place(a).total_cmp(&place(b)));
    base.extend(runs.into_iter().flatten());
    let mut text: Vec<Letter> = base.iter().map(|&k| Letter::new(all[k].ch)).collect();
    // Marks go to the letter they stand on.
    for (k, m) in all.iter().enumerate().filter(|&(k, _)| mark[k]) {
        let x = mid(k);
        let next = (k + 1..all.len()).take(16).find(|&j| !mark[j]);
        // Part of a glyph with several characters, which stands left of its letter.
        let joined = m.x1 > m.x0 && next.is_some_and(|j| all[j].x0 == all[j - 1].x1 && all[j].font == m.font && all[j].code == m.code);
        let n = base.partition_point(|&b| mid(b) < x);
        let far = |i: usize| {
            let (b, o) = (all[base[i]], base[i]);
            let off = (b.x0 - x).max(x - b.x1).max(0.0);
            // Of two that it touches, the one drawn next to it.
            off + 0.02 * m.size * (o.abs_diff(k).min(9) as f32) + if b.ch.is_alphabetic() { 0.0 } else { m.size }
        };
        let near = n.saturating_sub(3)..(n + 3).min(base.len());
        // Programs that draw from left to right give the marks of Arabic before
        // their letter, those that go from letter to letter behind it.
        let last = (0..k).rev().take(16).find(|&j| !mark[j]);
        let forward = matches!((last, next), (Some(a), Some(b)) if mid(b) > mid(a)) && (m.ch as u32) >= 0x590;
        let drawn = if forward || last.is_none() { next } else { last };
        let touches = |&j: &usize| x > all[j].x0 - 0.3 * m.size && x < all[j].x1 + 0.3 * m.size && all[j].ch.is_alphabetic();
        let own = if joined { next } else { drawn.filter(touches) };
        let at = match own.and_then(|j| near.clone().find(|&i| base[i] == j)) {
            Some(i) => i,
            None => near.min_by(|&a, &b| far(a).total_cmp(&far(b))).unwrap_or(0),
        };
        // Drawn before their letter, they come in the opposite order.
        if k < base[at] {
            text[at].marks.insert(0, m.ch);
        } else {
            text[at].marks.push(m.ch);
        }
    }
    // Gaps between words; more is needed where all letters stand apart.
    let size = all.iter().fold(0f32, |m, c| m.max(c.size));
    let gaps: Vec<f32> = base.windows(2).map(|w| all[w[1]].x0 - all[w[0]].x1).collect();
    let mut usual = 0.0;
    if gaps.len() >= 4 {
        let mut g = gaps.clone();
        let k = g.len() / 3;
        let v = *g.select_nth_unstable_by(k, f32::total_cmp).1;
        if v > 0.07 * size && v < 0.6 * size {
            usual = v;
        }
    }
    let mut end = f32::MIN;
    for (i, l) in text.into_iter().enumerate() {
        let c = all[base[i]];
        if i > 0 {
            let (p, q) = (base[i - 1], base[i]);
            let gap = c.x0 - end;
            let blank = q == p + 1 && c.drawn || p == q + 1 && all[p].drawn;
            if gap > usual + if blank { 0.05 } else { 0.146 } * all[p].size.min(c.size) {
                row.push(Letter::new(' '));
            }
        }
        end = end.max(c.x1);
        row.push(l);
    }
    reading_order(&mut row, page_right);
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_letters() {
        for c in (1..0x20000).filter_map(char::from_u32) {
            for n in [0, 30, 31, 32] {
                let s = "x".repeat(n) + &c.to_string();
                let want = is_right(c);
                // Neighbours in the same blocks may be taken for letters.
                assert!(any_right(s.as_bytes()) >= want, "{c:?}");
            }
        }
        for s in ["", "ﬁﬂ “quoted” – 𝐴 é", "\u{fffd}"] {
            assert!(!any_right(s.repeat(9).as_bytes()), "{s}");
        }
    }

    #[test]
    fn pieces() {
        for (drawn, want) in [
            ("םלוע םולש", "שלום עולם"),
            ("2024 תנשב ןכ", "כן בשנת 2024"),
            ("the word םולש means", "the word שלום means"),
            (")םולש( ןכ", "כן (שלום)"),
            ("(םולש) ןכ", "כן (שלום)"),
            (".(two) םולש", "שלום (two)."),
            ("3.5 םולש 24", "24 שלום 3.5"),
            ("25% םולש", "שלום 25%"),
            ("%25 ةبسن", "نسبة 25%"),
            ("2021-2020 ماع", "عام 2020-2021"),
            ("a-b.org عقوملا ةرايز", "زيارة الموقع a-b.org"),
            ("no letters 12", "no letters 12"),
        ] {
            let mut c: Vec<Letter> = drawn.chars().map(Letter::new).collect();
            reading_order(&mut c, false);
            let turn = misfits(&c) > 0;
            assert_eq!(c.iter().map(|l| if l.turned && turn { mirror(l.c) } else { l.c }).collect::<String>(), want, "{drawn}");
        }
        assert_eq!(glyph_text("لا").as_deref(), Some("ال"));
        assert!(glyph_text("fi").is_none() && glyph_text("ل").is_none());
    }
}
