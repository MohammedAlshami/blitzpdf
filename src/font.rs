//! The font "compiler": whatever a PDF says about a font is boiled down to one
//! flat table, `character code -> packed u64`, so showing text is one load per
//! character.
//!
//! Packed glyph: bits 0..40 UTF-8 (up to 5 bytes), 40..48 byte count (or
//! `LONG`: the low bits index `Font::long`), 48..64 signed width in 1/1000 em.
//!
//! Sources are read from the strongest to the weakest (ToUnicode, Differences,
//! base encoding), so the font program is not opened if nothing is left to ask.

use crate::cmaps::{self, CMap};
use crate::doc::Doc;
use crate::interp::rtl::glyph_text;
use crate::lex;
use crate::tables::*;
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::OnceLock;

pub const LONG: u64 = 255;
/// The part of a packed glyph that is not the width.
pub const TEXT: u64 = (1 << 48) - 1;
/// With this, codes that only the font program could explain are looked up when
/// one is really shown, which spares most programs of fonts with /Differences
/// or ToUnicode. Needs `Interp::emit` to ask `Font::text` for `LONG` glyphs
/// instead of indexing `Font::long`; false is correct with either.
const LAZY: bool = true;
/// Marks, in the low 32 bits of a `LONG` glyph, such a code. In a composite
/// font whoever shows the glyph has to add the CID.
pub const LATE: u64 = 1 << 31;
/// No source has named this code yet.
pub const UNSET: u64 = !0;
type Table = [u64; 256];

pub struct Font {
    pub one: Box<[u64; 256]>,
    /// Widths alone, and the codes that are their own UTF-8 (SIMD path).
    pub w: [i16; 256],
    pub plain: [u8; 16],
    /// Composite fonts, by CID: high byte -> table in `two`; 0 is the default.
    pub hi: Vec<u16>,
    pub two: Vec<[u64; 256]>,
    pub wide: bool,
    /// Vertical writing: the widths are what the pen moves in y.
    pub vert: bool,
    /// Composite fonts whose codes are not simply two-byte CIDs.
    pub codes: Option<Box<Codes>>,
    /// Character collection that explains `LATE` CIDs.
    coll: Option<u8>,
    pub long: Vec<Box<[u8]>>,
    /// Gap (1/1000 em, with the character spacing) from which a jump inside a
    /// TJ array is a word space. Fitted on 1.7 million gaps in 400 papers.
    pub space: f32,
    late: Option<Box<Late>>,
}

/// How codes become glyphs if not by way of `Font::two` alone.
pub struct Codes {
    pub cmap: CMap,
    /// ToUnicode, by code; `UNSET` where it is silent.
    text: Pages,
    far: HashMap<u32, u64>,
}
/// High byte -> table; table 0 is the default.
type Pages = (Vec<u16>, Vec<Table>);

impl Codes {
    #[inline]
    pub fn text(&self, code: u32) -> u64 {
        if code < 65536 {
            self.text.1[self.text.0[code as usize >> 8] as usize][code as usize & 255]
        } else {
            self.far.get(&code).copied().unwrap_or(UNSET)
        }
    }
    fn set(&mut self, code: u32, t: u64) {
        if code < 65536 {
            *slot(&mut self.text.0, &mut self.text.1, code) = t;
        } else {
            self.far.insert(code, t);
        }
    }
}

fn slot<'a>(hi: &mut [u16], two: &'a mut Vec<Table>, code: u32) -> &'a mut u64 {
    let h = (code >> 8 & 255) as usize;
    if hi[h] == 0 {
        hi[h] = two.len() as u16;
        two.push(two[0]);
    }
    &mut two[hi[h] as usize][(code & 255) as usize]
}

/// A base encoding left for later: the default, and where to find better.
struct Late {
    default: &'static Table,
    file: (Option<u32>, Option<u32>),
    /// Per code, once a glyph wanted it.
    found: OnceLock<Vec<Box<[u8]>>>,
}

/// A text of at most 5 bytes, packed without a width.
pub fn pack(s: &[u8]) -> u64 {
    let mut v = [0u8; 8];
    v[..s.len()].copy_from_slice(s);
    u64::from_le_bytes(v) | (s.len() as u64) << 40
}
/// One UTF-16 unit, packed. NUL is no text, half a surrogate pair is U+FFFD.
#[inline(always)]
pub const fn pack16(u: u16) -> u64 {
    let u = u as u64;
    match u {
        0 => 0,
        1..=0x7f => u | 1 << 40,
        0x80..=0x7ff => 0x80c0 | u >> 6 | (u & 63) << 8 | 2 << 40,
        0xd800..=0xdfff => pack16(0xfffd),
        _ => 0x8080e0 | u >> 12 | (u >> 6 & 63) << 8 | (u & 63) << 16 | 3 << 40,
    }
}
#[inline(always)]
fn width(w: f32) -> u64 {
    (w.round().clamp(-32768.0, 32767.0) as i16 as u16 as u64) << 48
}

const fn packed(t: &[u16; 256]) -> Table {
    let (mut r, mut i) = ([0; 256], 0);
    while i < 256 {
        r[i] = pack16(unprivate(t[i], false));
        i += 1;
    }
    r
}
static T_WIN: Table = packed(&WIN);
static T_MAC: Table = packed(&MAC);
static T_STD: Table = packed(&STD);
static T_SYMBOL: Table = packed(&SYMBOL);
static T_ZAPF: Table = packed(&ZAPF);

/// Private-use codes Adobe gave to variants of ordinary characters: small caps
/// and old-style digits, sans/serif (c) (R) TM, bracket pieces; and Symbol
/// fonts addressed as U+F0xx.
const fn unprivate(u: u16, symbol: bool) -> u16 {
    match u {
        0xf6d9 | 0xf8e9 => 0xa9,
        0xf6da | 0xf8e8 => 0xae,
        0xf6db | 0xf8ea => 0x2122,
        0xf721..=0xf77a | 0xf7a1..=0xf7fe => u - 0xf700, // `Asmall` -> a
        0xf8e6 => 0x23d0,
        0xf8e7 => 0x23af,
        0xf8eb..=0xf8f4 => 0x239b + [0, 1, 2, 6, 7, 8, 12, 13, 14, 15][(u - 0xf8eb) as usize],
        0xf8f5 => 0x23ae,
        0xf8f6..=0xf8fe => 0x239b + [3, 4, 5, 9, 10, 11, 16, 17, 18][(u - 0xf8f6) as usize],
        0xf020..=0xf0ff if symbol => match SYMBOL[(u & 255) as usize] {
            0 => u,
            v => unprivate(v, false),
        },
        _ => u,
    }
}
/// The same for a packed text, if it is one such character.
#[inline(always)]
fn clean(t: u64, symbol: bool) -> u64 {
    if t & 255 < 0xee || t >> 40 != 3 { t } else { clean_slow(t, symbol) }
}
#[cold]
fn clean_slow(t: u64, symbol: bool) -> u64 {
    let u = (t & 15) << 12 | (t >> 8 & 63) << 6 | t >> 16 & 63;
    pack16(unprivate(u as u16, symbol))
}

