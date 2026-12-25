//! CMaps other than Identity: how the strings of a composite font fall into
//! codes of 1 to 4 bytes, which CID a code stands for, and what character a
//! CID of Adobe's collections is.
//!
//! The predefined ones are packed in data/cmaps.bin (see tools/gen_cmaps.py)
//! and unpacked when a file first asks for one; each stays for the process.

use crate::doc::Doc;
use crate::font::{intern, pack};
use crate::inflate::Inflater;
use crate::lex;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::OnceLock;

#[path = "cmap_index.rs"]
mod index;
use index::{CMAPS, COLLECTIONS};

static DATA: &[u8] = include_bytes!("../data/cmaps.bin");

/// Codes of so many bytes from the first to the second, byte by byte.
type Space = (u8, u32, u32);

/// A predefined CMap.
pub struct E {
    name: &'static [u8],
    coll: u8,
    /// 0: codes are what they are; else 1 UTF-16, 2 UTF-8, 3 UTF-32.
    form: u8,
    vert: bool,
    /// The CMap this one is a difference to, or 255.
    base: u8,
    at: (usize, usize),
    space: &'static [Space],
}

/// Code -> CID in pages of 256; 0 where there is none.
#[derive(Clone)]
pub struct Map {
    one: [u16; 256],
    /// For two bytes: first byte -> page; page 0 is empty.
    hi: [u16; 256],
    /// For more: (number of bytes, all but the last byte) -> page.
    far: HashMap<(u8, u32), u16>,
    pages: Vec<[u16; 256]>,
}

/// More pages than any real CMap has.
const MAX_PAGES: usize = 1 << 14;

impl Map {
    fn new() -> Map {
        Map { one: [0; 256], hi: [0; 256], far: HashMap::new(), pages: vec![[0; 256]] }
    }
    fn set(&mut self, n: u8, code: u32, cid: u16) {
        if n == 1 {
            self.one[code as usize & 255] = cid;
            return;
        }
        let new = self.pages.len() as u16;
        let p = match n {
            2 => &mut self.hi[code as usize >> 8 & 255],
            _ if new as usize >= MAX_PAGES => return,
            _ => self.far.entry((n, code >> 8)).or_insert(0),
        };
        if *p == 0 {
            *p = new;
            self.pages.push([0; 256]);
        }
        self.pages[*p as usize][code as usize & 255] = cid;
    }
    #[inline]
    fn get(&self, n: u8, code: u32) -> u16 {
        let p = match n {
            1 => return self.one[code as usize & 255],
            2 => self.hi[code as usize >> 8 & 255],
            _ => self.far.get(&(n, code >> 8)).copied().unwrap_or(0),
        };
        self.pages[p as usize][code as usize & 255]
    }
}

/// Characters are filed as codes of two bytes, or else of four.
fn char_key(c: u32) -> (u8, u32) {
    (if c < 0x10000 { 2 } else { 4 }, c)
}

fn varint(b: &mut &[u8]) -> u32 {
    let (mut v, mut s) = (0, 0);
    while let Some((&c, rest)) = b.split_first() {
        *b = rest;
        v |= ((c & 127) as u32) << s;
        s += 7;
        if c < 128 || s > 28 {
            break;
        }
    }
    v
}

fn unpack(at: (usize, usize)) -> Vec<u8> {
    let mut v = Vec::with_capacity(1 << 17);
    let _ = Inflater::new().raw(&DATA[at.0..at.0 + at.1], &mut v, usize::MAX, None);
    v
}
/// The four columns of a blob.
fn columns(b: &[u8]) -> [&[u8]; 4] {
    let mut b = b;
    std::array::from_fn(|_| {
        let n = varint(&mut b) as usize;
        let (a, z) = b.split_at(n.min(b.len()));
        b = z;
        a
    })
}
/// `f(key, value)` for `runs` runs from the columns.
fn runs(c: &mut [&[u8]; 4], runs: u32, value: &mut u32, mut f: impl FnMut(u32, u32)) {
    let mut key = 0u32;
    for _ in 0..runs {
        let n = varint(&mut c[0]) + 1;
        key = key.wrapping_add(varint(&mut c[1]));
        let d = varint(&mut c[2]);
        *value = value.wrapping_add(d >> 1 ^ (d & 1).wrapping_neg());
        for _ in 0..n {
            f(key, *value);
            key = key.wrapping_add(1);
            *value = value.wrapping_add(1);
        }
    }
}

