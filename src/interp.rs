//! Page content -> text, without a tokenizer in the usual sense.
//!
//! * Operands come *before* operators in PDF, so we leap with SIMD to the next
//!   operator that can affect text and read its operands backwards. Colours,
//!   paths and names are never even looked at.
//! * `cm` is only noted down. The matrix is worked out if text shows up before
//!   the matching `Q` throws it away, which for drawings it never does.
//! * A string is written to the output the moment it starts, betting that `Tj`
//!   follows. If something else does, the output is rolled back.

use crate::doc::Doc;
use crate::font::{Font, LONG};
use crate::lex;
use crate::simd::{self, num_back, num_fwd, FRONT};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

pub mod rtl;
pub use rtl::is_right;
mod wide;

/// Readable bytes required after the content (SIMD loads may run over).
pub const PAD: usize = 64;

type M = [f32; 6];

fn mul(a: &M, b: &M) -> M {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

#[derive(Clone, Copy)]
struct State {
    /// Valid once the `cm`s noted at pending[lo..hi] are applied.
    ctm: M,
    lo: u32,
    hi: u32,
    /// Null, or a font kept alive by `Scratch::fonts`.
    font: *const Font,
    fs: f32,
    tc: f32,
    tw: f32,
    th: f32,
    tl: f32,
    rise: f32,
}

/// The operands of the `cm` at `p`.
fn matrix_back(b: &[u8], mut p: usize) -> M {
    let mut m = [0.0; 6];
    for v in m.iter_mut().rev() {
        *v = num_back(b, &mut p);
    }
    m
}

/// Name (without slash) ending just before `i`, skipping white space.
fn name_back(b: &[u8], mut i: usize) -> &[u8] {
    while i > 0 && b[i - 1] <= 32 {
        i -= 1;
    }
    let e = i;
    while i > 0 && lex::is_reg(b[i - 1]) {
        i -= 1;
    }
    &b[i..e]
}

/// Regular characters (neither white space nor delimiter).
static REG: [bool; 256] = {
    let mut t = [true; 256];
    let not = b"\0\t\n\x0c\r ()<>[]{}/%";
    let mut i = 0;
    while i < not.len() {
        t[not[i] as usize] = false;
        i += 1;
    }
    t
};

/// The name (up to 7 bytes) that ends just before `e`, as an integer; 0 if it
/// is longer or not there. Loop-free: names are looked up for every `Tf`.
#[inline(always)]
fn short_name(b: &[u8], mut e: usize) -> u64 {
    while e > FRONT && b[e - 1] <= 32 {
        e -= 1;
    }
    let w = u64::from_le_bytes(b[e - 8..e].try_into().unwrap());
    const L: u64 = 0x7f7f_7f7f_7f7f_7f7f;
    let x = w ^ 0x2f2f_2f2f_2f2f_2f2f;
    let slash = !(((x & L) + L) | x | L); // top bit set exactly where b == '/'
    let n = slash.leading_zeros() & !7; // bits of name after the last slash
    if slash == 0 || n == 0 {
        return 0;
    }
    (w >> (64 - n)) | (n as u64) << 56
}

/// `at` is a `q` outside text. Jumps over it and any groups following it that
/// cannot produce text: whatever such a group does, its `Q` undoes. Returns
/// where to go on, and up to where the search has looked.
fn skip_groups(b: &[u8], at: usize, end: usize) -> (usize, usize) {
    let (mut i, mut depth, mut safe) = (at, 0u32, at);
    while i < end {
        // SAFETY: FRONT <= i < end and PAD bytes follow `end`.
        let (stop, q, r, c) = unsafe { simd::skim(b.as_ptr().add(i)) };
        let mut m = stop | q | r | c;
        while m != 0 {
            let bit = m & m.wrapping_neg();
            let p = i + m.trailing_zeros() as usize;
            m &= m - 1;
            if p >= end || stop & bit != 0 || depth == 0 && q & bit == 0 {
                return (safe, p);
            }
            if q & bit != 0 {
                depth += 1;
            } else if r & bit != 0 {
                depth -= 1;
                if depth == 0 {
                    safe = p + 1;
                }
            }
        }
        i += 32;
    }
    (safe, end)
}

/// `i` is just past `BI`: where the inline image ends (just past `EI`), or `end`
/// if that cannot be told yet. No `EI` before `poor` looks like the end of an
/// image; the first that might pass is taken there, without looking further.
#[inline(never)]
fn image_end(b: &[u8], mut i: usize, end: usize, last: bool, poor: &mut usize) -> usize {
    let b = &b[..end];
    let (mut bits, mut comps, mut size, mut raw) = (8, 0, [0usize; 2], true);
    let mut k = loop {
        i = lex::ws(b, i);
        if b.get(i) != Some(&b'/') {
            let id = if b[i..].starts_with(b"ID") { Some(i) } else { lex::find(b, b"ID", i) };
            break id.map_or(end, |k| k + 3);
        }
        let e = lex::token_end(b, i + 1);
        let key = &b[i + 1..e];
        let at = lex::ws(b, e);
        i = lex::skip(b, at);
        let v = &b[at.min(i)..i];
        let int = || lex::uint(v, 0).map_or(0, |x| x.0);
        match key {
            b"W" | b"Width" => size[0] = int(),
            b"H" | b"Height" => size[1] = int(),
            b"BPC" | b"BitsPerComponent" => bits = int().min(64),
            b"IM" | b"ImageMask" if v == b"true" => (bits, comps) = (1, 1),
            b"F" | b"Filter" => raw = false,
            b"CS" | b"ColorSpace" => {
                let first = if v.starts_with(b"[") { lex::array(v).next().unwrap_or(b"") } else { v };
                comps = match first {
                    b"/G" | b"/DeviceGray" | b"/CalGray" | b"/I" | b"/Indexed" => 1,
                    b"/RGB" | b"/DeviceRGB" | b"/CalRGB" | b"/Lab" => 3,
                    b"/CMYK" | b"/DeviceCMYK" => 4,
                    _ => 0,
                };
            }
            _ => {}
        }
    };
    let ends = |e: usize| b[e..].starts_with(b"EI") && b.get(e + 2).map_or(true, |&c| !lex::is_reg(c));
    // Data without a filter has a known length.
    let row = size[0].checked_mul(comps * bits).map(|n| n.div_ceil(8));
    if let Some(n) = row.and_then(|r| r.checked_mul(size[1])).filter(|&n| raw && n > 0) {
        let mut e = k.saturating_add(n);
        while e < end && lex::is_ws(b[e]) {
            e += 1;
        }
        if e.saturating_add(3) > end && !last {
            return end;
        }
        if e < end && ends(e) {
            return e + 2;
        }
    }
    let mut second = None; // the first that has white space before it
    while let Some(e) = lex::find(b, b"EI", k) {
        k = e + 1;
        if !ends(e) {
            continue;
        }
        let next = &b[e + 2..end.min(e + 12)];
        if next.len() < 10 && !last {
            return end;
        }
        // Compressed data may end without white space (`~>EI`), and may have
        // an EI inside: what follows must look like content.
        let blank = lex::is_ws(b[e - 1]);
        let text = next.iter().all(|c| matches!(c, 9 | 10 | 12 | 13 | 32..=126));
        let op = match next.iter().position(|&c| !lex::is_ws(c)) {
            Some(p) => p > 0 && matches!(next[p], b'Q' | b'q' | b'B' | b'E' | b'/' | b'0'..=b'9' | b'-' | b'.'),
            None => true,
        };
        if text && (blank || op) {
            return e + 2;
        }
        if blank && second.is_none() {
            second = Some(e + 2);
            if e < *poor {
                return e + 2;
            }
        }
    }
    *poor = end;
    second.unwrap_or(end)
}

/// One text operator in progress: write cursor and totals over its glyphs.
/// Lives in registers; `Interp::out` learns about it through `sync`.
struct Run {
    op: *mut u8,
    w: i32,
    n: i32,
    sp: i32,
}

/// A string or array outside BT..ET: where to go on, and whether that is in
/// text after all because an operator that shows text follows.
#[inline(never)]
fn stray(b: &[u8], at: usize, end: usize) -> (usize, bool) {
    let array = b[at] == b'[';
    let b = &b[..end];
    if array && !matches!(b.get(lex::ws(b, at + 1)), Some(b'(' | b'<')) {
        return (at + 1, false); // a dash pattern
    }
    let i = lex::skip(b, at).max(at + 1);
    let k = lex::ws(b, i);
    if k + 2 > end {
        return (end, false); // the operator may be in the next window
    }
    let shows = match b[k] {
        b'T' => b[k + 1] == if array { b'J' } else { b'j' },
        c => !array && (c == b'\'' || c == b'"'),
    };
    if shows { (at, true) } else { (i, false) }
}

/// Reusable per-thread buffers.
#[derive(Default)]
pub struct Scratch {
    content: Vec<Vec<u8>>,
    fonts: Vec<(u32, Arc<OnceLock<Font>>)>,
    bytes: Vec<u8>,
    /// The page before had right-to-left text.
    right: bool,
}

impl Scratch {
    /// Must be called before use with another document: fonts are known by
    /// their object number, which means nothing there.
    pub fn next_doc(&mut self) {
        self.fonts.clear();
        self.right = false;
    }
}

pub struct Interp<'d, 's> {
    doc: &'d Doc<'d>,
    out: &'s mut Vec<u8>,
    sc: &'s mut Scratch,
    st: State,
    tm: M,
    tlm: M,
    /// The pen is `adv` past `tm`, in text space. The last `tail` of it is a
    /// kern after the last glyph.
    adv: f32,
    tail: f32,
    /// Where the previous glyph run ended (device space), and its size. While
    /// `dirty`, that place is still implied by tm, adv and tail.
    end: (f32, f32),
    dirty: bool,
    /// The pen moves along y: `adv` is measured there.
    vert: bool,
    size: f32,
    moved: bool,
    page_start: usize,
    /// Device box outside which text is not seen: the page, narrowed by the
    /// forms being shown.
    clip: [f32; 4],
    /// The last run started inside `clip`.
    seen: bool,
    /// Object numbers of the forms being shown: none is shown inside itself.
    active: Vec<u32>,
    /// Resources of the page, asked for what a form's own do not have.
    page_res: &'d [u8],
    /// Stands in for fonts that are nowhere to be found.
    stand_in: *const Font,
    /// Start of the last moved run: device position, offset in `out`.
    at: (f32, f32),
    run_at: usize,
    /// Where the line had come to before the last run went back a little.
    ahead: (f32, f32),
    /// From what width on a gap parts words where all letters stand apart.
    apart: f32,
    stepped: bool,
    /// Content offsets of `cm` operators not applied yet.
    pending: Vec<u32>,
    /// Matrices of the first `mats.len()` entries of `pending`: their text
    /// has already left the window.
    mats: Vec<M>,
    /// Resource categories (fonts, XObjects) met on this page.
    found: Vec<Found<'d>>,
    /// How much text longer than five bytes per glyph this page may still
    /// print; stops one-byte codes that expand to half a kilobyte.
    long_left: usize,
    /// Open /ActualText span: output length at its start, nesting, the text.
    actual: Option<(usize, u32, String)>,
    /// Were glyphs shown since the /ActualText span began?
    showed: bool,
    /// Output length when it was last paid for, and whether the document has
    /// had its share of memory: then nothing more is read.
    kept: usize,
    full: bool,
}

/// A PDF text string: UTF-16 or UTF-8 with a mark, else (nearly) Latin-1.
fn text_string(v: &[u8]) -> String {
    let (mut raw, mut s) = (Vec::new(), String::new());
    match v.first() {
        Some(b'(') => drop(lex::unescape(v, 0, &mut raw)),
        Some(b'<') => lex::hex(&v[1..], &mut raw),
        _ => {}
    }
    match &raw[..] {
        [0xfe, 0xff, u @ ..] => crate::font::utf16(u, &mut s),
        [0xef, 0xbb, 0xbf, u @ ..] => s = String::from_utf8_lossy(u).into(),
        u => s.extend(u.iter().map(|&c| c as char)),
    }
    s.retain(|c| !c.is_control());
    s
}

/// Is `<<` at `i` followed by nothing but `/MCID n >>`? Tagged files have one
/// of these in front of every line, and nothing in them matters to us.
#[inline(always)]
fn only_mcid(b: &[u8], i: usize) -> bool {
    let i = i + 2 + (b[i + 2] == b' ') as usize;
    b[i..i + 5] == *b"/MCID" && {
        let mut k = i + 5;
        while k < i + 16 && (b[k] == b' ' || b[k].is_ascii_digit()) {
            k += 1;
        }
        b[k] == b'>'
    }
}

struct Found<'d> {
    /// Address of the resource dictionary, and the category in it.
    key: (usize, &'static [u8]),
    dict: &'d [u8],
    /// Only for long dictionaries: charts can call 20000 images by name.
    index: Option<HashMap<&'d [u8], &'d [u8]>>,
}

/// Does the array that goes on at `i` begin with a single letter and a gap? It
/// is asked for each one, and nearly all that begin with a letter have a kern
/// in the other direction there.
#[inline(always)]
fn single(b: &[u8], i: usize) -> bool {
    let Some(b) = b.get(i..i + 8) else { return false };
    let gap = |k: usize| b[k] == b'-' || b[k] == b' ' && b[k + 1] == b'-';
    b[0] == b'(' && (b[2] == b')' && gap(3) || b[1] == b'\\' && b[3] == b')' && gap(4)) || b[0] == b'<' && (b[5] == b'>' && gap(6) || b[3] == b'>' && gap(4))
}

/// Headings are set with room between all letters, each a string of its own in
/// the array: `[(A)-250(N)-250(N)-250(U)...]`. From what width on is a gap one
/// between words, in thousandths? 0 if this is no such array.
#[cold]
fn spread_by(b: &[u8], width: usize) -> f32 {
    let (mut i, mut long, mut gap) = (1, 0, 0i32);
    let (mut gaps, mut n) = ([0i32; 64], 0);
    let mut first = true;
    while i < b.len() && b[i] != b']' && n < gaps.len() {
        match b[i] {
            c @ (b'(' | b'<') => {
                let from = i + 1;
                let close = if c == b'(' { b')' } else { b'>' };
                i = from;
                while i < b.len() && b[i] != close {
                    i += 1 + (b[i] == b'\\') as usize;
                }
                let s = &b[from.min(b.len())..i.min(b.len())];
                let one = match (c, s) {
                    (b'<', _) => s.len() <= 2 * width,
                    (_, [b'\\', ..]) => s.len() <= 4,
                    // Leaders and columns of digits are what they look like.
                    (_, [x]) => !x.is_ascii_graphic() || x.is_ascii_alphabetic(),
                    _ => s.len() <= width,
                };
                long += !one as usize;
                // Most arrays that begin with a letter are plain text: "(T)80(he)".
                if long > 0 && n < 4 {
                    return 0.0;
                }
                if !std::mem::take(&mut first) {
                    gaps[n] = gap;
                    n += 1;
                }
                gap = 0;
                i += 1;
            }
            b'0'..=b'9' | b'-' | b'.' => {
                let minus = b[i] == b'-';
                i += minus as usize;
                let mut v = 0i32;
                while let Some(d) = b.get(i).filter(|d| d.is_ascii_digit()) {
                    v = (v * 10 + (d - b'0') as i32).min(100_000);
                    i += 1;
                }
                if b.get(i) == Some(&b'.') {
                    i += 1;
                    while b.get(i).is_some_and(|d| d.is_ascii_digit()) {
                        i += 1;
                    }
                }
                gap = (gap + if minus { v } else { -v }).clamp(-1_000_000, 1_000_000);
            }
            _ => i += 1,
        }
    }
    if n < 4 || long * 5 > n {
        return 0.0;
    }
    let k = n / 3;
    gaps[..n].sort_unstable();
    if (70..600).contains(&gaps[k]) { gaps[k] as f32 + 146.0 } else { 0.0 }
}

/// Does the TJ array `b` take a wide character spacing `tc` back with a kern
/// after most letters? Some typesetters do, and then a word ends where that
/// kern is missing. (Without such kerns it is just a letterspaced heading.)
#[cold]
fn cancelled(b: &[u8], tc: f32) -> bool {
    let (mut i, mut back, mut all) = (1, 0, 0);
    while all < 40 {
        i = lex::ws(b, i);
        match b.get(i) {
            None | Some(b']') => break,
            Some(b'(' | b'<') => i = lex::skip(b, i).max(i + 1),
            Some(b'0'..=b'9' | b'-' | b'+' | b'.') => {
                let e = lex::token_end(b, i).max(i + 1);
                all += 1;
                back += lex::num(&b[i..e]).is_some_and(|k| k > 0.5 * tc) as i32;
                i = e;
            }
            _ => i += 1,
        }
    }
    2 * back > all
}

/// Interpreter position within one content stream, kept between windows.
struct Cur<'d> {
    res: &'d [u8],
    depth: usize,
    i: usize,
    in_text: bool,
    stack: Vec<State>,
    /// Direct-mapped cache of loaded fonts, keyed by the bytes of the name.
    quick: [(u64, *const Font); 32],
}