/// Names outside Adobe's list that research papers are full of: TeX math
/// extension fonts (`parenleftBig`, `summationdisplay`) and Mathematical Pi.
#[cold]
fn math_name(n: &[u8]) -> Option<u64> {
    if let Some(k) = n.strip_prefix(b"H").and_then(|d| Some(lex::uint(d, 0)?.0)) {
        const GREEK: [u16; 18] = [945, 946, 947, 948, 949, 950, 951, 952, 953, 954, 955, 956, 957, 958, 959, 960, 961, 963];
        let u = match k {
            9251..=9268 => GREEK[k - 9251],
            9270 => 0x3c4,
            9272..=9275 => 0x3c6 + (k - 9272) as u16,
            9004 => 0x394,
            11001 => b'+' as u16,
            11002 => 0x2212,
            11003 => 0xd7,
            11005 => b'=' as u16,
            11006 => 0xb1,
            11011 => b'~' as u16,
            11021 => b'<' as u16,
            11022 => b'>' as u16,
            11032 => 0x2032,
            11034 => 0xb0,
            11349 => 0x2264,
            11350 => 0x2265,
            _ => return None,
        };
        return Some(pack16(u));
    }
    let sizes: [&[u8]; 6] = [b"display", b"text", b"bigg", b"Bigg", b"big", b"Big"];
    let n = sizes.iter().find_map(|s| n.strip_suffix(*s)).unwrap_or(n);
    let u = match n {
        b"angbracketleft" => 0x27e8,
        b"angbracketright" => 0x27e9,
        b"floorleft" => 0x230a,
        b"floorright" => 0x230b,
        b"ceilingleft" => 0x2308,
        b"ceilingright" => 0x2309,
        b"vextendsingle" => b'|' as u16,
        b"bardbl" | b"vextenddouble" => 0x2016,
        b"contintegral" => 0x222e,
        b"coproduct" => 0x2210,
        b"lessmuch" => 0x226a,
        b"greatermuch" => 0x226b,
        _ => return agl(n, 0, n.len()),
    };
    Some(pack16(u))
}

/// `C20`-style names of the 3B2 typesetter (Elsevier, Springer, Nature): the
/// number is a code in a TeX or Symbol font, told apart by the font's name.
#[cold]
fn coded_name(font: &[u8], n: &[u8]) -> Option<u64> {
    const SYM: &str = "−·×∗÷⋄±∓⊕⊖⊗⊘⊙◯∘•≍≡⊆⊇≤≥≼≽∼≈⊂⊃≪≫≺≻←→";
    const EXT: &str = "()[]⌊⌋⌈⌉{}⟨⟩|‖/\\()()[]";
    let d = n.strip_prefix(b"C")?;
    let (k, e) = lex::uint(d, 0)?;
    let c = if e != d.len() {
        return None;
    } else if contains(font, b"AdvP4C4E74") || contains(font, b"Maths_Symbols") {
        SYM.chars().nth(k)? as u16
    } else if contains(font, b"AdvP4C4E46") || contains(font, b"MathsExtension") {
        EXT.chars().nth(k)? as u16
    } else if contains(font, b"AdvPSSym") {
        unprivate(*SYMBOL.get(k)?, false)
    } else if k == 223 && contains(font, b"AdvT") {
        0xa9
    } else {
        return None;
    };
    Some(pack16(c))
}

/// Is the name `n` no more than the code `c`, after at most one letter?
fn is_code(n: &[u8], c: usize) -> bool {
    let d = n.strip_prefix(b"/").unwrap_or(n);
    let d = if d.first().is_some_and(u8::is_ascii_alphabetic) { &d[1..] } else { d };
    lex::uint(d, 0).is_some_and(|(k, e)| e == d.len() && k == c)
}

/// A character of a text string outside page content (close to WinAnsi).
pub(crate) fn doc_char(c: u8) -> char {
    char::from_u32(WIN[c as usize] as u32).filter(|&u| u != '\0').unwrap_or(c as char)
}

/// Packed text of a text that may be too long to pack.
pub fn intern(s: &str, long: &mut Vec<Box<[u8]>>) -> u64 {
    if s.len() <= 5 {
        return pack(s.as_bytes());
    }
    long.push(s.as_bytes().into());
    (long.len() - 1) as u64 | LONG << 40
}

/// Looks up the name `b[s..e]` in the Adobe Glyph List: a perfect hash, so one
/// probe and one comparison. The hash is made by tools/gen_tables.py.
#[inline(always)]
fn agl(b: &[u8], s: usize, e: usize) -> Option<u64> {
    let at = |b: &[u8], i: usize| -> u64 {
        match b.get(i..).and_then(|b| b.first_chunk()) {
            Some(w) => u64::from_le_bytes(*w),
            None => {
                let mut w = [0; 8];
                let t = b.get(i..).unwrap_or(b"");
                w[..t.len()].copy_from_slice(t);
                u64::from_le_bytes(w)
            }
        }
    };
    let n = e - s;
    let keep = if n < 8 { (1 << (8 * n)) - 1 } else { !0 };
    let first = at(b, s) & keep;
    let mut k = first;
    if n > 8 {
        k ^= at(b, e - 8).rotate_left(29);
    }
    if n > 16 {
        k ^= at(b, s + n / 2 - 4).rotate_left(47).wrapping_add(n as u64);
    }
    let h = k.wrapping_mul(AGL_MUL);
    let slot = (h >> 41) as usize & 8191 ^ AGL_DISP[(h >> 54) as usize] as usize;
    let id = AGL_SLOT[slot & 8191] as usize;
    let (o, z) = (AGL_OFFS[id] as usize, AGL_OFFS[id + 1] as usize);
    if z - o != n || at(AGL_NAMES, o) & keep != first || n > 8 && AGL_NAMES[o..z] != b[s..e] {
        return None;
    }
    let t = AGL_TEXT[id] as u64;
    Some(t & 0xff_ffff | t >> 24 << 40)
}