fn map(k: usize) -> &'static Map {
    // Boxed, or the program file would hold 160 KB of nothing.
    static MAPS: [OnceLock<Box<Map>>; CMAPS.len()] = [const { OnceLock::new() }; CMAPS.len()];
    MAPS[k].get_or_init(|| {
        let e = &CMAPS[k];
        let mut m = if e.base == 255 { Map::new() } else { map(e.base as usize).clone() };
        let b = unpack(e.at);
        let mut c = columns(&b);
        let mut last = 0;
        for n in 1..=4 {
            let count = varint(&mut c[3]);
            runs(&mut c, count, &mut last, |code, cid| {
                let (n, code) = if e.form != 0 { char_key(code) } else { (n, code) };
                m.set(n, code, cid as u16);
            });
        }
        Box::new(m)
    })
}

/// Text of the CIDs of a character collection, packed as in font.rs.
pub struct Collection {
    pub text: Vec<u64>,
    pub long: Vec<Box<[u8]>>,
}

/// Number of the collection with this /Ordering.
pub fn ordering(name: &[u8]) -> Option<u8> {
    COLLECTIONS.iter().position(|c| c.0 == name).map(|k| k as u8)
}

pub fn collection(k: u8) -> &'static Collection {
    static ALL: [OnceLock<Collection>; COLLECTIONS.len()] = [const { OnceLock::new() }; COLLECTIONS.len()];
    ALL[k as usize].get_or_init(|| {
        let (_, count, at) = COLLECTIONS[k as usize];
        let (mut text, mut long) = (vec![0; count], Vec::new());
        let b = unpack(at);
        let mut c = columns(&b);
        let n = varint(&mut c[3]);
        runs(&mut c, n, &mut 0, |cid, u| {
            if let (Some(t), Some(u)) = (text.get_mut(cid as usize), char::from_u32(u)) {
                *t = pack(u.encode_utf8(&mut [0; 4]).as_bytes());
            }
        });
        let (mut b, mut cid) = (c[3], 0);
        while !b.is_empty() {
            cid += varint(&mut b) as usize;
            let n = varint(&mut b) as usize;
            let (s, rest) = b.split_at(n.min(b.len()));
            b = rest;
            if let (Some(t), Ok(s)) = (text.get_mut(cid), std::str::from_utf8(s)) {
                *t = intern(s, &mut long);
            }
        }
        Collection { text, long }
    })
}

/// The /Encoding of a composite font.
pub struct CMap {
    space: Cow<'static, [Space]>,
    /// First byte -> length of the code; 0: the other bytes decide.
    first: [u8; 256],
    pub form: u8,
    pub vert: bool,
    pub coll: Option<u8>,
    /// None: the CID is the code.
    map: Option<Cow<'static, Map>>,
}

/// What reading an embedded CMap may cost: codes assigned.
type Fuel = u32;
const FUEL: Fuel = 1 << 20;

impl CMap {
    fn identity(vert: bool) -> CMap {
        CMap { space: Cow::Borrowed(&[(2, 0, 0xffff)]), first: [2; 256], form: 0, vert, coll: None, map: None }
    }

    /// About how many bytes it takes beside the predefined ones.
    pub fn memory(&self) -> usize {
        match &self.map {
            Some(Cow::Owned(m)) => 1024 + 512 * m.pages.len() + 12 * m.far.capacity(),
            _ => 0,
        }
    }

    /// What `next` costs per byte, in units of `Doc::spend`, beyond the usual.
    pub fn cost(&self) -> usize {
        if self.space.len() > 8 && self.first.contains(&0) { self.space.len() } else { 0 }
    }

    /// Is this Identity, the case that needs no CMap at all?
    pub fn is_identity(&self) -> bool {
        self.map.is_none() && self.form == 0 && *self.space == [(2, 0, 0xffff)]
    }

    /// `widths`: do the CIDs matter even if codes are characters already?
    fn predefined(name: &[u8], widths: bool) -> Option<CMap> {
        if let b"Identity-H" | b"Identity-V" = name {
            return Some(CMap::identity(name.ends_with(b"V")));
        }
        let k = CMAPS.iter().position(|e| e.name == name)?;
        let e = &CMAPS[k];
        let map = (e.form == 0 || widths).then(|| Cow::Borrowed(map(k)));
        let mut c = CMap { space: Cow::Borrowed(e.space), first: [0; 256], form: e.form, vert: e.vert, coll: Some(e.coll), map };
        c.index();
        Some(c)
    }

