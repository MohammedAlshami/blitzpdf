//! Arabic and Hebrew: PDFs hold text as it is drawn, so either whole strings
//! read backwards, or letter after letter sits to the left of the one before.
//! While a page is read only the jumps to the left are noted; if right-to-left
//! letters turn up at all, the page is put into reading order at its end.

/// The pen went back on the same line. What is drawn from one such place to
/// the next, or to the end of the line, is a piece.
pub(super) struct Back {
    /// Offset in the output, before the newline if there is one.
    pub pos: usize,
    /// Where the piece before started, and the last run in it; and where this
    /// piece ended (device space).
    pub old: [(f32, f32); 2],
    pub end: (f32, f32),
    /// Direction of the line, scaled so that lengths come out in ems.
    pub unit: (f32, f32),
}

impl super::Interp<'_, '_> {
    #[cold]
    pub(super) fn went_back(&mut self, unit: (f32, f32)) {
        self.back.push(Back { pos: self.out.len(), old: [self.trail.piece, self.trail.run], end: self.end, unit });
    }
    /// More of the piece after a jump has been drawn: note its new end.
    #[cold]
    pub(super) fn close(&mut self) {
        if let Some(b) = self.back.last_mut() {
            b.end = self.end;
        }
    }
    pub(super) fn reading_order(&mut self) {
        if !any_right(&self.out[self.page_start..]) {
            return;
        }
        self.note_end();
        if self.trail.open {
            self.close();
        }
        let page = std::str::from_utf8(&self.out[self.page_start..]);
        if let Ok(s) = page {
            let s = reorder(s, self.page_start, &self.back);
            self.out.truncate(self.page_start);
            self.out.extend_from_slice(s.as_bytes());
        }
    }
}

/// Where the piece of a line under way and the last run in it started, and
/// whether a jump to the left led to that piece.
#[derive(Clone, Copy, Default)]
pub(super) struct Trail {
    pub piece: (f32, f32),
    pub run: (f32, f32),
    pub open: bool,
}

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
        0x66b | 0x66c => Kind::Other,
        0x590..=0x8ff | 0xfb1d..=0xfdff | 0xfe70..=0xfefc | 0x10800..=0x10fff | 0x1e800..=0x1efff => Kind::Right,
        0x30..=0x39 => Kind::Digit,
        _ if c.is_alphabetic() => Kind::Left,
        _ => Kind::Other,
    }
}

fn is_right(c: char) -> bool {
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

/// End of the left-to-right run that starts at `i`: words with what is between
/// them, or a number.
fn run_end(c: &[char], i: usize) -> usize {
    let word = kind(c[i]) == Kind::Left;
    let (mut end, mut k) = (i + 1, i + 1);
    while k < c.len() {
        match kind(c[k]) {
            Kind::Right => break,
            Kind::Left | Kind::Digit => end = k + 1,
            Kind::Other if word => {}
            // Inside a number, one separator at a time.
            Kind::Other if end == k && matches!(c[k], '.' | ',' | ':' | '/' | '-' | '\u{66b}' | '\u{66c}') => {}
            Kind::Other => break,
        }
        k += 1;
    }
    end
}

/// Turns around text of right-to-left direction, except runs of the other one.
fn turn_around(c: &mut [char]) {
    let (n, mut i) = (c.len(), 0);
    let (mut inside, mut outside) = (Vec::new(), Vec::new());
    while i < n {
        if matches!(kind(c[i]), Kind::Left | Kind::Digit) {
            let e = run_end(c, i);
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
    // Brackets are stored by their look or by their sense: take what matches.
    let unmatched = |open: fn(char) -> bool, close: fn(char) -> bool| {
        let (mut depth, mut bad) = (0, 0);
        for &x in c.iter() {
            if open(x) {
                depth += 1;
            } else if close(x) {
                if depth > 0 { depth -= 1 } else { bad += 1 }
            }
        }
        bad + depth
    };
    let (open, close): (fn(char) -> bool, fn(char) -> bool) =
        (|c| matches!(c, '(' | '[' | '{' | '«'), |c| matches!(c, ')' | ']' | '}' | '»'));
    if unmatched(open, close) > unmatched(close, open) {
        outside.iter().for_each(|&i| c[i] = mirror(c[i]));
    }
}

/// Puts one piece, drawn from left to right, into reading order.
fn piece(s: &str, out: &mut String) {
    if !s.chars().any(is_right) {
        return out.push_str(s);
    }
    let mut c: Vec<char> = s.chars().collect();
    let count = |k: Kind| c.iter().filter(|&&c| kind(c) == k).count();
    if count(Kind::Right) >= count(Kind::Left) {
        turn_around(&mut c);
    } else {
        // Quotations in other text.
        let mut i = 0;
        while i < c.len() {
            let mut end = i;
            if is_right(c[i]) {
                for k in i..c.len() {
                    match kind(c[k]) {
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
    out.extend(c);
}

/// Text of a page, and its jumps, to text in reading order.
pub(super) fn reorder(s: &str, base: usize, back: &[Back]) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    let mut from = 0;
    let lines = |s: &str, out: &mut String| {
        for l in s.split_inclusive('\n') {
            let (l, nl) = l.strip_suffix('\n').map_or((l, ""), |l| (l, "\n"));
            piece(l, out);
            out.push_str(nl);
        }
    };
    for b in back {
        let p = b.pos.wrapping_sub(base);
        if p < from || !s.is_char_boundary(p) {
            continue;
        }
        let (before, after) = (&s[from..p], &s[p..]);
        lines(before, &mut out);
        from = p;
        // Do letters go on to the left here?
        let near = |c: Option<char>| c.is_some_and(is_right);
        let word = |c: &char| kind(*c) != Kind::Other;
        let next = after.strip_prefix('\n').unwrap_or(after).chars().take(64).take_while(|&c| c != '\n').find(word);
        let last = before.chars().rev().take(64).take_while(|&c| c != '\n').find(word);
        if !near(next) && !near(last) {
            continue;
        }
        // In a line that goes to the right it is the last run that this piece
        // is to the left of.
        let gap = b.old.map(|o| (o.0 - b.end.0) * b.unit.0 + (o.1 - b.end.1) * b.unit.1);
        if let Some(gap) = gap.into_iter().find(|g| (-0.5..3.0).contains(g)) {
            from += after.starts_with('\n') as usize;
            let blank = out.ends_with([' ', '\n']) || s[from..].starts_with(' ');
            if gap > 0.16 && !blank {
                out.push(' ');
            }
        }
    }
    lines(&s[from..], &mut out);
    out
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
            ("no letters 12", "no letters 12"),
        ] {
            let mut s = String::new();
            piece(drawn, &mut s);
            assert_eq!(s, want, "{drawn}");
        }
        assert_eq!(glyph_text("لا").as_deref(), Some("ال"));
        assert!(glyph_text("fi").is_none() && glyph_text("ل").is_none());
    }
}