impl<'d> Cur<'d> {
    fn new(res: &'d [u8], depth: usize) -> Self {
        Cur { res, depth, i: FRONT, in_text: false, stack: Vec::new(), quick: [(0, std::ptr::null()); 32] }
    }
}

/// History DEFLATE matches may reach back to.
const HIST: usize = 32768;
/// A window that has grown to this size is cut, whatever is in it.
const HUGE: usize = 1 << 26;
/// Tokens kept before the cursor: no operator reads more than 6 back.
const BACK: usize = 8;

/// Start of the `BACK`-th token before `i`, however far away that is.
fn tokens_back(b: &[u8], mut i: usize) -> usize {
    for _ in 0..BACK {
        while i > FRONT && b[i - 1] <= 32 {
            i -= 1;
        }
        while i > FRONT && b[i - 1] > 32 {
            i -= 1;
        }
    }
    i
}

/// Is there something, but nothing that takes room?
pub(crate) fn no_width(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}'))
}

impl<'d, 's> Interp<'d, 's> {
    /// Appends the text of page `p` to `out`.
    ///
    /// A page with right-to-left text is read again by the layout reader, and
    /// its lines are put together from the places of the characters.
    pub fn page(doc: &'d Doc<'d>, p: &crate::doc::Page<'d>, out: &mut Vec<u8>, sc: &mut Scratch) {
        let start = out.len();
        // After such a page the next is likely to be one too.
        let mut tried = None;
        if sc.right {
            tried = rtl::page(doc, p);
        }
        if tried.is_none() {
            Interp::read(doc, p, out, sc);
            if !rtl::any_right(&out[start..]) {
                sc.right = false;
                return;
            }
            if !sc.right {
                sc.right = true;
                tried = rtl::page(doc, p);
            }
        }
        if let Some(text) = tried {
            out.truncate(start);
            if doc.hold(text.len()) {
                out.extend_from_slice(text.as_bytes());
            }
        }
    }