    /// From an /Encoding entry: a name or a reference to a stream.
    pub fn load(doc: &Doc, enc: &[u8], widths: bool) -> Option<CMap> {
        let mut fuel = FUEL;
        let c = CMap::open(doc, enc, widths, 0, &mut fuel);
        doc.spend(8 * (FUEL - fuel) as usize);
        let mut c = c?;
        c.index();
        Some(c)
    }

    fn open(doc: &Doc, enc: &[u8], widths: bool, depth: usize, fuel: &mut Fuel) -> Option<CMap> {
        if let Some(n) = lex::name(doc.resolve(enc)) {
            return CMap::predefined(n, widths);
        }
        if depth > 5 {
            return None; // probably a circle
        }
        let mut b = Vec::new();
        let d = doc.stream(lex::reference(enc, 0)?.0, &mut b, usize::MAX)?;
        let used = lex::get(d, b"UseCMap").and_then(|u| CMap::open(doc, u, true, depth + 1, fuel));
        let mut c = CMap::parse(&b, used, fuel);
        if let Some(w) = doc.get(d, b"WMode").and_then(lex::num) {
            c.vert = w == 1.0;
        }
        Some(c)
    }

    /// Reads the PostScript of a CMap, which may say which one it extends.
    fn parse(b: &[u8], used: Option<CMap>, fuel: &mut Fuel) -> CMap {
        let mut c = used.unwrap_or_else(|| CMap { space: Cow::Borrowed(&[]), ..CMap::identity(false) });
        let mut map: Option<Map> = None;
        let mut spaces: Vec<Space> = Vec::new();
        #[derive(PartialEq)]
        enum In {
            Other,
            Spaces,
            Ranges,
            Chars,
        }
        let (mut block, mut a, mut n) = (In::Other, [(0u8, 0u32); 2], 0);
        // The two tokens before.
        let (mut t1, mut t2): (&[u8], &[u8]) = (b"", b"");
        let mut i = 0;
        let mut hex = Vec::new();
        loop {
            i = lex::ws(b, i);
            let e = match b.get(i) {
                None => break,
                Some(_) => lex::skip(b, i).clamp(i + 1, b.len()),
            };
            let t = &b[i..e];
            i = e;
            if block != In::Other {
                if t[0] == b'<' && t.get(1) != Some(&b'<') {
                    if n < 2 {
                        hex.clear();
                        lex::hex(&t[1..t.len().min(32)], &mut hex);
                        hex.truncate(4);
                        a[n] = (hex.len() as u8, hex.iter().fold(0, |a, &c| a << 8 | c as u32));
                        n += 1;
                    }
                    if block == In::Spaces && n == 2 {
                        if a[0].0 == a[1].0 && a[0].0 > 0 && spaces.len() < 256 {
                            spaces.push((a[0].0, a[0].1, a[1].1));
                        }
                        n = 0;
                    }
                    continue;
                }
                if let Some((cid, _)) = lex::uint(t, 0) {
                    let (len, from) = a[0];
                    let to = if block == In::Ranges { a[1].1 } else { from };
                    if n == 1 + (block == In::Ranges) as usize && len > 0 && cid < 65536 {
                        let m = map.get_or_insert_with(|| c.map.take().map_or_else(Map::new, Cow::into_owned));
                        let last = to.min(from.saturating_add(65535 - cid as u32));
                        for (code, cid) in (from..=last).zip(cid as u32..) {
                            if *fuel == 0 {
                                break;
                            }
                            *fuel -= 1;
                            let (n, code) = if c.form != 0 { char_key(char(c.form, len as usize, code)) } else { (len, code) };
                            m.set(n, code, cid as u16);
                        }
                    }
                    n = 0;
                    continue;
                }
            }
            match t {
                b"begincodespacerange" => (block, n) = (In::Spaces, 0),
                b"begincidrange" => (block, n) = (In::Ranges, 0),
                b"begincidchar" => (block, n) = (In::Chars, 0),
                b"usecmap" if map.is_none() && c.map.is_none() => {
                    if let Some(u) = lex::name(t1).and_then(|n| CMap::predefined(n, true)) {
                        c = CMap { vert: c.vert || u.vert, ..u };
                    }
                }
                b"def" if t2 == b"/WMode" => c.vert = t1 == b"1",
                _ if t.starts_with(b"end") => block = In::Other,
                _ => {}
            }
            (t2, t1) = (t1, t);
        }
        if let Some(m) = map {
            c.map = Some(Cow::Owned(m));
        }
        if !spaces.is_empty() {
            c.space = Cow::Owned(spaces);
        } else if c.space.is_empty() {
            c.space = Cow::Borrowed(&[(2, 0, 0xffff)]);
        }
        c
    }

