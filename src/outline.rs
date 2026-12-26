//! The drawn shape of a glyph, from the font program inside the PDF.
//!
//! Some files do not say what a glyph means, and some say it wrongly. What it
//! looks like never lies. This reads TrueType, CFF and Type 1 outlines into
//! polygons; `shape` tells what they show.

use crate::doc::Doc;
use crate::font::{be, cff_index, cff_item, Index};
use crate::lex;
use crate::tables::CFF_STD;
use std::collections::HashMap;

/// Closed polygons, in units of the em.
pub type Outline = Vec<Vec<(f32, f32)>>;

pub struct Program {
    kind: Kind,
    /// Glyph names by code, for simple fonts with /Differences.
    names: HashMap<u16, Vec<u8>>,
    /// What the encoding says a code is, for the TrueType Unicode table.
    base: Option<&'static [u16; 256]>,
    wide: bool,
    cid_to_gid: Option<Vec<u8>>,
}

enum Kind {
    TrueType(TrueType),
    Cff(Cff),
    Type1(Type1),
}

impl Program {
    /// The program of the font dictionary `d`, if one is embedded.
    pub fn load(doc: &Doc, d: &[u8]) -> Option<Program> {
        let below = doc.get(d, b"DescendantFonts").and_then(|a| lex::array(a).next()).map(|x| doc.resolve(x));
        let top = below.unwrap_or(d);
        let desc = doc.get(top, b"FontDescriptor")?;
        let read = |k: &[u8]| {
            let (n, _) = lex::reference(lex::get(desc, k)?, 0)?;
            let mut b = Vec::new();
            doc.stream(n, &mut b, 1 << 25)?;
            Some(b)
        };
        let any = |b: Vec<u8>| -> Option<Kind> {
            // What is inside counts, not what the key promises.
            if b.starts_with(b"OTTO") {
                let (o, n) = sfnt(&b, b"CFF ")?;
                return Some(Kind::Cff(Cff::new(b.get(o..o + n)?.to_vec())?));
            }
            if b.starts_with(&[0, 1, 0, 0]) || b.starts_with(b"true") {
                return Some(Kind::TrueType(TrueType::new(b)?));
            }
            if b.starts_with(b"%!") || b.first() == Some(&0x80) {
                return Some(Kind::Type1(Type1::new(b)?));
            }
            Some(Kind::Cff(Cff::new(b)?))
        };
        let kind = [&b"FontFile2"[..], b"FontFile3", b"FontFile"].into_iter().find_map(|k| read(k).and_then(any))?;
        let mut names = HashMap::new();
        let mut base = None;
        if let Some(e) = doc.get(d, b"Encoding").filter(|_| below.is_none()) {
            let n = lex::name(e).or_else(|| doc.get(e, b"BaseEncoding").and_then(lex::name));
            base = match n {
                Some(b"WinAnsiEncoding") => Some(&crate::tables::WIN),
                Some(b"MacRomanEncoding") => Some(&crate::tables::MAC),
                Some(b"StandardEncoding") => Some(&crate::tables::STD),
                _ => None,
            };
            let mut code = 0u16;
            for x in doc.get(e, b"Differences").into_iter().flat_map(lex::array) {
                if let Some(n) = lex::name(x) {
                    names.insert(code, lex::plain_name(n));
                    code = code.wrapping_add(1);
                } else if let Some(n) = lex::num(doc.resolve(x)) {
                    code = n as u16;
                }
            }
        }
        let map = below.and_then(|b| lex::get(b, b"CIDToGIDMap")).and_then(|v| lex::reference(v, 0));
        let cid_to_gid = map.and_then(|(n, _)| {
            let mut b = Vec::new();
            doc.stream(n, &mut b, 1 << 18)?;
            Some(b)
        });
        Some(Program { kind, names, base, wide: below.is_some(), cid_to_gid })
    }

    /// The outline of the glyph with this code; empty for a blank.
    pub fn glyph(&self, code: u16) -> Option<Outline> {
        let name = self.names.get(&code).map(|n| &n[..]);
        match &self.kind {
            Kind::TrueType(t) => {
                let g = if self.wide {
                    match &self.cid_to_gid {
                        Some(m) => be(m, 2 * code as usize, 2)?,
                        None => code as usize,
                    }
                } else {
                    let said = name.and_then(text_of).or_else(|| self.base.map(|b| b[code as usize & 255] as u32).filter(|&u| u != 0));
                    t.gid(code, said)?
                };
                t.outline(g, 0, &mut 256)
            }
            Kind::Cff(c) => {
                let g = if self.wide {
                    match &self.cid_to_gid {
                        Some(m) => be(m, 2 * code as usize, 2)?,
                        None if c.cid => c.charset.iter().position(|&x| x == code)?,
                        None => code as usize,
                    }
                } else {
                    match name {
                        Some(n) => c.named(n)?,
                        None => match self.base.and_then(|b| char::from_u32(b[code as usize & 255] as u32)).filter(|&u| u != '\0') {
                            Some(u) => (0..c.charset.len()).find(|&g| text_of(c.name(g)) == Some(u as u32))?,
                            None => *c.encoding.get(&(code as u8))?,
                        },
                    }
                };
                c.outline(g)
            }
            Kind::Type1(t) => {
                let own;
                let n = match name {
                    Some(n) => n,
                    None => match self.base.and_then(|b| char::from_u32(b[code as usize & 255] as u32)).filter(|&u| u != '\0') {
                        Some(u) => {
                            own = t.glyphs.keys().find(|k| text_of(k) == Some(u as u32))?;
                            &own[..]
                        }
                        None => t.encoding.get(&(code as u8))?,
                    },
                };
                t.outline(n)
            }
        }
    }
}