/// Text of the glyph named `b[s..e]`, following the Adobe naming rules.
#[inline(always)]
pub(crate) fn glyph(b: &[u8], s: usize, e: usize, long: &mut Vec<Box<[u8]>>) -> u64 {
    if e - s == 1 && b[s].is_ascii_alphabetic() {
        return b[s] as u64 | 1 << 40;
    }
    // No listed name has a '.' or '_' in it, so trying it whole is safe.
    agl(b, s, e).map_or_else(|| glyph_parts(&b[s..e], long), |t| clean(t, false))
}
#[inline(never)]
fn glyph_parts(name: &[u8], long: &mut Vec<Box<[u8]>>) -> u64 {
    let plain;
    let name = if name.contains(&b'#') {
        plain = lex::plain_name(name);
        &plain[..]
    } else {
        name
    };
    let mut out = String::new();
    let base = name.split(|&c| c == b'.').next().unwrap_or(b"");
    for part in base.split(|&c| c == b'_') {
        if let Some(t) = agl(part, 0, part.len()).map(|t| clean(t, false)) {
            let n = (t >> 40) as usize;
            out.push_str(std::str::from_utf8(&t.to_le_bytes()[..n]).unwrap_or(""));
            continue;
        }
        let h = part.strip_prefix(b"uni").filter(|h| h.len() == 4);
        let h = h.or_else(|| part.strip_prefix(b"u").filter(|h| (4..=6).contains(&h.len())));
        let c = h
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u32::from_str_radix(h, 16).ok())
            .and_then(char::from_u32);
        if let Some(c) = c {
            out.push(c);
        } else if let Some(t) = math_name(part) {
            out.push_str(std::str::from_utf8(&t.to_le_bytes()[..(t >> 40) as usize]).unwrap_or(""));
        }
    }
    intern(&out, long)
}

/// `f(code, start, end)` for each name of a /Differences array.
fn differences(b: &[u8], mut f: impl FnMut(usize, usize, usize)) {
    let (mut i, mut c) = (lex::ws(b, 0), 0usize);
    if b.get(i) != Some(&b'[') {
        return;
    }
    i += 1;
    loop {
        i = lex::ws(b, i);
        match b.get(i) {
            None | Some(b']') => return,
            Some(b'/') => {
                let e = lex::token_end(b, i + 1);
                f(c, i + 1, e);
                c = c.wrapping_add(1);
                i = e;
            }
            Some(_) => {
                if let Some((n, _)) = lex::uint(b, i) {
                    c = n;
                }
                i = lex::skip(b, i).max(i + 1);
            }
        }
    }
}

pub fn utf16(b: &[u8], out: &mut String) {
    let u = b.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]]));
    out.extend(char::decode_utf16(u).map(|r| r.unwrap_or('\u{fffd}')).filter(|&c| c != '\0'));
}

/// Value of a hex digit; 255 for anything else.
static HEX: [u8; 256] = {
    let (mut t, mut i) = ([255; 256], 0);
    while i < 16 {
        t[b"0123456789abcdef"[i] as usize] = i as u8;
        t[b"0123456789ABCDEF"[i] as usize] = i as u8;
        i += 1;
    }
    t
};
/// `XX>` or `XXXX>` at `i`: (value, number of digits).
#[inline(always)]
fn short_hex(b: &[u8], i: usize) -> Option<(u32, usize)> {
    let w: &[u8; 5] = b.get(i..)?.first_chunk()?;
    let d = |k: usize| HEX[w[k] as usize] as u32;
    let v = d(0) << 4 | d(1);
    if w[2] == b'>' {
        return ((d(0) | d(1)) < 16).then_some((v, 2));
    }
    let ok = w[4] == b'>' && (d(0) | d(1) | d(2) | d(3)) < 16;
    ok.then_some((v << 8 | d(2) << 4 | d(3), 4))
}
fn code(b: &[u8]) -> u32 {
    b.iter().fold(0, |a, &c| a << 8 | c as u32)
}

/// Most mappings read from one table. Codes have two bytes, so real tables
/// stay far below; ranges written to be expanded over and over do not.

/// Calls `f(code, packed text, "")` for each mapping of a ToUnicode CMap, or
/// `f(code, 0, text)` if the text is too long to pack. Returns the work done.
fn cmap(b: &[u8], mut f: impl FnMut(u32, u64, &str)) -> usize {
    let (mut i, mut left) = (0, FUEL);
    while let Some(p) = lex::find(b, b"beginbf", i) {
        i = lex::token_end(b, p);
        if p > 0 && (lex::is_reg(b[p - 1]) || b[p - 1] == b'/') {
            continue; // the tail of another word
        }
        match &b[p..i] {
            b"beginbfchar" => i = cmap_block(b, i, false, &mut left, &mut f),
            b"beginbfrange" => i = cmap_block(b, i, true, &mut left, &mut f),
            _ => {}
        }
    }
    FUEL - left
}
/// Most assignments that ranges, however many, can lead to: there are 65536
/// two-byte codes, but a few bytes of a hostile file could ask for billions.
const FUEL: usize = 1 << 20;