    fn index(&mut self) {
        // A byte that starts no code counts as one of the shortest.
        let short = self.space.iter().map(|s| s.0).min().unwrap_or(2);
        self.first = std::array::from_fn(|b| {
            let mut hit = self.space.iter().filter(|s| {
                let at = 8 * (s.0 - 1);
                (s.1 >> at..=s.2 >> at).contains(&(b as u32))
            });
            let n = hit.next().map_or(short, |s| s.0);
            if hit.all(|s| s.0 == n) { n } else { 0 }
        });
    }

    /// First code of `s`, which is not empty: (bytes in it, code).
    #[inline]
    pub fn next(&self, s: &[u8]) -> (usize, u32) {
        let n = match self.first[s[0] as usize] {
            0 => self.length(s),
            n => n as usize,
        };
        let n = n.min(s.len());
        (n, s[..n].iter().fold(0, |a, &c| a << 8 | c as u32))
    }

    /// Length of a code whose first byte leaves that open.
    fn length(&self, s: &[u8]) -> usize {
        let fits = |&(n, a, z): &Space, upto: usize| {
            let byte = |v: u32, k: usize| (v >> (8 * (n as usize - 1 - k))) as u8;
            s.len() >= upto && (0..upto).all(|k| (byte(a, k)..=byte(z, k)).contains(&s[k]))
        };
        let whole = self.space.iter().filter(|x| fits(x, x.0 as usize)).map(|x| x.0).min();
        let part = || self.space.iter().filter(|x| fits(x, 1)).map(|x| x.0).min();
        whole.or_else(part).unwrap_or(1) as usize
    }

    #[inline]
    pub fn cid(&self, n: usize, code: u32) -> u16 {
        let Some(m) = &self.map else { return code as u16 };
        let (n, code) = if self.form != 0 { char_key(self.char(n, code)) } else { (n as u8, code) };
        m.get(n, code)
    }

    /// The character that a code of a Unicode CMap is.
    pub fn char(&self, n: usize, code: u32) -> u32 {
        char(self.form, n, code)
    }
}

fn char(form: u8, n: usize, code: u32) -> u32 {
    let tail = |k: usize| code >> (8 * k) & 63;
    // The marks that say how many bytes there are, and that they belong together.
    let marks = |mask: u32, want: u32| code & mask == want;
    match (form, n) {
        (0, _) | (1, 2) | (3, 4) => code,
        (1, 4) if marks(0xfc00_fc00, 0xd800_dc00) => ((code >> 16 & 0x3ff) << 10 | code & 0x3ff) + 0x10000,
        (2, 1) if code < 128 => code,
        (2, 2) if marks(0xe0c0, 0xc080) => (code >> 8 & 31) << 6 | tail(0),
        (2, 3) if marks(0xf0_c0c0, 0xe0_8080) => (code >> 16 & 15) << 12 | tail(1) << 6 | tail(0),
        (2, 4) if marks(0xf8c0_c0c0, 0xf080_8080) => (code >> 24 & 7) << 18 | tail(2) << 12 | tail(1) << 6 | tail(0),
        _ => 0xfffd,
    }
}