    fn read(doc: &'d Doc<'d>, p: &crate::doc::Page<'d>, out: &'s mut Vec<u8>, sc: &'s mut Scratch) {
        let mut buf = sc.content.pop().unwrap_or_default();
        buf.clear();
        buf.resize(FRONT, b' ');
        let start = out.len();
        let mut it = Interp {
            doc,
            page_start: start,
            active: Vec::new(),
            page_res: p.resources,
            stand_in: std::ptr::null(),
            at: (f32::MAX, 0.0),
            run_at: start,
            ahead: (0.0, 0.0),
            stepped: false,
            apart: 0.0,
            out,
            sc,
            st: State {
                ctm: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                lo: 0,
                hi: 0,
                font: std::ptr::null(),
                fs: 1.0,
                tc: 0.0,
                tw: 0.0,
                th: 1.0,
                tl: 0.0,
                rise: 0.0,
            },
            tm: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            tlm: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            adv: 0.0,
            tail: 0.0,
            end: (0.0, 0.0),
            dirty: false,
            vert: false,
            size: 0.0,
            moved: true,
            clip: [f32::MIN, f32::MIN, f32::MAX, f32::MAX],
            seen: true,
            pending: Vec::new(),
            mats: Vec::new(),
            found: Vec::new(),
            long_left: 1 << 24,
            actual: None,
            showed: false,
            kept: start,
            full: !doc.hold(0),
        };
        let mut cur = Cur::new(p.resources, 0);
        it.clip_to_page(p.dict);
        if let Some(c) = lex::get(p.dict, b"Contents") {
            crate::span!(4);
            let mut add = |c: &[u8]| {
                if let Some((n, _)) = lex::reference(c, 0) {
                    doc.stream_to(n, &mut buf, usize::MAX, Some(&mut |b, base| it.slide(&mut cur, b, base)));
                    buf.push(b' ');
                }
            };
            let direct = doc.resolve(c);
            if direct.starts_with(b"[") {
                lex::array(direct).for_each(&mut add);
            } else {
                add(c);
            }
        }
        {
            crate::span!(5);
            it.run(&mut buf, &mut cur, true);
        }
        it.sc.content.push(buf);
        it.keep();
    }

    /// Pays for the memory of the text written since it was last called.
    fn keep(&mut self) {
        let n = self.out.len().saturating_sub(self.kept);
        self.kept = self.out.len();
        self.full |= !self.doc.hold(n);
    }