/// The character a glyph name stands for, if it is a single one.
fn text_of(name: &[u8]) -> Option<u32> {
    let mut long = Vec::new();
    let g = crate::font::glyph(name, 0, name.len(), &mut long);
    let n = (g >> 40 & 255) as usize;
    if n == 0 || n > 5 {
        return None;
    }
    let b = g.to_le_bytes();
    let mut it = std::str::from_utf8(&b[..n]).ok()?.chars();
    let c = it.next()?;
    it.next().is_none().then_some(c as u32)
}

/// Collects segments into polygons.
#[derive(Default)]
struct Pen {
    out: Outline,
    x: f32,
    y: f32,
}
impl Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        (self.x, self.y) = (x, y);
        self.out.push(vec![(x, y)]);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        (self.x, self.y) = (x, y);
        if self.out.is_empty() {
            self.out.push(Vec::new());
        }
        if let Some(l) = self.out.last_mut() {
            l.push((x, y));
        }
    }
    fn curve_to(&mut self, a: (f32, f32), b: (f32, f32), c: (f32, f32)) {
        let p = (self.x, self.y);
        for k in 1..=6 {
            let t = k as f32 / 6.0;
            let s = 1.0 - t;
            let f = |p: f32, a: f32, b: f32, c: f32| s * s * s * p + 3.0 * s * s * t * a + 3.0 * s * t * t * b + t * t * t * c;
            self.line_to(f(p.0, a.0, b.0, c.0), f(p.1, a.1, b.1, c.1));
        }
    }
    fn by(&mut self, d: [f32; 6]) {
        let a = (self.x + d[0], self.y + d[1]);
        let b = (a.0 + d[2], a.1 + d[3]);
        self.curve_to(a, b, (b.0 + d[4], b.1 + d[5]));
    }
    fn scaled(self, s: f32) -> Outline {
        self.out.into_iter().filter(|p| p.len() > 2).map(|p| p.into_iter().map(|(x, y)| (x * s, y * s)).collect()).collect()
    }
}

// ---------------------------------------------------------------- TrueType

/// Offset and length of a table.
fn sfnt(b: &[u8], tag: &[u8; 4]) -> Option<(usize, usize)> {
    let k = (0..be(b, 4, 2)?).find(|k| b.get(12 + k * 16..16 + k * 16) == Some(tag))?;
    Some((be(b, 12 + k * 16 + 8, 4)?, be(b, 12 + k * 16 + 12, 4)?))
}

struct TrueType {
    b: Vec<u8>,
    loca: usize,
    glyf: usize,
    long: bool,
    em: f32,
    count: usize,
    /// (platform, encoding) -> code -> glyph, for the small tables of simple fonts.
    symbol: HashMap<u32, usize>,
    mac: HashMap<u32, usize>,
    unicode: HashMap<u32, usize>,
}

impl TrueType {
    fn new(b: Vec<u8>) -> Option<TrueType> {
        let head = sfnt(&b, b"head")?.0;
        let (loca, n) = sfnt(&b, b"loca")?;
        let glyf = sfnt(&b, b"glyf")?.0;
        let long = be(&b, head + 50, 2)? == 1;
        let em = be(&b, head + 18, 2)?.max(1) as f32;
        let count = (n / if long { 4 } else { 2 }).saturating_sub(1);
        let mut t = TrueType { b, loca, glyf, long, em, count, symbol: HashMap::new(), mac: HashMap::new(), unicode: HashMap::new() };
        t.maps();
        Some(t)
    }

    fn maps(&mut self) -> Option<()> {
        let b = &self.b;
        let base = sfnt(b, b"cmap")?.0;
        for k in 0..be(b, base + 2, 2)?.min(16) {
            let r = base + 4 + k * 8;
            let (p, e) = (be(b, r, 2)?, be(b, r + 2, 2)?);
            let s = base + be(b, r + 4, 4)?;
            let mut m = HashMap::new();
            match be(b, s, 2)? {
                0 => m.extend((0..256).filter_map(|c| Some((c as u32, be(b, s + 6 + c, 1)?)))),
                6 => {
                    let first = be(b, s + 6, 2)?;
                    m.extend((0..be(b, s + 8, 2)?).filter_map(|i| Some(((first + i) as u32, be(b, s + 10 + 2 * i, 2)?))));
                }
                4 => {
                    let n = be(b, s + 6, 2)? / 2;
                    let mut left = 70_000usize;
                    for q in 0..n {
                        let (Some(end), Some(start), Some(delta), Some(off)) =
                            (be(b, s + 14 + q * 2, 2), be(b, s + 16 + (n + q) * 2, 2), be(b, s + 16 + (2 * n + q) * 2, 2), be(b, s + 16 + (3 * n + q) * 2, 2))
                        else {
                            break;
                        };
                        if start > end || end - start > left {
                            break;
                        }
                        left -= end - start;
                        for c in start..=end.min(0xfffe) {
                            let g = if off == 0 {
                                c + delta
                            } else {
                                match be(b, s + 16 + (3 * n + q) * 2 + off + (c - start) * 2, 2) {
                                    Some(0) | None => continue,
                                    Some(g) => g + delta,
                                }
                            };
                            m.insert(c as u32, g & 0xffff);
                        }
                    }
                }
                _ => continue,
            }
            match (p, e) {
                (3, 0) => self.symbol = m,
                (1, _) => self.mac = m,
                (3, _) | (0, _) => self.unicode.extend(m),
                _ => {}
            }
        }
        Some(())
    }