/// Collection whose CID -> Unicode CMap a /ToUnicode refers to by name, as in
/// `/Adobe-Japan1-UCS2 usecmap`.
pub fn ucs2(b: &[u8]) -> Option<u8> {
    let p = lex::find(b, b"/Adobe-", 0)? + 7;
    ordering(b[p..lex::token_end(b, p)].strip_suffix(b"-UCS2")?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cids(c: &CMap, mut s: &[u8]) -> Vec<(usize, u16)> {
        let mut v = Vec::new();
        while !s.is_empty() {
            let (n, code) = c.next(s);
            v.push((n, c.cid(n, code)));
            s = &s[n..];
        }
        v
    }
    fn named(n: &str) -> CMap {
        CMap::predefined(n.as_bytes(), true).unwrap()
    }

    /// Spot checks against the text of Adobe's files.
    #[test]
    fn predefined() {
        assert_eq!(cids(&named("90ms-RKSJ-H"), b"A\x82\xa0\xb1\x81\x41"), [(1, 264), (2, 843), (1, 343), (2, 634)]);
        assert_eq!(cids(&named("90ms-RKSJ-V"), b"\x81\x41\x82\xa0"), [(2, 7887), (2, 843)]);
        assert_eq!(cids(&named("GBK2K-H"), b"\x81\x30\x84\x36A\xb0\xa1"), [(4, 22354), (1, 34), (2, 940)]);
        let (a, b, c) = (named("UniJIS-UTF16-H"), named("UniJIS-UTF8-H"), named("UniJIS-UTF32-H"));
        for ch in "aé漢字𠀋カ".chars() {
            let u: Vec<u8> = ch.encode_utf16(&mut [0; 2]).iter().flat_map(|u| u.to_be_bytes()).collect();
            let want = cids(&a, &u);
            assert!(want.len() == 1 && want[0].1 != 0, "{ch}");
            assert_eq!(cids(&b, ch.to_string().as_bytes())[0].1, want[0].1);
            assert_eq!(cids(&c, &(ch as u32).to_be_bytes())[0].1, want[0].1);
        }
    }

    #[test]
    fn all_unpack() {
        for e in &CMAPS {
            let c = CMap::predefined(e.name, true).unwrap();
            assert!(c.map.unwrap().pages.len() < MAX_PAGES);
        }
        for k in 0..COLLECTIONS.len() {
            let c = collection(k as u8);
            assert!(c.text.iter().filter(|&&t| t != 0).count() > 16000);
        }
    }

    /// Every code of every CMap against Adobe's own file:
    /// ADOBE=path/to/cmap-resources cargo test --release -- --ignored
    #[test]
    #[ignore]
    fn like_the_source() {
        let dir = std::env::var("ADOBE").unwrap();
        let (mut files, mut codes) = (0, 0);
        for d in std::fs::read_dir(dir).unwrap() {
            for f in std::fs::read_dir(d.unwrap().path().join("CMap")).into_iter().flatten() {
                let f = f.unwrap();
                let name = f.file_name().into_string().unwrap();
                let Some(k) = CMAPS.iter().position(|e| e.name == name.as_bytes()) else { continue };
                let mut want = CMap::parse(&std::fs::read(f.path()).unwrap(), None, &mut (1 << 30));
                want.index();
                let got = named(&name);
                assert!(want.vert == got.vert && got.vert == CMAPS[k].vert, "{name}");
                assert_eq!(*want.space, *got.space, "{name}");
                let m = want.map.as_ref().unwrap();
                let all = (0..256).map(|c| (1, c)).chain((0..65536).map(|c| (2, c)));
                let far = m.far.keys().flat_map(|&(n, h)| (h << 8..=h << 8 | 255).map(move |c| (n, c)));
                for (n, c) in all.chain(far) {
                    let u = char::from_u32(got.char(n as usize, c));
                    if got.form == 2 && u.map_or(0, char::len_utf8) != n as usize {
                        continue; // longer than need be, or no character
                    }
                    // Codes outside the code space are never looked up.
                    let b = &c.to_be_bytes()[4 - n as usize..];
                    if want.first[b[0] as usize] as usize == n as usize || want.length(b) == n as usize {
                        assert_eq!(got.cid(n as usize, c), want.cid(n as usize, c), "{name} {n} {c:x}");
                        codes += 1;
                    }
                }
                files += 1;
            }
        }
        println!("{files} files, {codes} codes");
        assert_eq!(files, CMAPS.len());
    }

    #[test]
    fn embedded() {
        let b = b"/X usecmap /WMode 1 def 2 begincodespacerange <00> <7f> <8000> <ffff> endcodespacerange\n\
            1 begincidrange <20> <7e> 1 <8000> <80ff> 200 endcidrange 1 begincidchar <9000> 7 endcidchar";
        let mut c = CMap::parse(b, None, &mut 1000);
        c.index();
        assert!(c.vert && !c.is_identity());
        assert_eq!(cids(&c, b"!\x80\x01\x90\x00\x7f\x90"), [(1, 2), (2, 201), (2, 7), (1, 0), (1, 0)]);
        let huge = b"1 begincidrange <00000000> <ffffffff> 0 <00000000> <ffffffff> 0 endcidrange";
        CMap::parse(huge, None, &mut 70000);
        let mut c = CMap::parse(b"/90ms-RKSJ-H usecmap 1 begincidchar <41> 9 endcidchar", None, &mut 1000);
        c.index();
        assert_eq!(cids(&c, b"A\x82\xa0B"), [(1, 9), (2, 843), (1, 265)]);
    }
}