    /// The entry `name` of a resource category such as /Font.
    fn find(&mut self, res: &'d [u8], kind: &'static [u8], name: &[u8]) -> Option<&'d [u8]> {
        let key = (res.as_ptr() as usize, kind);
        let k = match self.found.iter().position(|f| f.key == key) {
            Some(k) => k,
            None => {
                let (dict, walked) = lex::look_up(res, kind);
                let dict = dict.map_or(&b""[..], |d| self.doc.resolve(d));
                let dict = &dict[..lex::skip(dict, 0)];
                if !self.doc.spend(64 + walked + 8 * dict.len()) {
                    return None;
                }
                let index = (dict.len() > 2048).then(|| {
                    let mut m = HashMap::new();
                    for (k, v) in lex::dict(dict) {
                        m.entry(k).or_insert(v); // as with `lex::get`, the first counts
                    }
                    m
                });
                if self.found.len() == 16 {
                    self.found.clear();
                }
                self.found.push(Found { key, dict, index });
                self.found.len() - 1
            }
        };
        match &self.found[k].index {
            Some(m) => m.get(name).copied(),
            None => lex::get(self.found[k].dict, name),
        }
    }

    /// What a plain look-up did not find: the name is spelled with `#xx`
    /// somewhere, or a form relies on the resources of its page.
    #[cold]
    #[inline(never)]
    fn find_hard(&mut self, res: &'d [u8], kind: &'static [u8], name: &[u8]) -> Option<&'d [u8]> {
        for res in [res, self.page_res] {
            if let Some(v) = self.find(res, kind, name) {
                return Some(v);
            }
            let key = (res.as_ptr() as usize, kind);
            let Some(dict) = self.found.iter().find(|f| f.key == key).map(|f| f.dict) else { continue };
            if !self.doc.spend(dict.len()) {
                return None;
            }
            if name.contains(&b'#') || dict.contains(&b'#') {
                if let Some((_, v)) = lex::dict(dict).find(|(k, _)| lex::same_name(k, name)) {
                    return Some(v);
                }
            }
        }
        None
    }

    /// A font under a name that `find` does not know. Every viewer shows the
    /// text all the same, in Helvetica if need be.
    #[cold]
    #[inline(never)]
    fn other_font(&mut self, res: &'d [u8], name: &[u8]) -> *const Font {
        if let Some(f) = self.find_hard(res, b"Font", name) {
            return self.load_font(f);
        }
        if self.stand_in.is_null() {
            self.stand_in = self.load_font(b"<</Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>");
        }
        self.stand_in
    }

    /// `f` is the value of an entry in a /Font resource dictionary.
    fn load_font(&mut self, f: &'d [u8]) -> *const Font {
        let num = lex::reference(f, 0).map_or(0, |r| r.0);
        let hit = self.sc.fonts.iter().position(|x| x.0 == num && num != 0);
        // Even a font that is not read takes a few kilobytes.
        if !self.doc.spend(hit.map_or(self.sc.fonts.len(), |k| k / 64 * 64)) {
            return std::ptr::null();
        }
        let k = hit.unwrap_or_else(|| {
            let cell = if num != 0 {
                self.doc.font(num)
            } else {
                // Font dictionary written inline: rare, so not shared.
                Arc::new(OnceLock::from(Font::load(self.doc, f)))
            };
            self.sc.fonts.push((num, cell));
            self.sc.fonts.len() - 1
        });
        self.sc.fonts[k].1.get().map_or(std::ptr::null(), |f| f as *const Font)
    }

    /// Room for everything the content from `i` on can produce: a source byte
    /// yields at most 5 bytes of text plus a separator, and copies may run 32
    /// bytes over. `Font::long` texts re-establish this themselves.
    fn make_room(&mut self, left: usize) {
        self.out.reserve(left * 6 + 128);
    }

    /// Applies the noted `cm`s of the current state.
    #[inline(always)]
    fn settle(&mut self, b: &[u8]) {
        if self.st.lo != self.st.hi {
            self.settle_slow(b);
        }
    }
    #[inline(never)]
    fn settle_slow(&mut self, b: &[u8]) {
        self.note_end();
        // Kept once read: a `Q` may bring the same ones back any number of
        // times, and a number may be as long as the window.
        for k in self.mats.len()..self.st.hi as usize {
            self.mats.push(matrix_back(b, self.pending[k] as usize));
        }
        for m in &self.mats[self.st.lo as usize..self.st.hi as usize] {
            self.st.ctm = mul(m, &self.st.ctm);
        }
        self.st.lo = self.st.hi;
    }

    /// The window is full: interpret what is there, keep the undecided tail
    /// and the history the decoder needs, drop the rest.
    fn slide(&mut self, cur: &mut Cur<'d>, buf: &mut Vec<u8>, base: usize) -> Option<usize> {
        self.run(buf, cur, false);
        self.keep();
        let end = buf.len();
        let mut from = end.saturating_sub(HIST).min(tokens_back(buf, cur.i));
        if end > HUGE {
            // No honest token is that long (or that far from its operator).
            from = end - HIST;
            cur.i = cur.i.max(from);
        }
        // Worth it only if much goes; else a huge token is under way: grow.
        if from < FRONT + end / 4 {
            return None;
        }
        for k in self.mats.len()..self.pending.len() {
            self.mats.push(matrix_back(buf, self.pending[k] as usize));
        }
        self.doc.spend(from - FRONT);
        buf.copy_within(from..end, FRONT);
        buf.truncate(FRONT + end - from);
        cur.i -= from - FRONT;
        Some(FRONT + base.saturating_sub(from))
    }

    /// Interprets `buf` from `cur` on. Unless this is the `last` window, stops
    /// before the first token that could run past its end.
    fn run(&mut self, buf: &mut Vec<u8>, cur: &mut Cur<'d>, last: bool) {
        let end = buf.len();
        buf.resize(end + PAD, 0);
        if last {
            self.scan::<true>(buf, end, cur);
        } else {
            self.scan::<false>(buf, end, cur);
        }
        buf.truncate(end);
    }

    fn scan<const LAST: bool>(&mut self, b: &[u8], end: usize, cur: &mut Cur<'d>) {
        if end > u32::MAX as usize || self.full {
            cur.i = end;
            return;
        }
        let (res, depth) = (cur.res, cur.depth);
        let mut stack = std::mem::take(&mut cur.stack);
        let quick = &mut cur.quick;
        let mut no_skip = 0; // `q` before this offset is known to hold text
        let mut no_dict = 0; // `<<` before this offset is known to be unclosed
        let mut no_end = 0; // `EI` before this offset is known to be a poor one
        let (mut in_text, mut i) = (cur.in_text, cur.i);
        self.make_room(end - i.min(end));
        // Whatever ends at or after `safe` might continue in the next window.
        let safe = if LAST { usize::MAX } else { end.saturating_sub(8) };
        while i < end {
            // SAFETY: FRONT <= i < end, and PAD bytes follow `end`.
            let m = unsafe { simd::hits(b.as_ptr().add(i)) };
            if m == 0 {
                i += 32;
                continue;
            }
            i += m.trailing_zeros() as usize;
            if i >= end {
                break;
            }
            let c = b[i];
            if !LAST && i >= safe {
                break;
            }
            if !(c.is_ascii_alphabetic() || c == b'\'' || c == b'"') {
                let from = i;
                let undo = if LAST { None } else { Some((self.checkpoint(), self.st, self.tm, self.tlm)) };
                match c {
                    b'<' if b[i + 1] == b'<' => {
                        if only_mcid(b, i) || i < no_dict {
                            i += 2; // keep scanning inside
                        } else {
                            i = self.dict(b, i, end, if LAST { None } else { Some(safe) }, &mut no_dict);
                        }
                    }
                    b'(' | b'<' if in_text => {
                        i = self.bet_string(b, i, end);
                    }
                    b'[' if in_text => i = if single(b, i + 1) { self.bet_letters(b, i, end) } else { self.bet_array(b, i, end) },
                    b'(' | b'<' => (i, in_text) = stray(b, i, end),
                    // Dash patterns are common in drawings, and no text.
                    b'[' if !matches!(b[i + 1], b'0'..=b'9' | b']') => (i, in_text) = stray(b, i, end),
                    b'%' => {
                        while i < end && b[i] != 10 && b[i] != 13 {
                            i += 1;
                        }
                    }
                    _ => i += 1,
                }
                if !LAST && i >= safe {
                    if let Some((u, st, tm, tlm)) = undo {
                        self.rollback(u);
                        (self.st, self.tm, self.tlm) = (st, tm, tlm);
                    }
                    i = from;
                    break;
                }
                continue;
            }
            let at = i;
            let mut op = c as u32;
            i += 1;
            if REG[b[i] as usize] {
                op = op << 8 | b[i] as u32;
                i += 1;
                if REG[b[i] as usize] {
                    while REG[b[i] as usize] {
                        i += 1;
                    }
                    if self.actual.is_none() && b[at..i] == *b"BDC" {
                        if !LAST && i >= safe {
                            i = at;
                            break;
                        }
                        self.named_properties(res, b, at);
                    } else if self.actual.is_some() {
                        if !LAST && i >= safe {
                            i = at;
                            break;
                        }
                        self.marked(&b[at..i]);
                        self.make_room(end - i.min(end));
                    }
                    continue; // no other operator we need has three letters
                }
            }
            if !LAST && i >= safe {
                i = at;
                break;
            }
            const fn o(s: &[u8]) -> u32 {
                if s.len() == 1 { s[0] as u32 } else { (s[0] as u32) << 8 | s[1] as u32 }
            }
            const Q: u32 = o(b"q");
            const QQ: u32 = o(b"Q");
            const CM: u32 = o(b"cm");
            const TD: u32 = o(b"Td");
            const TDD: u32 = o(b"TD");
            const TM: u32 = o(b"Tm");
            const TF: u32 = o(b"Tf");
            const TC: u32 = o(b"Tc");
            const TW: u32 = o(b"Tw");
            const TZ: u32 = o(b"Tz");
            const TL: u32 = o(b"TL");
            const TS: u32 = o(b"Ts");
            const TSTAR: u32 = o(b"T*");
            const BT: u32 = o(b"BT");
            const ET: u32 = o(b"ET");
            const DO: u32 = o(b"Do");
            const BI: u32 = o(b"BI");
            let mut p = at;
            match op {
                Q => {
                    if !in_text && at >= no_skip {
                        let (to, seen) = skip_groups(b, at, end.min(safe));
                        no_skip = seen;
                        if to > at {
                            i = to;
                            continue;
                        }
                    }
                    if self.st.hi - self.st.lo > 16 {
                        self.settle(b); // else every Q brings them all back
                    }
                    if stack.len() < 4096 {
                        stack.push(self.st);
                    }
                }
                QQ => {
                    if let Some(s) = stack.pop() {
                        self.note_end();
                        self.st = s;
                    }
                }
                CM => {
                    if self.st.hi - self.st.lo >= 64 {
                        // Applied, they need not be remembered.
                        self.settle(b);
                        self.st.hi = stack.last().map_or(0, |s| s.hi);
                        self.st.lo = self.st.hi;
                    }
                    self.pending.truncate(self.st.hi as usize);
                    self.mats.truncate(self.st.hi as usize);
                    self.pending.push(at as u32);
                    self.st.hi += 1;
                }
                TD | TDD => {
                    let y = num_back(b, &mut p);
                    let x = num_back(b, &mut p);
                    if op == TDD {
                        self.st.tl = -y;
                    }
                    self.next_line(x, y);
                }
                TSTAR => self.next_line(0.0, -self.st.tl),
                TM => {
                    let mut m = [0.0; 6];
                    for v in m.iter_mut().rev() {
                        *v = num_back(b, &mut p);
                    }
                    self.place(m);
                }
                TF => {
                    self.st.fs = num_back(b, &mut p);
                    let q = short_name(b, p);
                    let slot = &mut quick[(q.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 59) as usize];
                    if q != 0 && slot.0 == q {
                        self.st.font = slot.1;
                        continue;
                    }
                    let n = name_back(b, p);
                    self.st.font = match self.find(res, b"Font", n) {
                        Some(f) => self.load_font(f),
                        None => self.other_font(res, n),
                    };
                    *slot = (q, self.st.font);
                }
                TC => self.st.tc = num_back(b, &mut p),
                TW => self.st.tw = num_back(b, &mut p),
                TZ => self.st.th = num_back(b, &mut p) * 0.01,
                TL => self.st.tl = num_back(b, &mut p),
                TS => self.st.rise = num_back(b, &mut p),
                BT => {
                    in_text = true;
                    self.place([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
                }
                ET => in_text = false,
                DO if depth < 12 => {
                    self.settle(b);
                    self.form(res, name_back(b, at), depth);
                    self.make_room(end - i);
                }
                BI => {
                    // Inline image: binary data up to a free-standing EI.
                    i = image_end(b, i, end, LAST, &mut no_end);
                    if !LAST && i >= safe {
                        i = at;
                        break;
                    }
                }
                _ => {}
            }
        }
        // Blank stretches are crossed in steps of 32, perhaps past the end.
        (cur.stack, cur.in_text, cur.i) = (stack, in_text, i.min(safe));
    }

    /// A dictionary at `i` in the content: returns the index past it, and past
    /// its `BDC` if there is one. What reaches `safe` must be seen again with
    /// more data, so nothing may be changed then.
    #[inline(never)]
    fn dict(&mut self, b: &[u8], i: usize, end: usize, safe: Option<usize>, no_dict: &mut usize) -> usize {
        let lim = end.min(i + (1 << 16));
        let e = lex::skip(&b[..lim], i);
        if e >= lim {
            if safe.is_some() && lim == end {
                return end;
            }
            *no_dict = lim;
            return i + 2;
        }
        let k = lex::ws(&b[..end], e);
        if safe.is_some_and(|s| k + 3 >= s) {
            return end;
        }
        if !b[k..].starts_with(b"BDC") {
            return e;
        }
        match &mut self.actual {
            Some(a) => a.1 += 1,
            None => {
                if let Some(v) = lex::get(&b[i..e], b"ActualText") {
                    self.actual = Some((self.out.len(), 0, text_string(v)));
                    self.showed = false;
                }
            }
        }
        k + 3
    }

    /// `/Tag /Name BDC`, with the `BDC` at `at`: opens a span if the named
    /// properties have an /ActualText.
    #[cold]
    fn named_properties(&mut self, res: &'d [u8], b: &[u8], at: usize) {
        let mut e = at;
        while e > 0 && lex::is_ws(b[e - 1]) {
            e -= 1;
        }
        let mut s = e;
        while s > 0 && e - s < 128 && lex::is_reg(b[s - 1]) {
            s -= 1;
        }
        if s == 0 || s == e || b[s - 1] != b'/' {
            return;
        }
        let name = &b[s..e];
        let Some(v) = self.find(res, b"Properties", name).or_else(|| self.find_hard(res, b"Properties", name)) else { return };
        let d = match lex::reference(v, 0) {
            Some((n, _)) => self.doc.obj(n),
            None => v,
        };
        // Looking through it is work, and a file can ask for it again and again.
        let d = &d[..lex::skip(d, 0)];
        if !self.doc.spend(d.len()) {
            return;
        }
        if let Some(v) = lex::get(d, b"ActualText") {
            self.actual = Some((self.out.len(), 0, text_string(v)));
            self.showed = false;
        }
    }

    /// Marked-content operators inside an /ActualText span.
    #[cold]
    fn marked(&mut self, op: &[u8]) {
        let Some(a) = &mut self.actual else { return };
        match op {
            b"BDC" | b"BMC" => a.1 += 1,
            b"EMC" if a.1 > 0 => a.1 -= 1,
            b"EMC" => self.end_actual(),
            _ => {}
        }
    }

    /// Puts the /ActualText in place of the glyphs shown since `BDC`.
    fn end_actual(&mut self) {
        let Some((from, _, text)) = self.actual.take() else { return };
        let from = from.min(self.out.len());
        let seg = &self.out[from..];
        let shown = |b: &&u8| !matches!(**b, b' ' | b'\n');
        // A blank glyph that stands for a soft hyphen, or for a place where a
        // web address may be broken, is no blank.
        if no_width(&text) && seg.iter().all(|b| !shown(&b)) {
            let mut at = from;
            for i in from..self.out.len() {
                if self.out[i] != b' ' {
                    self.out[at] = self.out[i];
                    at += 1;
                }
            }
            return self.out.truncate(at);
        }
        // Nothing visible (or nothing to say): what is there is good enough.
        let lead = match seg.iter().position(|b| shown(&b)) {
            Some(k) => k,
            // Glyphs the font gives no meaning to still are what the text says.
            None if self.showed && self.seen && !text.trim().is_empty() => seg.len(),
            None => return,
        };
        if text.is_empty() || seg.iter().filter(shown).eq(text.as_bytes().iter().filter(shown)) {
            return;
        }
        self.out.truncate(from + lead);
        self.out.extend_from_slice(text.as_bytes());
    }

    fn form(&mut self, res: &'d [u8], name: &[u8], depth: usize) {
        self.note_end();
        let doc = self.doc;
        let Some(x) = self.find(res, b"XObject", name).or_else(|| self.find_hard(res, b"XObject", name)) else { return };
        let Some((n, _)) = lex::reference(x, 0) else { return };
        if self.active.contains(&n) {
            return;
        }
        // A page can call for one picture a million times, and it may take a
        // walk over megabytes to see that it is none of our business.
        if !doc.spend(64) {
            return;
        }
        let d = doc.obj(n);
        let (kind, walked) = lex::look_up(d, b"Subtype");
        doc.spend(walked);
        if kind.and_then(lex::name) != Some(b"Form") {
            return;
        }
        let mut buf = self.sc.content.pop().unwrap_or_default();
        buf.clear();
        buf.resize(FRONT, b' ');
        let (st, tm, tlm, adv, vert) = (self.st, self.tm, self.tlm, self.adv, self.vert);
        let pending = std::mem::take(&mut self.pending);
        let mats = std::mem::take(&mut self.mats);
        let actual = self.actual.take();
        (self.st.lo, self.st.hi) = (0, 0);
        if let Some(m) = doc.get(d, b"Matrix") {
            let v: Vec<f32> = lex::array(m).filter_map(lex::num).collect();
            if let Ok(m) = <M>::try_from(v) {
                self.st.ctm = mul(&m, &self.st.ctm);
            }
        }
        let clip = self.clip;
        if let Some(b) = doc.get(d, b"BBox") {
            self.clip_to(b);
        }
        let mut cur = Cur::new(doc.get(d, b"Resources").unwrap_or(res), depth + 1);
        self.active.push(n);
        doc.stream_to(n, &mut buf, usize::MAX, Some(&mut |b, base| self.slide(&mut cur, b, base)));
        self.run(&mut buf, &mut cur, true);
        self.active.pop();
        self.note_end();
        (self.st, self.tm, self.tlm, self.adv, self.vert) = (st, tm, tlm, adv, vert);
        self.pending = pending;
        self.mats = mats;
        self.actual = actual;
        self.clip = clip;
        self.moved = true;
        self.sc.content.push(buf);
    }

    /// Text beyond the page's edges is not seen.
    fn clip_to_page(&mut self, page: &[u8]) {
        let doc = self.doc;
        let boxed = |k: &[u8]| crate::layout::inherited(doc, page, k).and_then(|v| crate::layout::rect(doc, v));
        let Some(media) = boxed(b"MediaBox") else { return };
        self.narrow(media);
        if let Some(crop) = boxed(b"CropBox") {
            self.narrow(crop);
        }
    }

    /// Narrows the clip to the box `b` of a form, as it lies on the page.
    fn clip_to(&mut self, b: &[u8]) {
        let Some([x0, y0, x1, y1]) = crate::layout::rect(self.doc, self.doc.resolve(b)) else { return };
        let c = &self.st.ctm;
        let mut new = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for (x, y) in [(x0, y0), (x0, y1), (x1, y0), (x1, y1)] {
            let (x, y) = (x * c[0] + y * c[2] + c[4], x * c[1] + y * c[3] + c[5]);
            new = [new[0].min(x), new[1].min(y), new[2].max(x), new[3].max(y)];
        }
        self.narrow(new);
    }

    fn narrow(&mut self, b: [f32; 4]) {
        // A flat box is a mistake of the writer, not a wish to see nothing.
        if b[2] - b[0] > 1.0 && b[3] - b[1] > 1.0 {
            let o = self.clip;
            self.clip = [b[0].max(o[0]), b[1].max(o[1]), b[2].min(o[2]), b[3].min(o[3])];
        }
    }

    /// Is this place inside the clip? Asked where a run starts, since that is
    /// known anyway; only runs that start outside need a closer look (`unsee`).
    #[inline(always)]
    fn inside(&self, (x, y): (f32, f32)) -> bool {
        let c = &self.clip;
        (x >= c[0]) & (x <= c[2]) & (y >= c[1]) & (y <= c[3])
    }

    /// Takes back the run just shown, from `adv` on, if it lies wholly outside
    /// the clip. The pen stays where it went.
    #[cold]
    fn unsee(&mut self, adv: f32, u: Undo) -> bool {
        let c = self.clip;
        let ((x0, y0), (x1, y1), m) = (self.device(adv), self.device(self.adv), self.size);
        if x0.max(x1) + m >= c[0] && x0.min(x1) - m <= c[2] && y0.max(y1) + m >= c[1] && y0.min(y1) - m <= c[3] {
            return false;
        }
        let pen = (self.adv, self.tail);
        self.rollback(u);
        self.note_end(); // where the text that is seen ends
        (self.adv, self.tail) = pen;
        self.moved = true;
        true
    }

    #[inline(always)]
    fn next_line(&mut self, x: f32, y: f32) {
        let mut t = self.tlm;
        t[4] += x * t[0] + y * t[2];
        t[5] += x * t[1] + y * t[3];
        self.place(t);
    }

    /// Starts a new line (or a new matrix) at `m`.
    #[inline(always)]
    fn place(&mut self, m: M) {
        self.note_end();
        self.tm = m;
        self.tlm = m;
        self.adv = 0.0;
        self.moved = true;
    }

    /// Device position `a` along the text line.
    #[inline(always)]
    fn device(&self, a: f32) -> (f32, f32) {
        let (t, c) = (&self.tm, &self.st.ctm);
        let (x, y) = if self.vert { (t[4] + a * t[2], t[5] + a * t[3]) } else { (t[4] + a * t[0], t[5] + a * t[1]) };
        (x * c[0] + y * c[2] + c[4], x * c[1] + y * c[3] + c[5])
    }

    /// Pins down where the last run ended; needed before anything it is
    /// implied by changes.
    #[inline(always)]
    fn note_end(&mut self) {
        if self.dirty {
            self.dirty = false;
            self.end = self.device(self.adv - self.tail);
        }
    }

    #[inline(always)]
    fn begin(&mut self) -> Run {
        let len = self.out.len();
        // SAFETY: one past the initialised part is in bounds of the allocation.
        Run { op: unsafe { self.out.as_mut_ptr().add(len) }, w: 0, n: 0, sp: 0 }
    }
    #[inline(always)]
    fn sync(&mut self, r: &Run) {
        let len = r.op as usize - self.out.as_ptr() as usize;
        debug_assert!(len <= self.out.capacity());
        // SAFETY: `op` came from this buffer and only moves over written bytes.
        unsafe { self.out.set_len(len) };
    }

    /// How far a run starts from the furthest point the line had come to, if it
    /// goes back a little or the one before did: `along` is from the end of that.
    #[cold]
    #[inline(never)]
    fn furthest(&mut self, (x, y): (f32, f32), (ux, uy): (f32, f32), len: f32, r: f32, along: f32) -> f32 {
        let p = self.ahead;
        let far = match self.stepped {
            true => ((x - p.0) * ux + (y - p.1) * uy) / len * 1f32.copysign(self.st.fs * self.st.th),
            false => f32::MAX,
        };
        // Another line: that point is of no use here.
        let far = if far < -4.0 * r { f32::MAX } else { far };
        self.stepped = along.min(far) < -0.02 * r;
        if self.stepped && far >= along {
            self.ahead = self.end;
        }
        along.min(far)
    }

    /// Compares where this run starts with where the last one ended. Returns
    /// where the last run is in `out` if this one is printed on top of it.
    #[inline(always)]
    fn separate(&mut self) -> Option<usize> {
        self.moved = false;
        let (t, c) = (&self.tm, &self.st.ctm);
        // The direction of reading: vertical lines go down.
        let (tx, ty) = if self.vert { (-t[2], -t[3]) } else { (t[0], t[1]) };
        let (ux, uy) = (tx * c[0] + ty * c[2], tx * c[1] + ty * c[3]);
        let len = (ux * ux + uy * uy).sqrt().max(1e-9);
        let size = len * self.st.fs.abs();
        let r = size.max(self.size);
        self.size = size;
        let (x, y) = self.device(self.adv);
        self.seen = self.inside((x, y));
        let over = (x - self.at.0).abs() + (y - self.at.1).abs() < 0.1 * r;
        let last_run = over.then_some(self.run_at);
        if !over {
            self.at = (x, y);
        }
        if self.out.len() == self.page_start {
            self.run_at = self.page_start;
            return None;
        }
        let (dx, dy) = (x - self.end.0, y - self.end.1);
        let mut along = (dx * ux + dy * uy) / len * 1f32.copysign(self.st.fs * self.st.th);
        let across = (dy * ux - dx * uy).abs() / len;
        let last = self.out[self.out.len() - 1];
        if across > 0.6 * r || along < -r {
            self.stepped = false;
            if last != b'\n' {
                self.out.push(b'\n');
            }
        } else {
            if along < -0.02 * r || self.stepped {
                along = self.furthest((x, y), (ux, uy), len, r, along);
            }
            if along > 0.14 * r && last != b' ' && last != b'\n' {
                self.out.push(b' ');
            }
        }
        if !over {
            self.run_at = self.out.len();
        }
        last_run
    }

    /// Shadows and fake bold print a string twice, a hair apart: `out[mark..]`
    /// goes if it repeats the run at `last`.
    #[cold]
    fn drop_copy(&mut self, last: usize, mark: usize) {
        let ink = |b: &u8| !matches!(b, b' ' | b'\n');
        if let Some((old, new)) = self.out.get(last..).and_then(|s| s.split_at_checked(mark.checked_sub(last)?)) {
            let skip = new.iter().position(ink).unwrap_or(0);
            if !old.is_empty() && old == &new[skip..] {
                self.out.truncate(mark);
            }
        }
    }

    /// Writes the glyphs of the string at `i`, returns the index past it.
    #[inline(always)]
    fn glyphs(&mut self, f: &Font, b: &[u8], i: usize, end: usize, r: &mut Run) -> usize {
        if f.wide || f.codes.is_some() || b[i] == b'<' {
            return self.glyphs_wide(f, b, i, end, r);
        }
        self.glyphs_simple(f, b, i, end, r)
    }

    /// `(...)` of a simple font, whose bytes are their own ASCII more often
    /// than not.
    #[inline(always)]
    fn glyphs_simple(&mut self, f: &Font, b: &[u8], mut i: usize, end: usize, r: &mut Run) -> usize {
        i += 1;
        let mut depth = 0;
        while i < end {
            // SAFETY: `make_room` left space for 6 bytes per remaining source
            // byte plus 128, so the 32-byte copy fits; `b` has PAD bytes
            // after `end`. Only bytes in the class count as written, and
            // those are ASCII.
            unsafe {
                debug_assert!(self.room(r) >= (end - i) * 6 + 32);
                let src = b.as_ptr().add(i);
                let (k, sp) = simd::copy_class(src, r.op, &f.plain);
                r.op = r.op.add(k);
                r.w = r.w.wrapping_add(simd::width_sum(src, k, &f.w));
                r.n += k as i32;
                r.sp += sp;
                i += k;
                if k == 32 {
                    continue;
                }
            }
            let mut c = b[i];
            i += 1;
            match c {
                b')' if depth == 0 => return i,
                b')' => depth -= 1,
                b'(' => depth += 1,
                b'\\' => {
                    let (v, j) = lex::escape(&b[..end], i);
                    i = j;
                    match v {
                        Some(v) => c = v,
                        None => continue,
                    }
                }
                _ => {}
            }
            self.emit(f, f.one[c as usize], end - i.min(end), r);
            r.sp += (c == 32) as i32;
        }
        end
    }

    /// `glyphs` for text where the character spacing is as wide as a blank
    /// (see `cancelled`): glyphs with no kern between them are words apart.
    #[cold]
    fn glyphs_loose(&mut self, f: &Font, b: &[u8], i: usize, end: usize, r: &mut Run) -> usize {
        self.sync(r);
        let (from, n) = (self.out.len(), r.n);
        let i = self.glyphs(f, b, i, end, r);
        self.sync(r);
        let text = String::from_utf8_lossy(&self.out[from..]).into_owned();
        // Not if a glyph stands for several characters: which is which?
        if r.n - n > 1 && text.chars().count() == (r.n - n) as usize {
            self.out.truncate(from);
            let mut last = ' ';
            for c in text.chars() {
                if last != ' ' && c != ' ' {
                    self.out.push(b' ');
                }
                self.out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
                last = c;
            }
        }
        self.make_room(end - i.min(end));
        r.op = self.begin().op;
        i
    }

    fn room(&self, r: &Run) -> usize {
        self.out.as_ptr() as usize + self.out.capacity() - r.op as usize
    }

    /// Appends one packed glyph.
    #[inline(always)]
    fn emit(&mut self, f: &Font, e: u64, left: usize, r: &mut Run) {
        let l = (e >> 40 & 255) as usize;
        r.w = r.w.wrapping_add((e as i64 >> 48) as i32);
        r.n += 1;
        if l == LONG as usize {
            self.emit_long(f, e, left, r);
        } else {
            debug_assert!(self.room(r) >= 8 && l <= 5);
            // SAFETY: `make_room` keeps at least 128 spare bytes; `l <= 5`.
            unsafe {
                (r.op as *mut u64).write_unaligned(e.to_le());
                r.op = r.op.add(l);
            }
        }
    }
    #[cold]
    fn emit_long(&mut self, f: &Font, e: u64, left: usize, r: &mut Run) {
        self.sync(r);
        let at = self.out.len();
        f.text(self.doc, e, self.out);
        if let Some(n) = self.long_left.checked_sub(self.out.len() - at) {
            self.long_left = n;
        } else {
            self.out.truncate(at);
        }
        self.make_room(left);
        r.op = self.begin().op;
    }

    /// Ends a text operator: `kern` (1/1000 em) is the sum of its TJ numbers,
    /// `gap` the part of it after the last glyph.
    #[inline(always)]
    fn advance(&mut self, r: &Run, kern: f32, gap: f32) {
        self.sync(r);
        let s = &self.st;
        let em = 0.001 * s.fs;
        let th = if self.vert { 1.0 } else { s.th };
        self.adv += ((r.w as f32 + kern) * em + r.n as f32 * s.tc + r.sp as f32 * s.tw) * th;
        self.tail = gap * em * th;
        self.dirty = true;
        self.showed |= r.n != 0;
    }

    /// The current font, detached from `self`.
    #[inline(always)]
    fn cur_font(&self) -> Option<&'s Font> {
        // SAFETY: `Scratch::fonts` holds an Arc to every font handed out, is
        // only ever appended to, and outlives this interpreter ('s).
        unsafe { self.st.font.as_ref() }
    }

    /// String met inside BT..ET: show it now, check the operator afterwards.
    fn bet_string(&mut self, b: &[u8], i: usize, end: usize) -> usize {
        let Some(f) = self.cur_font() else { return lex::skip(&b[..end], i).max(i + 1) };
        self.settle(b);
        if f.vert != self.vert {
            self.turn();
        }
        let undo = self.checkpoint();
        let mut over = None;
        if self.moved {
            self.note_end();
            over = self.separate();
        } else {
            self.seen = self.inside(self.device(self.adv));
        }
        let mut r = self.begin();
        let j = self.glyphs(f, b, i, end, &mut r);
        self.advance(&r, 0.0, 0.0);
        let k = if b[j] == b'T' { j } else { lex::ws(&b[..end], j) };
        if b[k] == b'T' && b[k + 1] == b'j' {
            let len = undo.len;
            if self.seen || !self.unsee(undo.pen.0, undo) {
                if let Some(last) = over {
                    self.drop_copy(last, len);
                }
            }
            return k + 2;
        }
        self.rollback(undo);
        if k >= end {
            return end; // the operator may be in the next window
        }
        if b[k] == b'\'' || b[k] == b'"' {
            if b[k] == b'"' {
                let mut p = i;
                self.st.tc = num_back(b, &mut p);
                self.st.tw = num_back(b, &mut p);
            }
            self.next_line(0.0, -self.st.tl);
            let undo = self.checkpoint();
            self.separate();
            let mut r = self.begin();
            self.glyphs(f, b, i, end, &mut r);
            self.advance(&r, 0.0, 0.0);
            if !self.seen {
                self.unsee(0.0, undo);
            }
            return k + 1;
        }
        j
    }

    /// `bet_array` for one that begins with a single letter: it may be a heading.
    #[cold]
    #[inline(never)]
    fn bet_letters(&mut self, b: &[u8], start: usize, end: usize) -> usize {
        let wide = self.cur_font().is_some_and(|f| f.wide);
        self.apart = spread_by(&b[start..end], 1 + wide as usize);
        let i = self.bet_array(b, start, end);
        self.apart = 0.0;
        i
    }

    /// `[ (text) kern (text) ... ] TJ`
    fn bet_array(&mut self, b: &[u8], start: usize, end: usize) -> usize {
        let Some(f) = self.cur_font() else { return lex::skip(&b[..end], start).max(start + 1) };
        self.settle(b);
        if f.vert != self.vert {
            self.turn();
        }
        let down = if f.vert { -1.0 } else { 1.0 };
        let undo = self.checkpoint();
        if !self.moved {
            self.seen = self.inside(self.device(self.adv));
        }
        let mut r = self.begin();
        let (mut kern, mut gap) = (0f32, 0f32);
        // Character spacing widens every gap; tightly set lines need it counted.
        let (mut space, mut loose) = (f.space.max(self.apart), false);
        if self.st.tc != 0.0 {
            let tc = 1000.0 * self.st.tc / self.st.fs;
            loose = tc > f.space && cancelled(&b[start..end], tc);
            if loose || tc <= f.space {
                space -= tc;
            }
        }
        let (mut most, mut back) = (f32::MIN, false);
        let mut over = None;
        let mut i = start + 1;
while i < end {
            match b[i] {
                b'(' | b'<' => {
                    if self.moved {
                        self.note_end();
                        // A leading kern shifts where the run really starts.
                        self.adv += kern * 0.001 * self.st.fs * if self.vert { 1.0 } else { self.st.th };
                        kern = 0.0;
                        self.sync(&r);
                        over = self.separate();
                        r.op = self.begin().op;
                    } else if r.op as usize > self.out.as_ptr() as usize {
                        // SAFETY: there is a written byte before `op`, and
                        // `make_room` leaves space for one more.
                        unsafe {
                            let last = *r.op.sub(1);
                            *r.op = b' ';
                            let mut wide = gap * down > space;
                            if back {
                                wide &= r.w as f32 + kern - most > space;
                            }
                            r.op = r.op.add((wide && last != b' ' && last != b'\n') as usize);
                        }
                    }
                    // A mark or the lower of two indices goes back over what was drawn:
                    // the line has still come as far as it had.
                    if gap < -100.0 && !f.vert && r.n != 0 {
                        most = most.max(r.w as f32 + kern - gap);
                        back = true;
                    }
                    gap = 0.0;
                    if loose {
                        i = self.glyphs_loose(f, b, i, end, &mut r);
                        continue;
                    }
                    i = self.glyphs(f, b, i, end, &mut r);
                }
                b'0'..=b'9' | b'-' | b'+' | b'.' => {
                    let k = num_fwd(b, &mut i);
                    gap -= k;
                    kern -= k;
                }
                b']' => {
                    i += 1;
                    break;
                }
                b'%' => {
                    while i < end && b[i] != 10 && b[i] != 13 {
                        i += 1;
                    }
                }
                _ => i += 1,
            }
        }
        if self.moved {
            self.note_end(); // nothing shown: only the pen moves
            self.advance(&r, kern, gap);
            self.dirty = false;
        } else {
            self.advance(&r, kern, if back { gap.min(r.w as f32 + kern - most) } else { gap });
        }
        // A trailing kern may be a word space: let the next run decide.
        self.moved |= gap != 0.0;
        let k = if b[i] == b'T' { i } else { lex::ws(&b[..end], i) };
        if b[k] == b'T' && b[k + 1] == b'J' {
            let len = undo.len;
            if self.seen || !self.unsee(undo.pen.0, undo) {
                if let Some(last) = over {
                    self.drop_copy(last, len);
                }
            }
            return k + 2;
        }
        self.rollback(undo);
        // Only blanks left: the operator may be in the next window.
        if k >= end { end } else { i }
    }

    #[inline(always)]
    fn checkpoint(&self) -> Undo {
        Undo {
            len: self.out.len(),
            pen: (self.adv, self.tail, self.end, self.dirty, self.vert),
            size: self.size,
            moved: self.moved,
            run: (self.at, self.run_at),
        }
    }
    /// The bet was lost: forget the text just written.
    #[cold]
    fn rollback(&mut self, u: Undo) {
        self.out.truncate(u.len);
        (self.adv, self.tail, self.end, self.dirty, self.vert) = u.pen;
        (self.size, self.moved) = (u.size, u.moved);
        (self.at, self.run_at) = u.run;
    }
}

struct Undo {
    len: usize,
    pen: (f32, f32, (f32, f32), bool, bool),
    size: f32,
    moved: bool,
    run: ((f32, f32), usize),
}