    fn gid(&self, code: u16, said: Option<u32>) -> Option<usize> {
        let c = code as u32;
        let found = |m: &HashMap<u32, usize>, k: u32| m.get(&k).copied().filter(|&g| g != 0);
        said.and_then(|u| found(&self.unicode, u))
            .or_else(|| found(&self.symbol, c))
            .or_else(|| [0xf000, 0xf100, 0xf200].iter().find_map(|o| found(&self.symbol, o + c)))
            .or_else(|| found(&self.mac, c))
            .or_else(|| found(&self.unicode, c))
    }

    /// `parts`: how many more glyphs may be put together to make this one. A
    /// limit on depth is not enough, as each may be made of 32 others.
    fn outline(&self, g: usize, depth: usize, parts: &mut usize) -> Option<Outline> {
        let b = &self.b;
        if g >= self.count || depth > 5 || *parts == 0 {
            return None;
        }
        *parts -= 1;
        let at = |k: usize| if self.long { be(b, self.loca + 4 * k, 4) } else { be(b, self.loca + 2 * k, 2).map(|v| 2 * v) };
        let (from, to) = (self.glyf + at(g)?, self.glyf + at(g + 1)?);
        if to <= from {
            return Some(Vec::new());
        }
        let i16_at = |i: usize| be(b, i, 2).map(|v| v as u16 as i16);
        let n = i16_at(from)?;
        let mut i = from + 10;
        if n < 0 {
            let mut out = Vec::new();
            for _ in 0..32 {
                let (flags, g) = (be(b, i, 2)?, be(b, i + 2, 2)?);
                i += 4;
                let (dx, dy) = if flags & 1 != 0 {
                    i += 4;
                    (i16_at(i - 4)? as f32, i16_at(i - 2)? as f32)
                } else {
                    i += 2;
                    (*b.get(i - 2)? as i8 as f32, *b.get(i - 1)? as i8 as f32)
                };
                let mut f = || {
                    i += 2;
                    i16_at(i - 2).map(|v| v as f32 / 16384.0)
                };
                let m = if flags & 8 != 0 {
                    let s = f()?;
                    [s, 0.0, 0.0, s]
                } else if flags & 0x40 != 0 {
                    [f()?, 0.0, 0.0, f()?]
                } else if flags & 0x80 != 0 {
                    [f()?, f()?, f()?, f()?]
                } else {
                    [1.0, 0.0, 0.0, 1.0]
                };
                let (dx, dy) = if flags & 2 != 0 { (dx / self.em, dy / self.em) } else { (0.0, 0.0) };
                for p in self.outline(g, depth + 1, parts)? {
                    out.push(p.into_iter().map(|(x, y)| (x * m[0] + y * m[2] + dx, x * m[1] + y * m[3] + dy)).collect());
                }
                if flags & 0x20 == 0 {
                    break;
                }
            }
            return Some(out);
        }
        let n = n as usize;
        let ends: Vec<usize> = (0..n).map(|k| be(b, i + 2 * k, 2)).collect::<Option<_>>()?;
        i += 2 * n;
        i += 2 + be(b, i, 2)?;
        let total = ends.last().map_or(0, |e| e + 1);
        let mut flags = Vec::with_capacity(total);
        while flags.len() < total {
            let f = *b.get(i)?;
            i += 1;
            flags.push(f);
            if f & 8 != 0 {
                let r = *b.get(i)?;
                i += 1;
                flags.extend(std::iter::repeat_n(f, r as usize));
            }
        }
        flags.truncate(total);
        let mut axis = |short: u8, same: u8| -> Option<Vec<f32>> {
            let mut v = 0i32;
            flags
                .iter()
                .map(|f| {
                    if f & short != 0 {
                        let d = *b.get(i)? as i32;
                        i += 1;
                        v += if f & same != 0 { d } else { -d };
                    } else if f & same == 0 {
                        v += i16_at(i)? as i32;
                        i += 2;
                    }
                    Some(v as f32)
                })
                .collect()
        };
        let xs = axis(2, 16)?;
        let ys = axis(4, 32)?;
        let mut pen = Pen::default();
        let mut start = 0;
        for e in ends {
            if e < start || e >= total {
                break;
            }
            let n = e + 1 - start;
            let p = |k: usize| (xs[start + k % n], ys[start + k % n], flags[start + k % n] & 1 != 0);
            let mid = |a: (f32, f32, bool), b: (f32, f32, bool)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
            // Begin at a point on the curve, or between two that are off it.
            let first = (0..n).find(|&k| p(k).2);
            let (s, k0) = match first {
                Some(k) => ((p(k).0, p(k).1), k),
                None => (mid(p(0), p(n - 1)), n - 1),
            };
            pen.move_to(s.0, s.1);
            let mut k = 1;
            while k <= n {
                let a = p(k0 + k);
                if a.2 {
                    pen.line_to(a.0, a.1);
                } else {
                    let b = p(k0 + k + 1);
                    let end = if k == n { s } else if b.2 { (b.0, b.1) } else { mid(a, b) };
                    let (x, y) = (pen.x, pen.y);
                    let c = |p: f32, q: f32| p + (q - p) * 2.0 / 3.0;
                    pen.curve_to((c(x, a.0), c(y, a.1)), (c(end.0, a.0), c(end.1, a.1)), end);
                    k += b.2 as usize;
                }
                k += 1;
            }
            start = e + 1;
        }
        Some(pen.scaled(1.0 / self.em))
    }
}

// --------------------------------------------------------------------- CFF

struct Cff {
    b: Vec<u8>,
    chars: Index,
    global: Index,
    strings: Index,
    /// Local subroutines by font dictionary, and which one a glyph uses.
    local: Vec<Index>,
    select: Vec<u8>,
    charset: Vec<u16>,
    encoding: HashMap<u8, usize>,
    cid: bool,
    scale: f32,
}