fn cmap_block(b: &[u8], mut i: usize, mut range: bool, fuel: &mut usize, f: &mut impl FnMut(u32, u64, &str)) -> usize {
    let (mut a, mut n) = ([0u32; 2], 0);
    let (mut d, mut s) = (Vec::new(), String::new());
    let mut text = |f: &mut dyn FnMut(u32, u64, &str), c: u32, d: &[u8]| {
        s.clear();
        utf16(d, &mut s);
        if let Some(t) = glyph_text(&s) {
            s = t;
        }
        if s.len() <= 5 { f(c, pack(s.as_bytes()), "") } else { f(c, 0, &s) }
    };
    loop {
        i = lex::ws(b, i);
        match b.get(i) {
            None => return b.len(),
            Some(b'<') if b.get(i + 1) != Some(&b'<') => {
                let hex = short_hex(b, i + 1);
                let e = match hex {
                    Some((_, k)) => i + k + 2,
                    None => {
                        let e = lex::skip(b, i);
                        d.clear();
                        lex::hex(&b[i + 1..e], &mut d);
                        d.truncate(512); // the limit the standard gives
                        e
                    }
                };
                i = e;
                if n <= range as usize {
                    a[n] = hex.map_or_else(|| code(&d), |h| h.0);
                    n += 1;
                    continue;
                }
                n = 0;
                // Every code of a range gets a copy of a long text.
                let each = if hex.is_some() { 1 } else { 1 + d.len() / 2 };
                let last = if range { a[1].min(a[0].saturating_add(((*fuel / each) as u32).min(0xffff))) } else { a[0] };
                *fuel -= last.saturating_sub(a[0]) as usize * each;
                match hex {
                    Some((u, 4)) => {
                        let mut u = u as u16;
                        for c in a[0]..=last {
                            f(c, pack16(u), "");
                            u = u.wrapping_add(1);
                        }
                    }
                    Some(_) => (a[0]..=last).for_each(|c| f(c, 0, "")), // half a unit
                    None => {
                        for c in a[0]..=last {
                            text(f, c, &d);
                            for x in d.iter_mut().rev() {
                                *x = x.wrapping_add(1);
                                if *x != 0 {
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            Some(b'[') if range && n == 2 => {
                for (k, v) in lex::array(&b[i..]).enumerate() {
                    d.clear();
                    lex::hex(v, &mut d);
                    d.truncate(512);
                    text(f, a[0].wrapping_add(k as u32), &d);
                }
                n = 0;
                i = lex::skip(b, i);
            }
            Some(_) => {
                let e = lex::skip(b, i).max(i + 1);
                n = 0;
                match &b[i..e] {
                    b"beginbfchar" => range = false,
                    b"beginbfrange" => range = true,
                    b"endbfchar" | b"endbfrange" => return e,
                    _ => {}
                }
                i = e;
            }
        }
    }
}

/// The encoding in the clear-text head of a Type 1 font program.
fn type1_encoding(b: &[u8], t: &mut Table, long: &mut Vec<Box<[u8]>>) {
    let Some(mut i) = lex::find(b, b"/Encoding", 0) else { return };
    i += 9;
    if b[lex::ws(b, i)..].starts_with(b"StandardEncoding") {
        *t = T_STD;
        return;
    }
    while let Some(p) = lex::find(b, b"dup", i) {
        // The array ends at a "def" that precedes the next "dup".
        if i > 40 && lex::find(&b[..p], b" def", i).is_some_and(|d| !b[i..d].contains(&b'/')) {
            break;
        }
        i = p + 3;
        // `dup 65 /A put` line after line, without searching.
        while let Some((c, j)) = lex::uint(b, lex::ws(b, i)) {
            let s = lex::ws(b, j) + 1;
            if c > 255 || b.get(s - 1) != Some(&b'/') {
                return;
            }
            let e = lex::token_end(b, s);
            t[c] = glyph(b, s, e, long);
            i = j;
            if !b[e..].starts_with(b" put\ndup ") {
                break;
            }
            i = e + 8;
        }
    }
}

pub(crate) fn be(b: &[u8], i: usize, n: usize) -> Option<usize> {
    Some(b.get(i..i.checked_add(n)?)?.iter().fold(0usize, |a, &c| a << 8 | c as usize))
}

/// Where a bare CFF font keeps things: (string index, charset, encoding, glyphs).
fn cff_top(b: &[u8]) -> Option<(usize, usize, usize, usize)> {
    let be = |i: usize, n: usize| be(b, i, n);
    let names = cff_index(b, be(2, 1)?)?;
    let tops = cff_index(b, names.3)?;
    let top = cff_item(b, tops, 0)?;
    let (mut charset, mut enc, mut chars, mut st, mut i) = (0, 0, 0, Vec::new(), 0);
    while i < top.len() {
        let c = top[i] as i32;
        let at = |k: usize| top.get(i + k).map_or(0, |&x| x as i32);
        let step = match c {
            0..=21 => {
                let v = st.last().copied().unwrap_or(0).max(0) as usize;
                match c {
                    12 if at(1) == 30 => return None, // CID-keyed: no encoding
                    12 => {}
                    15 => charset = v,
                    16 => enc = v,
                    17 => chars = v,
                    _ => {}
                }
                st.clear();
                if c == 12 { 2 } else { 1 }
            }
            28 => {
                st.push((at(1) << 8 | at(2)) as i16 as i32);
                3
            }
            29 => {
                st.push(at(1) << 24 | at(2) << 16 | at(3) << 8 | at(4));
                5
            }
            30 => {
                let mut k = 1;
                while i + k < top.len() && at(k) & 15 != 15 && at(k) >> 4 != 15 {
                    k += 1;
                }
                st.push(0);
                k + 1
            }
            32..=246 => {
                st.push(c - 139);
                1
            }
            247..=250 => {
                st.push((c - 247) * 256 + at(1) + 108);
                2
            }
            251..=254 => {
                st.push(-(c - 251) * 256 - at(1) - 108);
                2
            }
            _ => 1,
        };
        i += step;
    }
    Some((tops.3, charset, enc, chars))
}
pub(crate) type Index = (usize, usize, usize, usize);
/// (count, offset size, offsets, end)
pub(crate) fn cff_index(b: &[u8], i: usize) -> Option<Index> {
    let n = be(b, i, 2)?;
    if n == 0 {
        return Some((0, 0, 0, i + 2));
    }
    let sz = be(b, i + 2, 1).filter(|n| (1..=4).contains(n))?;
    let base = i + 3 + (n + 1) * sz - 1;
    Some((n, sz, i + 3, base + be(b, i + 3 + n * sz, sz)?))
}
pub(crate) fn cff_item(b: &[u8], (n, sz, o, _): Index, k: usize) -> Option<&[u8]> {
    if k >= n {
        return None;
    }
    let base = o + (n + 1) * sz - 1;
    b.get(base + be(b, o + k * sz, sz)?..base + be(b, o + (k + 1) * sz, sz)?)
}

/// Glyph id -> string id of its name.
fn cff_sids(b: &[u8], charset: usize, n: usize) -> Option<Vec<usize>> {
    let be = |i: usize, n: usize| be(b, i, n);
    let mut sids = vec![0usize; 1];
    match charset {
        0..=2 => sids.extend(1..n.max(1)), // ISOAdobe; the expert sets are rare
        _ => {
            let f = be(charset, 1)?;
            let mut p = charset + 1;
            while sids.len() < n {
                let s = be(p, 2)?;
                let left = match f {
                    0 => 0,
                    1 => be(p + 2, 1)?,
                    _ => be(p + 2, 2)?,
                };
                p += 2 + (f.min(2));
                sids.extend(s..=s + left);
            }
        }
    }
    Some(sids)
}

/// `f(glyph id, name)` for a bare CFF font that names its glyphs.
fn cff_names(b: &[u8], mut f: impl FnMut(u32, &[u8])) -> Option<()> {
    let (strs, charset, _, chars) = cff_top(b)?;
    let strs = cff_index(b, strs)?;
    let sids = cff_sids(b, charset, cff_index(b, chars)?.0)?;
    for (gid, &sid) in sids.iter().enumerate().skip(1) {
        match CFF_STD.get(sid) {
            Some(s) => f(gid as u32, s.as_bytes()),
            None => f(gid as u32, cff_item(b, strs, sid - CFF_STD.len()).unwrap_or(b"")),
        }
    }
    Some(())
}

/// Built-in encoding of a bare CFF font. If `b` is only the start of the font,
/// None can also mean that it was cut too early.
fn cff_encoding(b: &[u8], whole: bool, t: &mut Table, long: &mut Vec<Box<[u8]>>) -> Option<()> {
    let be = |i: usize, n: usize| be(b, i, n);
    let (strs, charset, enc, chars) = cff_top(b)?;
    let strs = cff_index(b, strs)?;
    if !whole && strs.3 > b.len() {
        return None;
    }
    let n = if whole { cff_index(b, chars)?.0 } else { be(chars, 2)? };
    let sids = cff_sids(b, charset, n)?;
    let mut put = |code: usize, gid: usize| {
        let sid = sids.get(gid).copied().unwrap_or(0);
        let nm = match CFF_STD.get(sid) {
            Some(s) => s.as_bytes(),
            None => cff_item(b, strs, sid - CFF_STD.len()).unwrap_or(b""),
        };
        if let Some(t) = t.get_mut(code).filter(|_| gid != 0) {
            *t = glyph(nm, 0, nm.len(), long);
        }
    };
    if enc <= 1 {
        *t = T_STD;
        return Some(());
    }
    let (f, cnt) = (be(enc, 1)? & 127, be(enc + 1, 1)?);
    let mut gid = 1;
    for k in 0..cnt {
        if f == 0 {
            put(be(enc + 2 + k, 1)?, k + 1);
        } else {
            let (c, l) = (be(enc + 2 + k * 2, 1)?, be(enc + 3 + k * 2, 1)?);
            for c in c..=c + l {
                put(c, gid);
                gid += 1;
            }
        }
    }
    Some(())
}

/// Reverses a TrueType `cmap`: `f(glyph id, character)`.
fn truetype_cmap(b: &[u8], mut f: impl FnMut(u32, u32)) -> Option<()> {
    let be = |i: usize, n: usize| be(b, i, n);
    let t = (0..be(4, 2)?).find(|k| b.get(12 + k * 16..16 + k * 16) == Some(b"cmap"))?;
    let base = be(12 + t * 16 + 8, 4)?;
    let mut fuel = FUEL;
    for k in 0..be(base + 2, 2)? {
        let r = base + 4 + k * 8;
        let (pid, eid) = (be(r, 2)?, be(r + 2, 2)?);
        if !(pid == 0 || pid == 3 && (eid == 1 || eid == 10)) {
            continue;
        }
        let s = base + be(r + 4, 4)?;
        match be(s, 2)? {
            4 => {
                let n = be(s + 6, 2)? / 2;
                for q in 0..n {
                    let end = be(s + 14 + q * 2, 2)?;
                    let start = be(s + 16 + n * 2 + q * 2, 2)?;
                    let delta = be(s + 16 + n * 4 + q * 2, 2)?;
                    let ro = s + 16 + n * 6 + q * 2;
                    let off = be(ro, 2)?;
                    fuel = fuel.checked_sub(end.saturating_sub(start) + 1)?;
                    for c in start..=end.min(0xfffe) {
                        let g = if off == 0 {
                            c + delta
                        } else {
                            match be(ro + off + (c - start) * 2, 2) {
                                Some(0) | None => continue,
                                Some(g) => g + delta,
                            }
                        };
                        f((g & 0xffff) as u32, c as u32);
                    }
                }
            }
            12 => {
                for q in 0..be(s + 12, 4)?.min(b.len()) {
                    let (c, e, g) = (be(s + 16 + q * 12, 4)?, be(s + 20 + q * 12, 4)?, be(s + 24 + q * 12, 4)?);
                    let first = c;
                    fuel = fuel.checked_sub(e.min(c + 0xffff).saturating_sub(c) + 1)?;
                    for c in c..=e.min(c + 0xffff) {
                        f((g + c - first) as u32, c as u32);
                    }
                }
            }
            _ => continue,
        }
        return Some(());
    }
    None
}

fn contains(h: &[u8], n: &[u8]) -> bool {
    lex::find(h, n, 0).is_some()
}

/// The values of a few keys in one pass; as with `lex::get`, the first counts.
fn gather<'a, const N: usize>(doc: &Doc, d: &'a [u8], keys: [&[u8]; N]) -> [Option<&'a [u8]>; N] {
    let mut r = [None; N];
    let mut it = lex::dict(d);
    for (k, v) in it.by_ref() {
        if let Some(p) = keys.iter().position(|x| *x == k) {
            r[p] = r[p].or(Some(v));
        }
    }
    doc.walked(it.at());
    r
}

/// /Widths into `w`, starting at code `first`.
fn widths(doc: &Doc, b: &[u8], first: usize, w: &mut [f32; 256]) {
    let mut i = lex::ws(b, 0);
    if b.get(i) != Some(&b'[') {
        return;
    }
    i += 1;
    let blank = *w;
    for k in 0.. {
        i = lex::ws(b, i);
        let (v, e) = match b.get(i) {
            None | Some(b']') => return,
            Some(b'0'..=b'9' | b'.' | b'-' | b'+') => match lex::decimal(b, i) {
                Some((v, e)) if b.get(e).map_or(true, |&c| !lex::is_reg(c)) => (Some(v), e),
                _ => {
                    let e = lex::token_end(b, i);
                    (lex::num(&b[i..e]), e)
                }
            },
            _ => break, // `R`: those were references. Or worse.
        };
        i = e;
        if k >= 256 + 2 {
            return;
        }
        if let (Some(s), Some(v), true) = (w.get_mut(first.wrapping_add(k)), v, k < 256) {
            *s = v;
        }
    }
    *w = blank;
    for (k, v) in lex::array(b).enumerate().take(256) {
        if let (Some(s), Some(v)) = (w.get_mut(first.wrapping_add(k)), lex::num(doc.resolve(v))) {
            *s = v;
        }
    }
}

thread_local! {
    /// Decoded streams only pass through: a few buffers serve all fonts.
    static POOL: Cell<Vec<Vec<u8>>> = const { Cell::new(Vec::new()) };
}
/// Runs `f` with an empty buffer from the pool.
fn with_buf<R>(f: impl FnOnce(&mut Vec<u8>) -> R) -> R {
    let mut p = POOL.take();
    let mut b = p.pop().unwrap_or_default();
    POOL.set(p);
    b.clear();
    let r = f(&mut b);
    if b.capacity() <= 1 << 24 {
        let mut p = POOL.take();
        p.push(b);
        POOL.set(p);
    }
    r
}

impl Font {
    pub fn load(doc: &Doc, d: &[u8]) -> Font {
        crate::span!(3);
        let empty = || Font {
            one: Box::new([0; 256]),
            w: [0; 256],
            plain: [0; 16],
            hi: Vec::new(),
            two: Vec::new(),
            wide: false,
            vert: false,
            codes: None,
            coll: None,
            long: Vec::new(),
            space: 146.0,
            late: None,
        };
        let mut f = empty();
        let v = gather(doc, d, [
            b"Subtype", b"ToUnicode", b"DescendantFonts", b"FontDescriptor", b"BaseFont", b"Encoding",
            b"Widths", b"FirstChar", b"FontMatrix",
        ]);
        // Fonts that share one big table each expand it anew: pay for it.
        if !doc.spend(20_000 + 8 * v.iter().flatten().map(|v| v.len()).sum::<usize>()) {
            return f;
        }
        with_buf(|tu| {
            if let Some((n, _)) = v[1].and_then(|b| lex::reference(b, 0)) {
                doc.stream(n, tu, usize::MAX);
            }
            let enc = v[5];
            let v = v.map(|v| v.map(|v| doc.resolve(v)));
            let sub = v[0].and_then(lex::name).unwrap_or(b"");
            if sub == b"Type0" {
                f.load_wide(doc, v[2], enc, tu);
            } else {
                f.load_simple(doc, sub, &v, tu);
            }
        });
        // Fonts are kept, and a few bytes can ask for a table of megabytes.
        let n = f.memory();
        doc.spend(n);
        if doc.hold(n) { f } else { empty() }
    }

    /// About how many bytes it takes.
    fn memory(&self) -> usize {
        let codes = self.codes.as_ref().map_or(0, |c| c.cmap.memory() + 2048 * c.text.1.len() + 17 * c.far.capacity());
        4096 + 2048 * self.two.len() + codes + self.long.iter().map(|t| 24 + t.len()).sum::<usize>()
    }

    fn load_simple(&mut self, doc: &Doc, sub: &[u8], v: &[Option<&[u8]>; 9], tu: &[u8]) {
        let &[_, _, _, desc, base_font, enc, ws, first, matrix] = v;
        let long = &mut self.long;
        let base_font = base_font.and_then(lex::name).unwrap_or(b"");
        let base_font = &base_font[..base_font.len().min(256)];
        let symbol = contains(base_font, b"Symbol");
        let mut t = [UNSET; 256];
        let work = cmap(tu, |c, p, s| {
            if let Some(t) = t.get_mut(c as usize).filter(|_| p != 0 || !s.is_empty()) {
                *t = if s.is_empty() { clean(p, symbol) } else { intern(s, long) };
            }
        });
        doc.spend(32 * work);
        let named = |n: Option<&[u8]>| match n {
            Some(b"WinAnsiEncoding") => Some(&T_WIN),
            Some(b"MacRomanEncoding") => Some(&T_MAC),
            Some(b"StandardEncoding") => Some(&T_STD),
            _ => None,
        };
        let mut base = None;
        match enc {
            Some(e) if e.starts_with(b"/") => base = named(lex::name(e)),
            Some(e) => {
                let [b, diff] = gather(doc, e, [b"BaseEncoding", b"Differences"]).map(|v| v.map(|v| doc.resolve(v)));
                base = named(b.and_then(lex::name));
                if let Some(b) = diff.filter(|b| doc.walked(8 * lex::skip(b, 0))) {
                    let strong = t;
                    differences(b, |c, s, e| {
                        if c < 256 && strong[c] == UNSET {
                            t[c] = glyph(b, s, e, long);
                            if t[c] == 0 && b[s..].starts_with(b"C") {
                                t[c] = coded_name(base_font, &b[s..e]).unwrap_or(0);
                            }
                            // Type 3 fonts out of converters name glyphs by their
                            // code alone ("s48"), and the code is then ASCII.
                            if t[c] == 0 && sub == b"Type3" && (33..127).contains(&c) && is_code(&b[s..e], c) {
                                t[c] = c as u64 | 1 << 40;
                            }
                        }
                    });
                }
            }
            None => {}
        }
        let mut own;
        let base = if let Some(t) = base {
            t
        } else if symbol {
            &T_SYMBOL
        } else if contains(base_font, b"Dingbats") {
            &T_ZAPF
        } else {
            let default = if sub == b"TrueType" { &T_WIN } else { &T_STD };
            let unset = t.iter().filter(|&&t| t == UNSET).count();
            let file = if unset > 0 { font_file(doc, desc) } else { (None, None) };
            if file == (None, None) {
                default
            } else {
                own = *default;
                if LAZY && unset < 256 {
                    own = std::array::from_fn(|c| LONG << 40 | LATE | c as u64);
                    self.late = Some(Box::new(Late { default, file, found: OnceLock::new() }));
                } else {
                    with_buf(|b| built_in(doc, file, &mut own, long, b));
                }
                &own
            }
        };

        let mut w = [0f32; 256];
        if let Some(b) = ws {
            let missing = desc.and_then(|x| doc.get(x, b"MissingWidth")).and_then(lex::num);
            w = [missing.unwrap_or(0.0); 256];
            widths(doc, b, first.and_then(lex::num).unwrap_or(0.0) as usize, &mut w);
        } else if contains(base_font, b"Courier") {
            w = [600.0; 256];
        } else {
            let afm = if contains(base_font, b"Times") { &W_TIMES } else { &W_HELV };
            w.iter_mut().zip(afm).for_each(|(w, &x)| *w = x as f32);
        }
        if sub == b"Type3" {
            let m = matrix.and_then(|m| lex::num(lex::array(m).next()?));
            w.iter_mut().for_each(|x| *x *= m.unwrap_or(0.001).abs() * 1000.0);
        }
        for c in 0..256 {
            let g = if t[c] == UNSET { base[c] } else { t[c] };
            let g = g | width(w[c]);
            self.one[c] = g;
            self.w[c] = (g as i64 >> 48) as i16;
        }
        self.w[0] = 0; // `width_sum` pads with zeros; code 0 is never plain
        self.plain = crate::simd::class_table(|c| {
            !matches!(c, 0 | b'(' | b')' | b'\\') && self.one[c as usize] & TEXT == c as u64 | 1 << 40
        });
    }

    /// Appends the text of a `LONG` glyph.
    #[cold]
    pub fn text(&self, doc: &Doc, glyph: u64, out: &mut Vec<u8>) {
        let k = glyph as u32 as usize;
        if glyph & LATE == 0 {
            return out.extend_from_slice(&self.long[k]);
        }
        let k = k & 0xffff;
        if let Some(c) = self.coll {
            let c = cmaps::collection(c);
            return match c.text.get(k).copied().unwrap_or(0) {
                0 => out.extend_from_slice("\u{fffd}".as_bytes()),
                t if t >> 40 == LONG => out.extend_from_slice(&c.long[t as u32 as usize]),
                t => out.extend_from_slice(&t.to_le_bytes()[..(t >> 40) as usize]),
            };
        }
        let Some(l) = &self.late else { return };
        let all = l.found.get_or_init(|| {
            let (mut t, mut long) = (*l.default, Vec::new());
            with_buf(|b| built_in(doc, l.file, &mut t, &mut long, b));
            let text = |g: &u64| match g >> 40 {
                LONG => long[*g as u32 as usize].clone(),
                n => g.to_le_bytes()[..n as usize].into(),
            };
            t.iter().map(text).collect()
        });
        out.extend_from_slice(&all[k & 255]);
    }

    fn set_text(&mut self, cid: u32, t: u64) {
        let s = slot(&mut self.hi, &mut self.two, cid);
        *s = *s & !TEXT | t;
    }

    fn load_wide(&mut self, doc: &Doc, desc: Option<&[u8]>, enc: Option<&[u8]>, tu: &[u8]) {
        self.wide = true;
        self.hi = vec![0; 256];
        let desc = desc.and_then(|a| lex::array(a).next());
        let cid = desc.map_or(&b"<<>>"[..], |x| doc.resolve(x));
        let v = gather(doc, cid, [b"DW", b"W", b"FontDescriptor", b"CIDSystemInfo", b"DW2", b"W2", b"CIDToGIDMap"]);
        let gids = v[6].and_then(|g| lex::reference(g, 0));
        let [dw, w, fd, info, dw2, w2, _] = v.map(|v| v.map(|v| doc.resolve(v)));
        self.coll = info.and_then(|i| doc.get(i, b"Ordering")).and_then(|o| {
            // Nearly always (Identity), a literal string.
            let mut s = Vec::new();
            match o.first()? {
                b'<' => lex::hex(o, &mut s),
                _ => drop(lex::unescape(o, 0, &mut s)),
            }
            cmaps::ordering(&s)
        });
        let plain = matches!(enc, None | Some(b"/Identity-H"));
        if let Some(c) = enc.filter(|_| !plain).and_then(|e| CMap::load(doc, e, w.is_some() || w2.is_some())) {
            self.vert = c.vert;
            self.coll = self.coll.or(c.coll);
            if !c.is_identity() {
                let text = (vec![0; 256], vec![[UNSET; 256]]);
                self.codes = Some(Box::new(Codes { cmap: c, text, far: HashMap::new() }));
            }
        }

        let (w, dw) = if self.vert {
            (w2, dw2.and_then(|d| lex::num(doc.resolve(lex::array(d).nth(1)?))).unwrap_or(-1000.0))
        } else {
            (w, dw.and_then(lex::num).unwrap_or(1000.0))
        };
        self.coll = self.coll.or_else(|| cmaps::ucs2(&tu[..tu.len().min(1024)]));
        // Text that nobody names is looked for in the collection if need be.
        let unknown = if self.coll.is_some() { LONG << 40 | LATE } else { pack16(0xfffd) };
        self.two.push([unknown | width(dw); 256]);
        if let Some(w) = w {
            self.wide_widths(doc, w, dw);
        }

        let mut some = false;
        let mut codes = self.codes.take();
        let work = cmap(tu, |c, p, s| {
            some = true;
            let t = if s.is_empty() { p } else { intern(s, &mut self.long) };
            match &mut codes {
                Some(m) => m.set(c, t),
                None => self.set_text(c, t),
            }
        });
        doc.spend(32 * work);
        let form = codes.as_ref().map_or(0, |c| c.cmap.form);
        self.codes = codes;
        if some || form != 0 {
            return;
        }
        if let Some(c) = self.coll {
            // Every glyph will need it: put it where it is found fast.
            let c = cmaps::collection(c);
            for (cid, &t) in c.text.iter().enumerate() {
                // An index into the long texts of the collection stays late.
                if t != 0 && t >> 40 != LONG {
                    self.set_text(cid as u32, t);
                }
            }
            return;
        }
        self.ask_program(doc, fd, gids);
    }

    /// /W, or for vertical writing /W2, where two more numbers per glyph say
    /// where to draw it.
    fn wide_widths(&mut self, doc: &Doc, w: &[u8], default: f32) {
        let more = if self.vert { 2 } else { 0 };
        let mut fuel = FUEL;
        let (hi, two) = (&mut self.hi, &mut self.two);
        let mut set = |c: usize, w: f32| {
            if c < 65536 {
                let s = slot(hi, two, c as u32);
                *s = *s & TEXT | width(w);
            }
        };
        let mut it = lex::array(w).map(|v| doc.resolve(v));
        while let (Some(a), Some(b)) = (it.next(), it.next()) {
            let a = lex::num(a).unwrap_or(0.0) as usize;
            if b.starts_with(b"[") {
                // The same long array may be named a thousand times.
                for (k, v) in lex::array(b).step_by(1 + more).enumerate().take(65536) {
                    if fuel == 0 {
                        return;
                    }
                    fuel -= 1;
                    set(a.saturating_add(k), lex::num(doc.resolve(v)).unwrap_or(default));
                }
            } else if let Some(v) = it.next().and_then(lex::num) {
                let z = (lex::num(b).unwrap_or(0.0) as usize).min(65535).min(a.saturating_add(fuel));
                fuel -= z.saturating_sub(a) ;
                for c in a..=z {
                    set(c, v);
                }
                for _ in 0..more {
                    it.next();
                }
            }
        }
    }

    /// No text mapping given: CID -> glyph id -> character via the font itself.
    fn ask_program(&mut self, doc: &Doc, fd: Option<&[u8]>, gids: Option<(u32, usize)>) {
        let [tt, cff] = gather(doc, fd.unwrap_or(b""), [b"FontFile2", b"FontFile3"]);
        let Some((n, _)) = tt.or(cff).and_then(|v| lex::reference(v, 0)) else { return };
        let mut b = Vec::new();
        doc.stream(n, &mut b, usize::MAX);
        // By glyph id; 0 is none.
        let mut text = vec![0u64];
        let mut work = 0;
        if b.first() == Some(&1) && tt.is_none() {
            let long = &mut self.long;
            cff_names(&b, |g, name| {
                work += 4;
                text.resize(g as usize + 1, 0);
                text[g as usize] = glyph(name, 0, name.len(), long);
            });
        } else {
            // Of several characters that share a glyph, the first one, but
            // rather a letter than its lookalike.
            let odd = |c: u32| matches!(c, 0..=31 | 0xa0 | 0xad | 0x2e80..=0x2fdf | 0xe000..=0xfaff | 0xfffd..=0xffff);
            let mut chars = Vec::new();
            truetype_cmap(&b, |g, c| {
                work += 1;
                let g = g as usize & 0xffff;
                if g >= chars.len() {
                    chars.resize(g + 1, 0);
                }
                if chars[g] == 0 || odd(chars[g]) && !odd(c) {
                    chars[g] = c;
                }
            });
            text.extend(chars.iter().skip(1).map(|&c| match char::from_u32(c) {
                Some(c) if c != '\0' => pack(c.encode_utf8(&mut [0; 4]).as_bytes()),
                _ => 0,
            }));
        }
        doc.spend(8 * work + 2 * text.len());
        let mut set = |cid: u32, g: usize| {
            if let Some(&t) = text.get(g).filter(|&&t| t != 0) {
                self.set_text(cid, t);
            }
        };
        match gids {
            Some((n, _)) => {
                b.clear();
                doc.stream(n, &mut b, usize::MAX);
                for (cid, g) in (0..65536).zip(b.chunks_exact(2)) {
                    set(cid, code(g) as usize);
                }
            }
            None => (0..text.len().min(65536)).for_each(|g| set(g as u32, g)),
        }
    }
}

/// Object numbers of the /FontFile (Type 1) and /FontFile3 (CFF).
fn font_file(doc: &Doc, desc: Option<&[u8]>) -> (Option<u32>, Option<u32>) {
    let [t1, cff] = gather(doc, desc.unwrap_or(b""), [b"FontFile", b"FontFile3"]);
    let file = |v: Option<&[u8]>| Some(lex::reference(v?, 0)?.0);
    (file(t1), file(cff))
}

/// The encoding inside the font program, over the default already in `t`.
fn built_in(doc: &Doc, file: (Option<u32>, Option<u32>), t: &mut Table, long: &mut Vec<Box<[u8]>>, b: &mut Vec<u8>) {
    if let Some(n) = file.0 {
        // Only the clear-text head matters: stop inflating after it.
        let head = doc.get(doc.obj(n), b"Length1").and_then(|b| lex::uint(b, 0));
        doc.stream(n, b, head.map_or(8192, |h| h.0));
        type1_encoding(b, t, long);
    } else if let Some(n) = file.1 {
        // Encoding, charset and names nearly always precede the glyphs.
        let default = *t;
        doc.stream(n, b, 1024);
        if cff_encoding(b, b.len() < 1024, t, long).is_none() {
            *t = default;
            b.clear();
            doc.stream(n, b, usize::MAX);
            let _ = cff_encoding(b, true, t, long);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(g: u64, long: &[Box<[u8]>]) -> String {
        let n = (g >> 40 & 255) as usize;
        let b = if n == 255 { long[g as u32 as usize].to_vec() } else { g.to_le_bytes()[..n].to_vec() };
        String::from_utf8(b).unwrap()
    }

    #[test]
    fn glyph_names() {
        for k in 0..AGL_TEXT.len() {
            let n = &AGL_NAMES[AGL_OFFS[k] as usize..AGL_OFFS[k + 1] as usize];
            let t = AGL_TEXT[k] as u64;
            assert_eq!(agl(n, 0, n.len()), Some(t & 0xff_ffff | t >> 24 << 40));
            let x = [n, b"~"].concat();
            assert_eq!(agl(&x, 0, x.len()), None);
        }
        for (n, want) in [("A", "A"), ("f_f_i", "ffi"), ("a.alt", "a"), ("uni20AC", "€"), ("u1D434", "𝐴"),
            ("nope", ""), ("", ""), (".notdef", ""), ("uniD800", ""), ("parenleftBig", "("), ("H9262", "μ"), ("Asmall", "a"), ("alpha_beta_gamma", "αβγ")] {
            let mut l = Vec::new();
            let g = glyph(n.as_bytes(), 0, n.len(), &mut l);
            assert_eq!(show(g, &l), want, "{n}");
        }
    }

    #[test]
    fn utf16_units() {
        for u in 0..=0xffffu16 {
            let mut s = String::new();
            utf16(&u.to_be_bytes(), &mut s);
            assert_eq!(pack16(u), pack(s.as_bytes()), "{u:x}");
        }
    }

    #[test]
    fn cmaps() {
        let b = b"1 beginbfchar <01> <0041> <0002><D835DC34> <3> <004100420043004400450046>\nendbfchar <09> <0041>\n\
            2 beginbfrange <10> <12> <0061> <20> <21> [<0078> <00790079>] <30> <31> <00660069> endbfrange";
        let mut v = Vec::new();
        cmap(b, |c, p, s| v.push((c, if s.is_empty() { show(p, &[]) } else { s.into() })));
        let want = [(1, "A"), (2, "𝐴"), (0x30, "ABCDEF"), (16, "a"), (17, "b"), (18, "c"), (32, "x"), (33, "yy"),
            (48, "fi"), (49, "fj")];
        assert!(v.iter().map(|(c, s)| (*c, s.as_str())).eq(want), "{v:?}");
    }

    #[test]
    fn hex_strings() {
        assert_eq!(short_hex(b"0aF1>", 0), Some((0x0af1, 4)));
        assert_eq!(short_hex(b"7f> <", 0), Some((0x7f, 2)));
        for bad in ["0 41>", "00 1>", "004 >", " 041>", "0 > <", "00410", "004"] {
            assert_eq!(short_hex(bad.as_bytes(), 0), None, "{bad}");
        }
    }

    #[test]
    fn difference_arrays() {
        let mut v = Vec::new();
        let b = b"[2/fi 33 /A/B%x\n(junk)/C 7 0 R/D";
        differences(b, |c, s, e| v.push((c, &b[s..e])));
        assert_eq!(v, [(2, &b"fi"[..]), (33, b"A"), (34, b"B"), (35, b"C"), (7, b"D")]);
    }
}