const NONE: Index = (0, 0, 0, 0);

/// Operator -> operands. Two-byte operators are 1200 + second byte.
fn cff_dict(b: &[u8]) -> HashMap<u16, Vec<f32>> {
    let (mut out, mut st, mut i) = (HashMap::new(), Vec::new(), 0);
    let at = |k: usize| b.get(k).map_or(0, |&x| x as i32);
    while i < b.len() {
        let c = at(i);
        i += 1;
        match c {
            0..=21 => {
                let op = if c == 12 {
                    i += 1;
                    1200 + at(i - 1) as u16
                } else {
                    c as u16
                };
                out.insert(op, std::mem::take(&mut st));
            }
            28 => {
                st.push((at(i) << 8 | at(i + 1)) as i16 as f32);
                i += 2;
            }
            29 => {
                st.push((at(i) << 24 | at(i + 1) << 16 | at(i + 2) << 8 | at(i + 3)) as f32);
                i += 4;
            }
            30 => {
                let mut s = String::new();
                'real: while i < b.len() {
                    let v = at(i);
                    i += 1;
                    for d in [v >> 4, v & 15] {
                        match d {
                            0..=9 => s.push((b'0' + d as u8) as char),
                            10 => s.push('.'),
                            11 => s.push('E'),
                            12 => s.push_str("E-"),
                            14 => s.push('-'),
                            _ => break 'real,
                        }
                    }
                }
                st.push(s.parse().unwrap_or(0.0));
            }
            32..=246 => st.push((c - 139) as f32),
            247..=250 => {
                st.push(((c - 247) * 256 + at(i) + 108) as f32);
                i += 1;
            }
            251..=254 => {
                st.push((-(c - 251) * 256 - at(i) - 108) as f32);
                i += 1;
            }
            _ => {}
        }
    }
    out
}

impl Cff {
    fn new(b: Vec<u8>) -> Option<Cff> {
        let names = cff_index(&b, be(&b, 2, 1)?)?;
        let tops = cff_index(&b, names.3)?;
        let strings = cff_index(&b, tops.3)?;
        let global = cff_index(&b, strings.3)?;
        let top = cff_dict(cff_item(&b, tops, 0)?);
        let int = |d: &HashMap<u16, Vec<f32>>, k: u16| d.get(&k).and_then(|v| v.last()).map_or(0, |&v| v.max(0.0) as usize);
        let chars = cff_index(&b, int(&top, 17))?;
        let n = chars.0.min(65535);
        let cid = top.contains_key(&1230);
        let mut charset = vec![0u16];
        match int(&top, 15) {
            0..=2 => charset.extend(1..n.max(1) as u16),
            c => {
                let f = be(&b, c, 1)?;
                let mut p = c + 1;
                while charset.len() < n {
                    let Some(s) = be(&b, p, 2) else { break };
                    let left = match f {
                        0 => 0,
                        1 => be(&b, p + 2, 1)?,
                        _ => be(&b, p + 2, 2)?,
                    };
                    p += 2 + f.min(2);
                    charset.extend((s..=s + left).map(|v| v as u16));
                }
            }
        }
        let subrs = |d: &HashMap<u16, Vec<f32>>| -> Index {
            let Some(&[size, at]) = d.get(&18).map(|v| &v[..]) else { return NONE };
            let (size, at) = (size.max(0.0) as usize, at.max(0.0) as usize);
            let Some(p) = b.get(at..at.saturating_add(size)) else { return NONE };
            match int(&cff_dict(p), 19) {
                0 => NONE,
                o => cff_index(&b, at + o).unwrap_or(NONE),
            }
        };
        let (mut local, mut select) = (Vec::new(), Vec::new());
        let mut scale = top.get(&1207).and_then(|m| m.first()).copied().unwrap_or(0.001);
        if cid {
            let fds = cff_index(&b, int(&top, 1236))?;
            for k in 0..fds.0.min(256) {
                let d = cff_dict(cff_item(&b, fds, k)?);
                if !top.contains_key(&1207) {
                    scale = d.get(&1207).and_then(|m| m.first()).copied().unwrap_or(0.001);
                }
                local.push(subrs(&d));
            }
            let s = int(&top, 1237);
            if be(&b, s, 1)? == 0 {
                select = b.get(s + 1..s + 1 + n)?.to_vec();
            } else {
                for r in 0..be(&b, s + 1, 2)? {
                    let (fd, to) = (be(&b, s + 5 + 3 * r, 1)?, be(&b, s + 6 + 3 * r, 2)?);
                    select.resize(to.min(n).max(select.len()), fd as u8);
                }
            }
        } else {
            local.push(subrs(&top));
        }
        if scale == 0.0 {
            scale = 0.001;
        }
        let mut c = Cff { b, chars, global, strings, local, select, charset, encoding: HashMap::new(), cid, scale };
        c.read_encoding(int(&top, 16));
        Some(c)
    }

    fn read_encoding(&mut self, at: usize) -> Option<()> {
        if at <= 1 {
            let mut by_text = HashMap::new();
            for g in 1..self.charset.len() {
                if let Some(u) = text_of(self.name(g)) {
                    by_text.entry(u).or_insert(g);
                }
            }
            self.encoding = (0..=255u8).filter_map(|c| Some((c, *by_text.get(&(crate::tables::STD[c as usize] as u32))?))).collect();
            return Some(());
        }
        let b = &self.b;
        let (f, n) = (be(b, at, 1)?, be(b, at + 1, 1)?);
        let mut g = 1;
        let mut p = at + 2;
        for _ in 0..n {
            let (c, left) = if f & 127 == 0 { (be(b, p, 1)?, 0) } else { (be(b, p, 1)?, be(b, p + 1, 1)?) };
            p += 1 + (f & 127 != 0) as usize;
            for c in c..=c + left {
                self.encoding.insert(c as u8, g);
                g += 1;
            }
        }
        if f & 128 != 0 {
            for k in 0..be(b, p, 1)? {
                let (c, sid) = (be(b, p + 1 + 3 * k, 1)?, be(b, p + 2 + 3 * k, 2)?);
                if let Some(g) = self.charset.iter().position(|&s| s as usize == sid) {
                    self.encoding.insert(c as u8, g);
                }
            }
        }
        Some(())
    }

    fn name(&self, g: usize) -> &[u8] {
        let sid = self.charset.get(g).copied().unwrap_or(0) as usize;
        match CFF_STD.get(sid) {
            Some(s) => s.as_bytes(),
            None => cff_item(&self.b, self.strings, sid - CFF_STD.len()).unwrap_or(b""),
        }
    }
    fn named(&self, n: &[u8]) -> Option<usize> {
        (0..self.charset.len()).find(|&g| self.name(g) == n)
    }

    fn outline(&self, g: usize) -> Option<Outline> {
        let code = cff_item(&self.b, self.chars, g)?;
        let local = *self.local.get(self.select.get(g).copied().unwrap_or(0) as usize).unwrap_or(&NONE);
        let mut r = Type2 { font: self, local, pen: Pen::default(), st: Vec::new(), hints: 0, first: true, steps: 0 };
        r.run(code, 0)?;
        Some(r.pen.scaled(self.scale))
    }
}

struct Type2<'a> {
    font: &'a Cff,
    local: Index,
    pen: Pen,
    st: Vec<f32>,
    hints: usize,
    first: bool,
    steps: usize,
}

impl Type2<'_> {
    /// Drops the width that may come before the first operands.
    fn width(&mut self, odd: bool) {
        if std::mem::take(&mut self.first) && odd && !self.st.is_empty() {
            self.st.remove(0);
        }
    }

    /// None: broken; Some(true): the glyph is finished.
    fn run(&mut self, c: &[u8], depth: usize) -> Option<bool> {
        let mut i = 0;
        while i < c.len() {
            self.steps += 1;
            if self.steps > 100_000 || self.st.len() > 200 || depth > 10 {
                return None;
            }
            let v = c[i] as i32;
            let at = |k: usize| c.get(i + k).map_or(0, |&x| x as i32);
            match v {
                28 => {
                    self.st.push((at(1) << 8 | at(2)) as i16 as f32);
                    i += 3;
                    continue;
                }
                32..=246 => {
                    self.st.push((v - 139) as f32);
                    i += 1;
                    continue;
                }
                247..=250 => {
                    self.st.push(((v - 247) * 256 + at(1) + 108) as f32);
                    i += 2;
                    continue;
                }
                251..=254 => {
                    self.st.push((-(v - 251) * 256 - at(1) - 108) as f32);
                    i += 2;
                    continue;
                }
                255 => {
                    self.st.push((at(1) << 24 | at(2) << 16 | at(3) << 8 | at(4)) as f32 / 65536.0);
                    i += 5;
                    continue;
                }
                _ => {}
            }
            i += 1;
            let (x, y) = (self.pen.x, self.pen.y);
            match v {
                1 | 3 | 18 | 23 => {
                    self.width(self.st.len() % 2 == 1);
                    self.hints += self.st.len() / 2;
                }
                19 | 20 => {
                    self.width(self.st.len() % 2 == 1);
                    self.hints += self.st.len() / 2;
                    i += self.hints.div_ceil(8);
                }
                21 => {
                    self.width(self.st.len() > 2);
                    let &[dx, dy, ..] = &self.st[..] else { return None };
                    self.pen.move_to(x + dx, y + dy);
                }
                22 => {
                    self.width(self.st.len() > 1);
                    self.pen.move_to(x + self.st.first()?, y);
                }
                4 => {
                    self.width(self.st.len() > 1);
                    self.pen.move_to(x, y + self.st.first()?);
                }
                5 => {
                    for d in self.st.chunks_exact(2) {
                        self.pen.line_to(self.pen.x + d[0], self.pen.y + d[1]);
                    }
                }
                6 | 7 => {
                    for (k, &d) in self.st.iter().enumerate() {
                        let (dx, dy) = if (k % 2 == 0) == (v == 6) { (d, 0.0) } else { (0.0, d) };
                        self.pen.line_to(self.pen.x + dx, self.pen.y + dy);
                    }
                }
                8 => self.st.chunks_exact(6).for_each(|d| self.pen.by(d.try_into().unwrap())),
                24 => {
                    let n = self.st.len().checked_sub(2)?;
                    self.st[..n].chunks_exact(6).for_each(|d| self.pen.by(d.try_into().unwrap()));
                    self.pen.line_to(self.pen.x + self.st[n], self.pen.y + self.st[n + 1]);
                }
                25 => {
                    let n = self.st.len().checked_sub(6)?;
                    for d in self.st[..n].chunks_exact(2) {
                        self.pen.line_to(self.pen.x + d[0], self.pen.y + d[1]);
                    }
                    self.pen.by(self.st[n..].try_into().unwrap());
                }
                26 | 27 => {
                    let odd = self.st.len() % 4;
                    let mut e = if odd == 1 { self.st[0] } else { 0.0 };
                    for d in self.st[odd.min(1)..].chunks_exact(4) {
                        let e = std::mem::take(&mut e);
                        self.pen.by(if v == 26 { [e, d[0], d[1], d[2], 0.0, d[3]] } else { [d[0], e, d[1], d[2], d[3], 0.0] });
                    }
                }
                30 | 31 => {
                    let mut across = v == 31;
                    let mut s = &self.st[..];
                    while s.len() >= 4 {
                        let last = if s.len() == 5 { s[4] } else { 0.0 };
                        self.pen.by(if across { [s[0], 0.0, s[1], s[2], last, s[3]] } else { [0.0, s[0], s[1], s[2], s[3], last] });
                        across = !across;
                        s = &s[4..];
                    }
                }
                10 | 29 => {
                    let subs = if v == 10 { self.local } else { self.font.global };
                    let bias = if subs.0 < 1240 { 107 } else if subs.0 < 33900 { 1131 } else { 32768 };
                    let k = self.st.pop()? as i32 + bias;
                    let font = self.font;
                    if self.run(cff_item(&font.b, subs, usize::try_from(k).ok()?)?, depth + 1)? {
                        return Some(true);
                    }
                    continue; // the operands stay
                }
                11 => return Some(false),
                14 => return Some(true),
                12 => {
                    let op = *c.get(i)?;
                    i += 1;
                    let s = std::mem::take(&mut self.st);
                    let g = |k: usize| s.get(k).copied().unwrap_or(0.0);
                    match op {
                        34 => {
                            self.pen.by([g(0), 0.0, g(1), g(2), g(3), 0.0]);
                            self.pen.by([g(4), 0.0, g(5), -g(2), g(6), 0.0]);
                        }
                        35 => {
                            self.pen.by([g(0), g(1), g(2), g(3), g(4), g(5)]);
                            self.pen.by([g(6), g(7), g(8), g(9), g(10), g(11)]);
                        }
                        36 => {
                            self.pen.by([g(0), g(1), g(2), g(3), g(4), 0.0]);
                            self.pen.by([g(5), 0.0, g(6), g(7), g(8), -(g(1) + g(3) + g(7))]);
                        }
                        37 => {
                            let (dx, dy) = (g(0) + g(2) + g(4) + g(6) + g(8), g(1) + g(3) + g(5) + g(7) + g(9));
                            self.pen.by([g(0), g(1), g(2), g(3), g(4), g(5)]);
                            let (ex, ey) = if dx.abs() > dy.abs() { (g(10), -dy) } else { (-dx, g(10)) };
                            self.pen.by([g(6), g(7), g(8), g(9), ex, ey]);
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
            self.st.clear();
        }
        Some(false)
    }
}

// ------------------------------------------------------------------ Type 1

struct Type1 {
    glyphs: HashMap<Vec<u8>, Vec<u8>>,
    subrs: Vec<Vec<u8>>,
    encoding: HashMap<u8, Vec<u8>>,
    scale: f32,
}

fn decrypt(b: &[u8], mut key: u16, skip: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len());
    for &c in b {
        out.push(c ^ (key >> 8) as u8);
        key = (c as u16).wrapping_add(key).wrapping_mul(52845).wrapping_add(22719);
    }
    out.drain(..skip.min(out.len()));
    out
}

impl Type1 {
    fn new(mut b: Vec<u8>) -> Option<Type1> {
        // The PC form cuts the file into marked pieces.
        if b.first() == Some(&0x80) {
            let (mut o, mut i) = (Vec::new(), 0);
            while b.get(i) == Some(&0x80) && matches!(b.get(i + 1), Some(1 | 2)) {
                let n = u32::from_le_bytes(b.get(i + 2..i + 6)?.try_into().ok()?) as usize;
                o.extend_from_slice(b.get(i + 6..(i + 6).checked_add(n)?.min(b.len()))?);
                i += 6 + n;
            }
            b = o;
        }
        let e = lex::find(&b, b"eexec", 0)?;
        let head = &b[..e];
        let mut p = e + 5;
        while b.get(p).is_some_and(|c| matches!(c, b' ' | b'\r' | b'\n' | b'\t')) {
            p += 1;
        }
        let body = &b[p..];
        let hex = body.len() >= 8 && body[..8].iter().all(|c| c.is_ascii_hexdigit() || lex::is_ws(*c));
        let plain = if hex {
            let mut d = Vec::new();
            lex::hex(body, &mut d);
            decrypt(&d, 55665, 4)
        } else {
            decrypt(body, 55665, 4)
        };
        let after = |h: &[u8], k: &[u8]| -> Option<f32> {
            let i = lex::find(h, k, 0)? + k.len();
            let s = h[i..].iter().position(|c| c.is_ascii_digit() || matches!(c, b'-' | b'.'))?;
            lex::num(&h[i + s..])
        };
        let scale = after(head, b"/FontMatrix").filter(|&v| v > 0.0).unwrap_or(0.001);
        let skip = after(&plain, b"/lenIV").map_or(4, |v| v.max(0.0) as usize);
        let mut t = Type1 { glyphs: HashMap::new(), subrs: Vec::new(), encoding: HashMap::new(), scale };
        // Encoding: "dup 65 /A put".
        let enc = lex::find(head, b"/Encoding", 0).unwrap_or(head.len());
        let mut i = enc;
        while let Some(k) = lex::find(head, b"dup ", i) {
            i = k + 4;
            if let Some((c, e)) = lex::uint(head, lex::ws(head, i)) {
                if let Some(n) = lex::name(&head[e..]) {
                    t.encoding.insert(c as u8, n.to_vec());
                }
            }
        }
        if t.encoding.is_empty() {
            for c in 0..=255u8 {
                if let Some(ch) = char::from_u32(crate::tables::STD[c as usize] as u32).filter(|&u| u != '\0') {
                    // Found again by meaning when the glyphs are known.
                    t.encoding.insert(c, ch.to_string().into_bytes());
                }
            }
        }
        // "dup 5 23 RD <23 bytes> NP" and "/A 120 RD <120 bytes> ND".
        let chars = lex::find(&plain, b"/CharStrings", 0)?;
        let data = |at: usize| -> Option<(usize, usize)> {
            let (n, e) = lex::uint(&plain, lex::ws(&plain, at))?;
            let word = lex::ws(&plain, e);
            let s = lex::token_end(&plain, word + 1) + 1;
            let end = s.checked_add(n)?;
            (end <= plain.len()).then_some((s, end))
        };
        let mut i = lex::find(&plain, b"/Subrs", 0).unwrap_or(chars);
        while i < chars {
            let Some(k) = lex::find(&plain[..chars], b"dup ", i) else { break };
            let Some((n, e)) = lex::uint(&plain, k + 4) else {
                i = k + 4;
                continue;
            };
            let Some((s, z)) = data(e) else { break };
            if n < 65536 {
                if t.subrs.len() <= n {
                    t.subrs.resize(n + 1, Vec::new());
                }
                t.subrs[n] = decrypt(&plain[s..z], 4330, skip);
            }
            i = z;
        }
        let mut i = chars + 12;
        while let Some(k) = plain[i.min(plain.len())..].iter().position(|&c| c == b'/').map(|k| i + k) {
            let e = lex::token_end(&plain, k + 1);
            match data(e) {
                Some((s, z)) => {
                    t.glyphs.insert(plain[k + 1..e].to_vec(), decrypt(&plain[s..z], 4330, skip));
                    i = z;
                }
                None => i = e,
            }
        }
        if t.glyphs.is_empty() {
            return None;
        }
        let known: HashMap<u32, Vec<u8>> = t.glyphs.keys().filter_map(|k| Some((text_of(k)?, k.clone()))).collect();
        for n in t.encoding.values_mut() {
            if !t.glyphs.contains_key(n) {
                let u = std::str::from_utf8(n).ok().and_then(|s| s.chars().next());
                if let Some(k) = u.filter(|c| c.len_utf8() == n.len()).and_then(|c| known.get(&(c as u32))) {
                    *n = k.clone();
                }
            }
        }
        Some(t)
    }

    fn outline(&self, name: &[u8]) -> Option<Outline> {
        let mut r = Run1 { font: self, pen: Pen::default(), st: Vec::new(), ps: Vec::new(), flex: None, steps: 0, left: 0.0 };
        r.run(self.glyphs.get(name)?, 0)?;
        Some(r.pen.scaled(self.scale))
    }
}

struct Run1<'a> {
    font: &'a Type1,
    pen: Pen,
    st: Vec<f32>,
    ps: Vec<f32>,
    /// The points of a flex being collected.
    flex: Option<Vec<(f32, f32)>>,
    steps: usize,
    left: f32,
}

impl Run1<'_> {
    fn step(&mut self, dx: f32, dy: f32) {
        let (x, y) = (self.pen.x + dx, self.pen.y + dy);
        match &mut self.flex {
            Some(f) => {
                f.push((x, y));
                (self.pen.x, self.pen.y) = (x, y);
            }
            None => self.pen.move_to(x, y),
        }
    }

    fn run(&mut self, c: &[u8], depth: usize) -> Option<bool> {
        let mut i = 0;
        while i < c.len() {
            self.steps += 1;
            if self.steps > 100_000 || self.st.len() > 200 || depth > 10 {
                return None;
            }
            let v = c[i] as i32;
            let at = |k: usize| c.get(i + k).map_or(0, |&x| x as i32);
            let (n, used) = match v {
                32..=246 => (v - 139, 1),
                247..=250 => ((v - 247) * 256 + at(1) + 108, 2),
                251..=254 => (-(v - 251) * 256 - at(1) - 108, 2),
                255 => (at(1) << 24 | at(2) << 16 | at(3) << 8 | at(4), 5),
                _ => (0, 0),
            };
            if used > 0 {
                self.st.push(n as f32);
                i += used;
                continue;
            }
            i += 1;
            let s = |k: usize| self.st.get(k).copied().unwrap_or(0.0);
            let (x, y) = (self.pen.x, self.pen.y);
            match v {
                13 => {
                    self.left = s(0);
                    (self.pen.x, self.pen.y) = (s(0), 0.0);
                }
                21 => self.step(s(0), s(1)),
                22 => self.step(s(0), 0.0),
                4 => self.step(0.0, s(0)),
                5 => self.pen.line_to(x + s(0), y + s(1)),
                6 => self.pen.line_to(x + s(0), y),
                7 => self.pen.line_to(x, y + s(0)),
                8 => self.pen.by([s(0), s(1), s(2), s(3), s(4), s(5)]),
                30 => self.pen.by([0.0, s(0), s(1), s(2), s(3), 0.0]),
                31 => self.pen.by([s(0), 0.0, s(1), s(2), 0.0, s(3)]),
                10 => {
                    let k = self.st.pop()?;
                    let font = self.font;
                    if self.run(font.subrs.get(k.max(0.0) as usize)?, depth + 1)? {
                        return Some(true);
                    }
                    continue;
                }
                11 => return Some(false),
                14 => return Some(true),
                12 => {
                    let op = *c.get(i)?;
                    i += 1;
                    match op {
                        12 => {
                            let (b, a) = (self.st.pop()?, self.st.pop()?);
                            self.st.push(a / b);
                            continue;
                        }
                        16 => {
                            let (o, n) = (self.st.pop()? as i32, self.st.pop()?.max(0.0) as usize);
                            let from = self.st.len().checked_sub(n)?;
                            let a = self.st.split_off(from);
                            self.ps.clear();
                            match o {
                                1 => self.flex = Some(Vec::new()),
                                2 => {}
                                0 => {
                                    let f = self.flex.take()?;
                                    if let [_, a, b, c, d, e, g] = f[..] {
                                        // The first point is only a reference.
                                        let start = self.pen.out.last().and_then(|l| l.last()).copied()?;
                                        (self.pen.x, self.pen.y) = start;
                                        self.pen.curve_to(a, b, c);
                                        self.pen.curve_to(d, e, g);
                                    }
                                    self.ps = vec![self.pen.y, self.pen.x];
                                }
                                3 => self.ps.push(3.0),
                                _ => self.ps = a.into_iter().rev().collect(),
                            }
                            continue;
                        }
                        17 => {
                            let v = self.ps.pop().unwrap_or(0.0);
                            self.st.push(v);
                            continue;
                        }
                        33 => (self.pen.x, self.pen.y) = (s(0), s(1)),
                        7 => {
                            self.left = s(0);
                            (self.pen.x, self.pen.y) = (s(0), s(1));
                        }
                        6 => {
                            // An accented letter made of two others.
                            let (shift, dy, base, accent) = (self.left + s(1) - s(0), s(2), s(3), s(4));
                            let part = |code: f32| -> Option<Outline> {
                                let u = crate::tables::STD[code as usize & 255] as u32;
                                let n = self.font.glyphs.keys().find(|k| text_of(k) == Some(u))?;
                                if depth > 0 {
                                    return None;
                                }
                                let mut r = Run1 { font: self.font, pen: Pen::default(), st: Vec::new(), ps: Vec::new(), flex: None, steps: 0, left: 0.0 };
                                r.run(&self.font.glyphs[n], 1)?;
                                Some(r.pen.out)
                            };
                            let mut out = part(base)?;
                            out.extend(part(accent)?.into_iter().map(|p| p.into_iter().map(|(x, y)| (x + shift, y + dy)).collect()));
                            self.pen.out = out;
                            return Some(true);
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
            self.st.clear();
        }
        Some(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encrypt(b: &[u8], mut key: u16) -> Vec<u8> {
        let one = |&c: &u8| {
            let v = c ^ (key >> 8) as u8;
            key = (v as u16).wrapping_add(key).wrapping_mul(52845).wrapping_add(22719);
            v
        };
        b.iter().map(one).collect()
    }

    /// A length of 2^64 - 1 is what `uint` makes of too many digits: the end
    /// must not come before the start.
    #[test]
    fn type1_lengths() {
        for (n, glyphs) in [("3", 1), ("18446744073709551615", 0), ("99999999999999999999999", 0), ("4000", 0)] {
            let body = format!("xxxx/CharStrings 1 dict dup begin\n/A {n} RD abc ND end");
            let font = [&b"%!PS\n/Encoding 256 array\ndup 65 /A put\nreadonly def\ncurrentfile eexec "[..], &encrypt(body.as_bytes(), 55665)].concat();
            assert_eq!(Type1::new(font).map_or(0, |t| t.glyphs.len()), glyphs, "{n}");
        }
    }
}

// -------------------------------------------------------------- the picture

/// Side of the little picture a glyph is recognised from.
pub const SIDE: usize = 24;
/// Numbers that go with the picture: where it stands and how large it is.
pub const EXTRA: usize = 6;

/// Box of an outline: x0, y0, x1, y1.
pub fn bounds(o: &Outline) -> Option<[f32; 4]> {
    let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for &(x, y) in o.iter().flatten() {
        b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
    }
    (b[0] <= b[2] && b.iter().all(|v| v.is_finite() && v.abs() < 20.0)).then_some(b)
}

/// The glyph drawn to fill a square (proportions kept), 0 to 1 per cell, and
/// then: left, bottom, width, height, filled share, advance width.
pub fn picture(o: &Outline, advance: f32) -> Option<Vec<f32>> {
    const FINE: usize = 4;
    const N: usize = SIDE * FINE;
    let b = bounds(o)?;
    let (w, h) = (b[2] - b[0], b[3] - b[1]);
    let side = w.max(h).max(1e-4);
    let (ox, oy) = (b[0] - (side - w) / 2.0, b[1] - (side - h) / 2.0);
    let mut px = vec![0f32; SIDE * SIDE + EXTRA];
    let mut cross: Vec<(f32, i32)> = Vec::new();
    for row in 0..N {
        let y = oy + side * (1.0 - (row as f32 + 0.5) / N as f32);
        cross.clear();
        for p in o {
            let mut a = p[p.len() - 1];
            for &c in p {
                if (a.1 <= y) != (c.1 <= y) {
                    let x = a.0 + (y - a.1) / (c.1 - a.1) * (c.0 - a.0);
                    cross.push(((x - ox) / side * N as f32, if c.1 > a.1 { 1 } else { -1 }));
                }
                a = c;
            }
        }
        cross.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut wind = 0;
        for k in 0..cross.len() {
            wind += cross[k].1;
            if wind != 0 && k + 1 < cross.len() {
                let (from, to) = ((cross[k].0 + 0.5).max(0.0) as usize, ((cross[k + 1].0 + 0.5).max(0.0) as usize).min(N));
                for x in from..to {
                    px[row / FINE * SIDE + x / FINE] += 1.0 / (FINE * FINE) as f32;
                }
            }
        }
    }
    let ink = px[..SIDE * SIDE].iter().sum::<f32>() / (SIDE * SIDE) as f32;
    px[SIDE * SIDE..].copy_from_slice(&[b[0], b[1], w, h, ink, advance]);
    Some(px)
}
