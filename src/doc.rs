//! File structure: cross-reference index, lazily opened object streams, stream
//! decoding and the page list.

use crate::crypt::{self, Crypt, Method};
use crate::font::Font;
use crate::inflate::{Inflater, Sink};
use crate::lex;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicPtr, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

thread_local! {
    static INF: RefCell<Vec<Box<Inflater>>> = const { RefCell::new(Vec::new()) };
    /// For decrypted streams: new memory for each would cost page faults.
    static PLAIN: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    /// This thread is opening an object stream.
    static OPENING: Cell<bool> = const { Cell::new(false) };
}
/// Lends out a decoder. A sink may start decoding another stream (a font, a
/// form) while the first is still under way, hence a pool.
fn inflate(src: &[u8], out: &mut Vec<u8>, max: usize, sink: Option<&mut Sink>) {
    let mut i = INF.with_borrow_mut(|p| p.pop()).unwrap_or_default();
    let _ = i.zlib(src, out, max, sink);
    INF.with_borrow_mut(|p| p.push(i));
}

const IN_FILE: u64 = 1 << 62;
const IN_STM: u64 = 2 << 62;
const NONE: usize = usize::MAX;
/// No stream is decoded in one piece beyond this size.
const BIG: usize = 1 << 27;
/// Walks over fewer bytes than this are not worth counting (see `Doc::walked`).
const SHORT: usize = 1 << 12;
/// Most white space, comments included, between the parts of an object.
const GAP: usize = 1 << 10;

/// An inflated object stream. The `number offset` pairs in front stay text:
/// finding pair `k` in them is a popcount walk of a few nanoseconds, cheaper
/// than parsing a hundred pairs to use two of them.
struct ObjStm {
    data: Vec<u8>,
    n: usize,
    first: usize,
    /// All pairs, but only for streams with so many that walking would hurt.
    table: Vec<(u32, usize)>,
    /// The stream published before this one (for `Drop`).
    prev: AtomicPtr<ObjStm>,
}

/// One slot per object number, null until that object stream is opened. Two
/// threads that need the same stream at once both inflate it and the first to
/// finish publishes: as fast as waiting, and nobody can ever deadlock.
#[derive(Default)]
struct Slots {
    at: Vec<AtomicPtr<ObjStm>>,
    /// Every published stream, as a list, so that `Drop` need not scan `at`.
    last: AtomicPtr<ObjStm>,
}

impl Slots {
    fn new(n: usize) -> Slots {
        // Untouched zero pages cost nothing, so the size does not matter.
        let mut v = std::mem::ManuallyDrop::new(vec![0usize; n]);
        // SAFETY: AtomicPtr<T> has the size, alignment and bit validity of a
        // pointer-sized integer; 0 is the null pointer. Ownership moves over.
        let at = unsafe { Vec::from_raw_parts(v.as_mut_ptr() as *mut AtomicPtr<ObjStm>, v.len(), v.capacity()) };
        Slots { at, last: AtomicPtr::default() }
    }

    fn get(&self, num: usize, open: impl FnOnce() -> Option<ObjStm>) -> Option<&ObjStm> {
        let slot = self.at.get(num)?;
        let mut p = slot.load(Ordering::Acquire);
        if p.is_null() {
            // A broken stream becomes an empty one, so it is tried only once.
            let new = open().unwrap_or(ObjStm { data: Vec::new(), n: 0, first: 0, table: Vec::new(), prev: AtomicPtr::default() });
            let new = Box::into_raw(Box::new(new));
            p = match slot.compare_exchange(std::ptr::null_mut(), new, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => {
                    // SAFETY: published streams live as long as `self`.
                    unsafe { &*new }.prev.store(self.last.swap(new, Ordering::AcqRel), Ordering::Release);
                    new
                }
                Err(old) => {
                    // SAFETY: `new` comes from `Box` and was never shared.
                    drop(unsafe { Box::from_raw(new) });
                    old
                }
            };
        }
        // SAFETY: a published stream is freed only when `self` is dropped.
        Some(unsafe { &*p })
    }
}

impl Drop for Slots {
    fn drop(&mut self) {
        let mut p = *self.last.get_mut();
        while !p.is_null() {
            // SAFETY: every listed pointer came from `Box::into_raw`, is listed
            // once, and `&mut self` proves that no reader is left.
            let mut s = unsafe { Box::from_raw(p) };
            p = *s.prev.get_mut();
        }
    }
}

/// An index that is not decoded up front: all its rows have the same length,
/// so the entry of an object is worked out when somebody asks for it.
enum Lazy {
    /// Classic table: rows of 20 bytes in the file, from this offset on.
    Table(usize),
    /// Inflated index stream, with 8 spare bytes at the end.
    Rows(Vec<u8>, Row),
}

/// How to read a row of an index stream of at most 8 bytes.
struct Row {
    width: usize,
    typed: bool,
    shift: [u32; 3],
    mask: [u64; 2],
}

impl Row {
    fn new(w0: usize, w1: usize, w2: usize) -> Row {
        let low = |bytes: usize| if bytes >= 8 { !0 } else { (1u64 << (8 * bytes)) - 1 };
        Row {
            width: (w0 + w1 + w2).max(1),
            typed: w0 != 0,
            shift: [w0, w0 + w1, w0 + w1 + w2].map(|b| 64 - 8 * b as u32),
            mask: [low(w1).min(IN_FILE - 1), low(w2).min(0xffff_ffff)],
        }
    }

    /// Index entry from the bytes of a row, which start at the top of `e`.
    #[inline(always)]
    fn entry(&self, e: u64) -> u64 {
        let field = |k: usize| e.checked_shr(self.shift[k]).unwrap_or(0);
        let (x, y) = (field(1) & self.mask[0], field(2) & self.mask[1]);
        match if self.typed { field(0) } else { 1 } {
            1 => IN_FILE | x,
            2 => IN_STM | (x & 0x3fff_ffff) << 32 | y,
            _ => 1,
        }
    }
}

pub struct Doc<'a> {
    pub data: &'a [u8],
    /// Used instead of `xref`: (first object, number of rows, rows).
    lazy: Option<(usize, usize, Lazy)>,
    may_lazy: bool,
    /// Object numbers are below this.
    count: usize,
    /// Entry for a free object of the section being read (its number).
    free: u64,
    hybrid: bool,
    /// The lazy index has a malformed row or a wrong offset.
    broken: AtomicBool,
    /// Two tag bits, then either a file offset or (object stream << 32 | index).
    xref: Vec<u64>,
    stms: Slots,
    crypt: Option<Crypt>,
    /// /Encrypt and /ID, each from the newest trailer that has it.
    encrypt: Option<&'a [u8]>,
    id: Option<&'a [u8]>,
    root: u32,
    repaired: bool,
    fonts: Mutex<HashMap<u32, Arc<OnceLock<Font>>>>,
    /// Work left, in bytes handled: see `spend`.
    budget: AtomicI64,
    /// Memory left for what stays: see `hold`.
    room: AtomicI64,
}

#[derive(Clone, Copy)]
pub struct Page<'d> {
    pub dict: &'d [u8],
    pub resources: &'d [u8],
}

/// A page-tree entry whose object has not been looked at yet.
#[derive(Clone, Copy)]
pub(crate) struct Leaf<'d> {
    num: u32,
    inherited: &'d [u8],
}

/// What a `Leaf` turned out to be.
pub(crate) enum Node<'d> {
    Page(Page<'d>),
    /// Not a dictionary, hence not a page.
    Nothing,
    /// An inner node: the counts in the tree lie, only `Doc::pages` will do.
    Tree,
}

impl<'a> Doc<'a> {
    pub fn open(data: &'a [u8]) -> Result<Doc<'a>, &'static str> {
        let mut d = Doc::load(data, false)?;
        if d.pages().is_empty() {
            d.repair()?;
        }
        Ok(d)
    }

    /// Reads the index and nothing else. If no pages come of it: `repair`.
    /// With `lazy` set, `is_broken` must be asked once all work is done.
    pub(crate) fn load(data: &'a [u8], lazy: bool) -> Result<Doc<'a>, &'static str> {
        let mut d = Doc {
            data,
            lazy: None,
            may_lazy: lazy,
            count: 0,
            free: 0,
            hybrid: false,
            broken: AtomicBool::new(false),
            xref: Vec::new(),
            stms: Slots::default(),
            crypt: None,
            encrypt: None,
            id: None,
            root: 0,
            repaired: false,
            fonts: Mutex::default(),
            budget: AtomicI64::new((1 << 28) + data.len() as i64 * 1032),
            room: AtomicI64::new(((1 << 29) + data.len() as i64 * 256).min(1 << 33)),
        };
        if d.load_xref().is_some() {
            d.count = d.count.max(d.xref.len());
            d.stms = Slots::new(d.count);
            match d.setup_crypt() {
                // The index may be to blame.
                Err(crypt::DAMAGED) if lazy => return Doc::load(data, false),
                Err(crypt::DAMAGED) => d.repair()?,
                r => r?,
            }
        } else {
            d.repair()?;
        }
        Ok(d)
    }

    /// Pays for `n` bytes of work; false once the document has had its share.
    /// DEFLATE grows data at most 1032 times, so reading every stream once is
    /// always affordable: only files that reuse the same data to multiply work
    /// (forms in forms, a thousand fonts sharing one huge CMap) run dry.
    pub fn spend(&self, n: usize) -> bool {
        let n = n as i64;
        self.budget.fetch_sub(n, Ordering::Relaxed) > n
    }

    /// Asks for `n` bytes of memory that stay in use until the document is
    /// closed: object streams, fonts, text. False once it has had its share,
    /// which is far more than a file of its size can need.
    pub(crate) fn hold(&self, n: usize) -> bool {
        let n = n as i64;
        self.room.fetch_sub(n, Ordering::Relaxed) > n
    }

    /// Gives back what was asked for and is not needed after all.
    pub(crate) fn release(&self, n: usize) {
        self.room.fetch_add(n as i64, Ordering::Relaxed);
    }

    /// Pays for looking at `n` bytes to find something, if they were many. In
    /// an honest file they never are, but a dictionary may be megabytes long
    /// and be asked again and again.
    pub(crate) fn walked(&self, n: usize) -> bool {
        n < SHORT || self.spend(n)
    }

    /// The lazy index did not keep its promise: load again without.
    pub(crate) fn is_broken(&self) -> bool {
        self.broken.load(Ordering::Relaxed)
    }

    pub(crate) fn is_lazy(&self) -> bool {
        self.lazy.is_some()
    }
    pub(crate) fn is_repaired(&self) -> bool {
        self.repaired
    }

    /// Index entry of object `n`, 0 if there is none.
    #[inline]
    fn entry(&self, n: usize) -> u64 {
        let Some((first, len, lazy)) = &self.lazy else {
            return self.xref.get(n).copied().unwrap_or(0);
        };
        let Some(k) = n.checked_sub(*first).filter(|k| k < len) else { return 0 };
        match lazy {
            Lazy::Table(at) => {
                let i = at + 20 * k;
                match self.data.get(i..i + 20).and_then(|e| entry20(e.try_into().unwrap())) {
                    Some((_, true)) => 1,
                    Some((v, false)) => IN_FILE | v,
                    None => {
                        self.broken.store(true, Ordering::Relaxed);
                        0
                    }
                }
            }
            Lazy::Rows(t, form) => {
                let p = k * form.width;
                form.entry(u64::from_be_bytes(t[p..p + 8].try_into().unwrap()))
            }
        }
    }

    /// Replaces the index of a damaged file by one made by scanning it.
    pub(crate) fn repair(&mut self) -> Result<(), &'static str> {
        const NO: &str = "no pages found (not a PDF, or too damaged)";
        if std::mem::replace(&mut self.repaired, true) {
            return Err(NO);
        }
        self.fonts = Mutex::default();
        (self.lazy, self.may_lazy) = (None, false);
        self.rebuild();
        self.count = self.xref.len();
        self.setup_crypt()?;
        if self.pages().is_empty() {
            return Err(NO);
        }
        Ok(())
    }

    fn load_xref(&mut self) -> Option<()> {
        crate::span!(0);
        let tail = self.data.len().saturating_sub(2048);
        let p = tail + lex::rfind(&self.data[tail..], b"startxref")?;
        let mut next = lex::uint(self.data, lex::ws(self.data, p + 9))?.0;
        let mut seen = HashSet::new();
        while next < self.data.len() && seen.insert(next) {
            self.free = seen.len() as u64;
            let i = lex::ws(self.data, next);
            let tr = if self.data[i..].starts_with(b"xref") {
                let t = self.xref_table(i + 4)?;
                if let Some((h, _)) = lex::get(t, b"XRefStm").and_then(|b| lex::uint(b, 0)) {
                    self.hybrid = true;
                    self.xref_stream(h);
                    self.hybrid = false;
                }
                t
            } else {
                self.xref_stream(i)?
            };
            self.may_lazy = false;
            self.note_trailer(tr);
            match lex::get(tr, b"Prev").and_then(|b| lex::uint(b, 0)) {
                Some((p, _)) => next = p,
                None => break,
            }
        }
        (self.root != 0).then_some(())
    }

    fn note_trailer(&mut self, tr: &'a [u8]) {
        self.encrypt = self.encrypt.or_else(|| lex::get(tr, b"Encrypt"));
        self.id = self.id.or_else(|| lex::get(tr, b"ID"));
        if self.root == 0 {
            if let Some((r, _)) = lex::get(tr, b"Root").and_then(|b| lex::reference(b, 0)) {
                self.root = r;
            }
        }
    }

    fn set(&mut self, n: usize, v: u64) {
        if n >= self.xref.len() {
            self.grow(n.saturating_add(1));
        }
        if let Some(e) = self.xref.get_mut(n).filter(|e| **e == 0 || self.hybrid && **e == self.free) {
            *e = v;
        }
    }

    /// Object numbers are attacker-controlled: a real file has at least a
    /// few bytes per object, so cap the index by the file size.
    fn grow(&mut self, n: usize) {
        if n <= self.xref.len() || n > self.data.len() + 1 {
            return;
        }
        if self.xref.is_empty() {
            self.xref = vec![0; n]; // zero pages from the kernel: no memset
        } else {
            self.xref.resize(n, 0);
        }
    }

    fn xref_table(&mut self, mut i: usize) -> Option<&'a [u8]> {
        let b = self.data;
        loop {
            i = lex::ws(b, i);
            if b[i..].starts_with(b"trailer") {
                let s = lex::ws(b, i + 7);
                return Some(&b[s..lex::skip(b, s)]);
            }
            let (first, j) = lex::uint(b, i)?;
            let (n, j) = lex::uint(b, lex::ws(b, j))?;
            i = lex::ws(b, j);
            if self.may_lazy && first <= b.len() && n <= (b.len() - i) / 20 && first + n <= b.len() {
                // Only if this is the one and only section of the index.
                let e = lex::ws(b, i + 20 * n);
                if b[e..].starts_with(b"trailer") {
                    let s = lex::ws(b, e + 7);
                    let t = &b[s..lex::skip(b, s)];
                    if lex::get(t, b"Prev").is_none() && lex::get(t, b"XRefStm").is_none() {
                        self.lazy = Some((first, n, Lazy::Table(i)));
                        self.count = first + n;
                        return Some(t);
                    }
                }
            }
            self.may_lazy = false;
            // An entry takes 18 bytes or more, whatever the header claims.
            self.grow(first.saturating_add(n.min((b.len() - i) / 18)).min(b.len() + 1));
            let mut k = 0;
            // Entries in the exact 20-byte form the standard asks for.
            while k < n {
                let Some((v, free)) = b.get(i..i + 20).and_then(|e| entry20(e.try_into().unwrap())) else { break };
                self.set(first.saturating_add(k), if free { self.free } else { IN_FILE | v });
                i += 20;
                k += 1;
            }
            for k in k..n {
                let (off, j) = lex::uint(b, lex::ws(b, i))?;
                let (_, j) = lex::uint(b, lex::ws(b, j))?;
                let j = lex::ws(b, j);
                match b.get(j)? {
                    b'n' => self.set(first.saturating_add(k), IN_FILE | off as u64),
                    b'f' => self.set(first.saturating_add(k), self.free), // free, but known
                    _ => return None,
                }
                i = j + 1;
            }
        }
    }

    fn xref_stream(&mut self, at: usize) -> Option<&'a [u8]> {
        let b = self.data;
        let (_, body) = obj_header(b, at)?;
        let dict = &b[body..lex::skip(b, body)];
        let raw = self.raw_stream(b, body, dict)?;
        if !self.spend(256 + raw.len()) {
            return None;
        }
        let w: Vec<usize> = lex::array(lex::get(dict, b"W")?)
            .filter_map(|x| Some(lex::uint(x, 0)?.0.min(8)))
            .collect();
        let &[w0, w1, w2] = w.get(..3)? else { return None };
        let size = lex::uint(lex::get(dict, b"Size")?, 0)?.0;
        let index: Vec<usize> = match lex::get(dict, b"Index") {
            Some(x) => lex::array(x).filter_map(|x| Some(lex::uint(x, 0)?.0)).collect(),
            None => vec![0, size],
        };
        let width = (w0 + w1 + w2).max(1);
        let mut t = Vec::new();
        let up = width <= 8 && self.up_rows(dict, raw, width, &mut t);
        if !up {
            crate::span!(6);
            t.clear();
            self.filter(dict, raw, &mut t, BIG, None)?;
        }
        self.spend(t.len());
        if width <= 8 {
            // A whole row fits one integer: no loops over bytes.
            let (stride, tag) = (width + up as usize, up as usize);
            let rows = t.len() / stride;
            t.extend_from_slice(&[0; 8]);
            let form = Row::new(w0, w1, w2);
            if let (true, false, None, &[first, n]) = (self.may_lazy, up, lex::get(dict, b"Prev"), &index[..]) {
                let n = n.min(rows);
                if first <= b.len() && first + n <= b.len() {
                    self.count = first + n;
                    self.lazy = Some((first, n, Lazy::Rows(t, form)));
                    return Some(dict);
                }
            }
            if size <= b.len() {
                self.grow(size);
            }
            let (mut row, mut above) = (0, 0u64);
            for r in index.chunks_exact(2) {
                for k in 0..r[1].min(rows - row) {
                    let p = (row + k) * stride;
                    let mut e = u64::from_be_bytes(t[p + tag..p + tag + 8].try_into().unwrap());
                    if up && t[p] == 2 {
                        // Eight byte-wise additions at once.
                        const H: u64 = 0x8080_8080_8080_8080;
                        e = ((e & !H) + (above & !H)) ^ ((e ^ above) & H);
                    }
                    above = e;
                    let v = form.entry(e);
                    self.set(r[0].saturating_add(k), v);
                }
                row += r[1].min(rows - row);
            }
            return Some(dict);
        }
        if size <= b.len() {
            self.grow(size);
        }
        let mut rows = t.chunks_exact(width);
        let be = |s: &[u8]| s.iter().fold(0u64, |a, &c| a << 8 | c as u64);
        for r in index.chunks_exact(2) {
            for (k, e) in rows.by_ref().take(r[1]).enumerate() {
                let kind = if w0 == 0 { 1 } else { be(&e[..w0]) };
                let (x, y) = (be(&e[w0..w0 + w1]), be(&e[w0 + w1..]));
                let v = match kind {
                    1 => IN_FILE | (x & (IN_FILE - 1)),
                    2 => IN_STM | (x & 0x3fff_ffff) << 32 | (y & 0xffff_ffff),
                    _ => 1,
                };
                self.set(r[0].saturating_add(k), v);
            }
        }
        Some(dict)
    }

    /// Inflates an index stream whose rows are stored as is or as differences
    /// to the row above (tag 0 or 2), leaving the tags in. False: anything else.
    fn up_rows(&self, dict: &[u8], raw: &[u8], width: usize, t: &mut Vec<u8>) -> bool {
        let Some(p) = lex::get(dict, b"DecodeParms").filter(|p| p.starts_with(b"<<")) else { return false };
        let int = |k: &[u8], d: usize| lex::get(p, k).and_then(|b| lex::uint(b, 0)).map_or(d, |x| x.0);
        if lex::get(dict, b"Filter").and_then(lex::name) != Some(b"FlateDecode")
            || int(b"Predictor", 1) < 10
            || int(b"Columns", 1) != width
            || int(b"Colors", 1) != 1
            || int(b"BitsPerComponent", 8) != 8
        {
            return false;
        }
        {
            crate::span!(6);
            inflate(raw, t, BIG, None);
        }
        t.len() % (width + 1) == 0 && t.iter().step_by(width + 1).all(|&c| c == 0 || c == 2)
    }

    /// Damaged file: find every `N G obj` by scanning.
    fn rebuild(&mut self) {
        let b = self.data;
        self.xref.clear();
        self.stms = Slots::default();
        self.crypt = None;
        let (mut stms, mut catalog, mut trailers) = (Vec::new(), 0, false);
        let mut next = lex::find(b, b"obj", 0);
        while let Some(p) = next {
            next = lex::find(b, b"obj", p + 3);
            if p >= 3 && &b[p - 3..p] == b"end" {
                continue;
            }
            let back = |mut e: usize| {
                while e > 0 && lex::is_ws(b[e - 1]) {
                    e -= 1;
                }
                let z = e;
                while e > 0 && b[e - 1].is_ascii_digit() {
                    e -= 1;
                }
                (z > e).then_some(e)
            };
            let Some(s) = back(p).and_then(back) else { continue };
            let n = lex::uint(b, s).map_or(0, |x| x.0);
            if n == 0 || n > b.len() {
                continue;
            }
            if n >= self.xref.len() {
                self.xref.resize(n + 1, 0);
            }
            self.xref[n] = IN_FILE | s as u64; // later definitions win
            // Only up to the next object, or unclosed ones cost O(n^2).
            let body = &b[p + 3..next.unwrap_or(b.len())];
            match lex::get(body, b"Type").and_then(lex::name) {
                Some(b"ObjStm") => stms.push(n as u32),
                Some(b"Catalog") => catalog = n as u32,
                Some(b"XRef") => {
                    trailers = true;
                    self.note_trailer(body);
                }
                _ => {}
            }
        }
        let mut t = 0;
        while let Some(p) = lex::find(b, b"trailer", t) {
            t = p + 7;
            trailers = true;
            let e = lex::find(b, b"trailer", t).unwrap_or(b.len());
            self.note_trailer(&b[t..e]);
        }
        if !trailers && self.encrypt.is_none() && lex::find(b, b"/Standard", 0).is_some() {
            // The end of the file is missing, but this must not go unnoticed.
            self.encrypt = self.xref.iter().filter(|&&e| e & IN_FILE != 0).find_map(|e| {
                let d = &b[obj_header(b, (e & (IN_FILE - 1)) as usize)?.1..];
                // An object that is not closed goes on to the end of the file.
                let (filter, n) = if self.spend(64) { lex::look_up(d, b"Filter") } else { return None };
                self.spend(n);
                let found = filter.and_then(lex::name) == Some(b"Standard");
                (found && lex::get(d, b"O").is_some()).then_some(d)
            });
        }
        let _ = self.setup_crypt();
        for s in stms {
            if let Some(o) = self.open_stm(s) {
                for (k, (n, off)) in o.pairs().enumerate() {
                    // Where in the file the definition known so far is.
                    let place = |e: u64| match e >> 62 {
                        1 => e & (IN_FILE - 1),
                        2 => self.entry((e >> 32 & 0x3fff_ffff) as usize) & (IN_FILE - 1),
                        _ => 0,
                    };
                    let v = IN_STM | (s as u64) << 32 | k as u64;
                    let old = self.entry(n as usize);
                    if old == 0 {
                        self.set(n as usize, v);
                    } else if place(old) < place(v) && n != s {
                        self.xref[n as usize] = v;
                    }
                    if !self.spend(64) {
                        break;
                    }
                    let (ty, walked) = lex::look_up(&o.data[off..], b"Type");
                    self.spend(walked);
                    if ty.and_then(lex::name) == Some(b"Catalog") {
                        catalog = n;
                    }
                }
            }
        }
        if catalog != 0 {
            self.root = catalog;
        }
        self.stms = Slots::new(self.xref.len());
    }

    fn setup_crypt(&mut self) -> Result<(), &'static str> {
        self.crypt = None;
        let Some(e) = self.encrypt.filter(|e| !e.starts_with(b"null")) else { return Ok(()) };
        let c = Crypt::new(e, self.id.unwrap_or(b"[]"), &|b| self.resolve(b))?;
        self.crypt = Some(c);
        // Anything opened on the way was opened without a key.
        self.stms = Slots::new(self.stms.at.len());
        Ok(())
    }

    fn open_stm(&self, num: u32) -> Option<ObjStm> {
        // Opening a stream must never need another object stream, however
        // indirectly: a hostile file could make it recurse for ever. While the
        // flag is up, `obj` answers null for anything inside object streams.
        struct Closed;
        impl Drop for Closed {
            // Also after a panic: in a batch this thread goes on to other files.
            fn drop(&mut self) {
                OPENING.set(false);
            }
        }
        let _closed = Closed;
        OPENING.set(true);
        self.open_stm_inner(num)
    }

    fn open_stm_inner(&self, num: u32) -> Option<ObjStm> {
        crate::span!(2);
        let mut data = Vec::new();
        let dict = self.stream(num, &mut data, NONE)?;
        let int = |k: &[u8]| Some(lex::uint(self.resolve(lex::get(dict, k)?), 0)?.0);
        let (n, first) = (int(b"N")?, int(b"First")?);
        let mut s = ObjStm { data, n, first, table: Vec::new(), prev: AtomicPtr::default() };
        if n > 1024 {
            s.table = s.pairs().collect();
        }
        // They stay in memory, and a file can have thousands.
        self.hold(s.data.capacity() + 16 * s.table.capacity()).then_some(s)
    }

    /// Bytes starting at object `num` (they may run on past its end).
    pub fn obj(&self, num: u32) -> &[u8] {
        const NULL: &[u8] = b"null";
        let e = self.entry(num as usize);
        if e & IN_FILE != 0 {
            let at = (e & (IN_FILE - 1)) as usize;
            return match obj_header(self.data, at) {
                Some((n, body)) if n == num => &self.data[body..],
                _ => {
                    // A wrong offset casts doubt on the rows nobody looked
                    // at, too.
                    self.broken.store(true, Ordering::Relaxed);
                    self.spend(GAP);
                    NULL
                }
            };
        }
        if e & IN_STM == 0 || OPENING.get() {
            return NULL;
        }
        let id = (e >> 32 & 0x3fff_ffff) as usize;
        let Some(s) = self.stms.get(id, || self.open_stm(id as u32)) else { return NULL };
        let (hit, walked) = s.pair((e & 0xffff_ffff) as usize);
        let hit = hit.filter(|o| o.0 == num).or_else(|| {
            let mut n = 0;
            let hit = s.pairs().inspect(|_| n += 1).find(|o| o.0 == num);
            self.spend(8 * n);
            hit
        });
        match hit {
            Some(o) if self.walked(walked) => &s.data[o.1..],
            _ => NULL,
        }
    }

    pub fn resolve<'s>(&'s self, mut b: &'s [u8]) -> &'s [u8] {
        for _ in 0..16 {
            match lex::reference(b, lex::ws(b, 0)) {
                Some((n, _)) => b = self.obj(n),
                None => break,
            }
        }
        b
    }

    pub fn get<'s>(&'s self, d: &'s [u8], key: &[u8]) -> Option<&'s [u8]> {
        let (v, n) = lex::look_up(d, key);
        let paid = self.walked(n);
        v.filter(|_| paid).map(|v| self.resolve(v))
    }

    fn raw_stream<'s>(&self, b: &'s [u8], body: usize, dict: &[u8]) -> Option<&'s [u8]> {
        let mut s = blanks(b, body + dict.len())?;
        if !b[s..].starts_with(b"stream") {
            return None;
        }
        s += 6;
        let spaces = b[s..].iter().take(GAP).take_while(|&&c| c == b' ').count();
        if matches!(b.get(s + spaces), Some(10 | 13)) {
            s += spaces;
        }
        if b.get(s) == Some(&13) {
            s += 1;
        }
        if b.get(s) == Some(&10) {
            s += 1;
        }
        // `resolve` is only reached once the index exists; for xref streams
        // the length is always direct.
        let len = lex::get(dict, b"Length").and_then(|l| Some(lex::uint(self.resolve(l), 0)?.0));
        if let Some(e) = len.and_then(|l| s.checked_add(l)).filter(|&e| e <= b.len()) {
            if blanks(b, e).is_some_and(|e| b[e..].starts_with(b"endstream")) {
                return Some(&b[s..e]);
            }
        }
        let e = lex::find(b, b"endstream", s).unwrap_or(b.len());
        Some(&b[s..e])
    }

    /// Decodes stream object `num` onto the end of `out` (at most `max` bytes
    /// are needed by the caller) and returns its dictionary.
    pub fn stream(&self, num: u32, out: &mut Vec<u8>, max: usize) -> Option<&[u8]> {
        self.stream_to(num, out, max, None)
    }

    /// Like `stream`, but a long plain Flate stream is handed to `sink` in
    /// pieces. What is left in `out` at the end is still unprocessed.
    pub fn stream_to(
        &self,
        num: u32,
        out: &mut Vec<u8>,
        max: usize,
        sink: Option<&mut Sink>,
    ) -> Option<&[u8]> {
        if !self.spend(256) {
            return None; // before the work: finding the end may cost a lot
        }
        let b = self.obj(num);
        let dict = &b[..lex::skip(b, 0)];
        let raw = self.raw_stream(b, 0, dict)?;
        if !self.spend(4 * dict.len() + raw.len()) {
            return None;
        }
        // A sink takes the text away as it comes, so any length is fine.
        let max = if sink.is_some() { max } else { max.min(BIG) };
        let from = out.len();
        if let Some(c) = &self.crypt {
            let plan = c.plan(dict, &|b| self.resolve(b));
            // What comes out of an object stream has been decrypted with it.
            let inner = self.entry(num as usize) & IN_FILE == 0;
            let method = if inner { Method::Identity } else { plan.method };
            // Who wants only the start gets only that much decrypted. Real
            // compressors never need twice the size of their output.
            let n = if plan.flate { max.saturating_mul(2).saturating_add(4096) & !15 } else { NONE };
            let n = n.min(raw.len());
            let mut buf = PLAIN.take();
            let plain = c.decrypt(method, num, self.generation(num), &raw[..n], n == raw.len(), &mut buf);
            self.filter(dict, plain, out, max, sink);
            if buf.capacity() <= 1 << 24 {
                PLAIN.set(buf);
            }
        } else {
            self.filter(dict, raw, out, max, sink);
        }
        self.spend(out.len().saturating_sub(from));
        Some(dict)
    }

    /// The bytes of `s`, a literal or hex string in object `num`. Strings in
    /// files (not in content streams) must be read this way.
    pub fn string(&self, num: u32, s: &[u8]) -> Vec<u8> {
        let v = crypt::string(s);
        match &self.crypt {
            Some(c) if self.entry(num as usize) & IN_FILE != 0 => c.string(num, self.generation(num), &v),
            _ => v,
        }
    }

    fn generation(&self, num: u32) -> u32 {
        let e = self.entry(num as usize);
        let at = (e & (IN_FILE - 1)) as usize;
        let g = lex::uint(self.data, lex::ws(self.data, at))
            .and_then(|(_, j)| lex::uint(self.data, lex::ws(self.data, j)));
        g.map_or(0, |g| g.0 as u32)
    }

    /// The data of a picture, decoded up to an image codec, if there is one:
    /// (dictionary, data, name and parameters of that codec).
    pub(crate) fn picture(&self, num: u32) -> Option<(&[u8], Vec<u8>, Option<(Vec<u8>, Vec<u8>)>)> {
        if !self.spend(256) {
            return None;
        }
        let b = self.obj(num);
        let dict = &b[..lex::skip(b, 0)];
        let raw = self.raw_stream(b, 0, dict)?;
        if !self.spend(raw.len()) {
            return None;
        }
        let (mut out, mut codec) = (Vec::new(), None);
        let mut buf = Vec::new();
        let plain = match &self.crypt {
            Some(c) if self.entry(num as usize) & IN_FILE != 0 => {
                let plan = c.plan(dict, &|b| self.resolve(b));
                c.decrypt(plan.method, num, self.generation(num), raw, true, &mut buf)
            }
            _ => raw,
        };
        self.filter_to(dict, plain, &mut out, BIG, None, Some(&mut codec))?;
        self.spend(out.len());
        Some((dict, out, codec))
    }

    fn filter(&self, dict: &[u8], raw: &[u8], out: &mut Vec<u8>, max: usize, sink: Option<&mut Sink>) -> Option<()> {
        self.filter_to(dict, raw, out, max, sink, None)
    }

    fn filter_to(
        &self,
        dict: &[u8],
        raw: &[u8],
        out: &mut Vec<u8>,
        max: usize,
        sink: Option<&mut Sink>,
        codec: Option<&mut Option<(Vec<u8>, Vec<u8>)>>,
    ) -> Option<()> {
        let one = |v: Option<&'_ [u8]>| -> Vec<Vec<u8>> {
            let Some(v) = v else { return Vec::new() };
            if v.starts_with(b"[") {
                lex::array(v).take(16).map(|x| self.resolve(x)).map(|x| x[..lex::skip(x, 0)].to_vec()).collect()
            } else {
                vec![v[..lex::skip(v, 0)].to_vec()]
            }
        };
        let f = lex::get(dict, b"Filter").or_else(|| lex::get(dict, b"F")).map(|v| self.resolve(v));
        let p = lex::get(dict, b"DecodeParms").or_else(|| lex::get(dict, b"DP"));
        // By far the common case: one Flate filter, no parameters.
        if p.is_none() && f.and_then(lex::name) == Some(b"FlateDecode") {
            inflate(raw, out, max, sink);
            return Some(());
        }
        let (filters, parms) = (one(f), one(p.map(|v| self.resolve(v))));
        if !self.walked(filters.iter().chain(&parms).map(|x| x.len()).sum()) {
            return None;
        }
        if filters.is_empty() {
            out.extend_from_slice(raw);
            return Some(());
        }
        let mut cur = raw.to_vec();
        for (k, f) in filters.iter().enumerate() {
            let mut next = Vec::new();
            let parm = parms.get(k).map_or(&b""[..], |p| p);
            let int = |k: &[u8], d: usize| {
                let v = lex::get(parm, k).and_then(|b| lex::uint(b, 0));
                v.map_or(d, |x| x.0)
            };
            if f == b"null" {
                continue;
            }
            match lex::name(f)? {
                b"FlateDecode" | b"Fl" => {
                    inflate(&cur, &mut next, BIG, None);
                }
                b"LZWDecode" | b"LZW" => lzw(&cur, &mut next, int(b"EarlyChange", 1).min(1)),
                b"ASCIIHexDecode" | b"AHx" => lex::hex(&cur, &mut next),
                b"ASCII85Decode" | b"A85" => a85(&cur, &mut next),
                b"RunLengthDecode" | b"RL" => runlength(&cur, &mut next),
                b"Crypt" => next = cur,
                name => {
                    // Image codecs carry no text.
                    *codec? = Some((name.to_vec(), parm.to_vec()));
                    break;
                }
            }
            // The caller only sees, and pays for, what the last filter leaves.
            if !self.spend(next.len()) {
                return None;
            }
            let pred = int(b"Predictor", 1);
            if pred >= 2 {
                let bpp = int(b"Colors", 1).clamp(1, 32) * int(b"BitsPerComponent", 8).clamp(1, 16);
                let row = (int(b"Columns", 1).min(1 << 24) * bpp).div_ceil(8);
                unpredict(&mut next, pred, row, bpp.div_ceil(8));
            }
            cur = next;
        }
        out.extend_from_slice(&cur);
        Some(())
    }

    /// All pages in order, with inherited resources applied.
    /// The pages with their object numbers.
    pub(crate) fn numbered_pages(&self) -> Vec<(u32, Page<'_>)> {
        self.pages_from(|n, p| (n, p))
    }
    /// The catalog.
    pub(crate) fn root(&self) -> &[u8] {
        self.obj(self.root)
    }
    pub(crate) fn encrypted(&self) -> bool {
        self.crypt.is_some()
    }
    pub fn pages(&self) -> Vec<Page<'_>> {
        self.pages_from(|_, p| p)
    }

    fn pages_from<'s, T>(&'s self, make: impl Fn(u32, Page<'s>) -> T) -> Vec<T> {
        crate::span!(1);
        let mut out = Vec::new();
        let Some((top, _)) = lex::get(self.obj(self.root), b"Pages").and_then(|b| lex::reference(b, 0))
        else {
            return out;
        };
        let mut seen = vec![0u64; self.count / 64 + 1];
        let mut stack: Vec<(u32, &[u8])> = vec![(top, b"<<>>")];
        while let Some((n, inherited)) = stack.pop() {
            let Some(w) = seen.get_mut(n as usize / 64) else { continue };
            if *w >> (n % 64) & 1 == 1 {
                continue;
            }
            *w |= 1 << (n % 64);
            let d = self.obj(n);
            let (mut kids, mut res) = (None, inherited);
            let mut it = lex::dict(d);
            for (k, v) in it.by_ref() {
                match k {
                    b"Kids" => kids = Some(self.resolve(v)),
                    b"Resources" => res = self.resolve(v),
                    _ => {}
                }
            }
            if !self.spend(256 + it.at()) {
                return out;
            }
            match kids {
                Some(k) => {
                    if !self.spend(8 * lex::skip(k, 0)) {
                        return out;
                    }
                    let at = stack.len();
                    stack.extend(lex::array(k).filter_map(|x| Some((lex::reference(x, 0)?.0, res))));
                    stack[at..].reverse();
                }
                None if d.starts_with(b"<<") => out.push(make(n, Page { dict: d, resources: res })),
                None => {}
            }
        }
        out
    }

    /// The page tree without opening the objects at its bottom. A node whose
    /// /Count equals its number of kids can only have pages as kids, so those
    /// are taken on trust; `look` finds out later, on whatever thread, and if
    /// it ever says `Tree` the trust was misplaced and `pages` must be used.
    /// Otherwise the result is exactly that of `pages`.
    pub(crate) fn leaves(&self) -> Vec<Leaf<'_>> {
        crate::span!(1);
        let mut out = Vec::new();
        let Some((top, _)) = lex::get(self.obj(self.root), b"Pages").and_then(|b| lex::reference(b, 0))
        else {
            return out;
        };
        let mut seen = vec![0u64; self.count / 64 + 1];
        let mut stack: Vec<(Leaf, bool)> = vec![(Leaf { num: top, inherited: b"<<>>" }, false)];
        while let Some((leaf, trusted)) = stack.pop() {
            let n = leaf.num;
            let Some(w) = seen.get_mut(n as usize / 64) else { continue };
            if *w >> (n % 64) & 1 == 1 {
                continue;
            }
            *w |= 1 << (n % 64);
            if trusted {
                out.push(leaf);
                continue;
            }
            let (kids, res, count) = self.node(leaf);
            let Some(k) = kids else {
                out.push(leaf);
                continue;
            };
            if !self.spend(8 * lex::skip(k, 0)) {
                return out;
            }
            let at = stack.len();
            stack.extend(lex::array(k).filter_map(|x| {
                Some((Leaf { num: lex::reference(x, 0)?.0, inherited: res }, false))
            }));
            let trust = count == Some(stack.len() - at);
            stack[at..].iter_mut().for_each(|x| x.1 = trust);
            stack[at..].reverse();
        }
        out
    }

    /// (/Kids, resources in force, /Count) of a page-tree node.
    fn node<'s>(&'s self, l: Leaf<'s>) -> (Option<&'s [u8]>, &'s [u8], Option<usize>) {
        let (mut kids, mut res, mut count) = (None, l.inherited, None);
        let mut it = lex::dict(self.obj(l.num));
        for (k, v) in it.by_ref() {
            match k {
                b"Kids" => kids = Some(self.resolve(v)),
                b"Resources" => res = self.resolve(v),
                b"Count" => count = lex::uint(v, 0).map(|c| c.0),
                _ => {}
            }
        }
        self.spend(256 + it.at());
        (kids, res, count)
    }

    pub(crate) fn look<'s>(&'s self, l: Leaf<'s>) -> Node<'s> {
        if !self.spend(256) {
            return Node::Page(Page { dict: b"<<>>", resources: b"<<>>" }); // it counts, but is not read
        }
        let dict = self.obj(l.num);
        match self.node(l) {
            (Some(_), ..) => Node::Tree,
            (None, resources, _) if dict.starts_with(b"<<") => Node::Page(Page { dict, resources }),
            _ => Node::Nothing,
        }
    }

    /// `pages` in the form of `leaves`, for trees that lie.
    pub(crate) fn pages_as_leaves(&self) -> Vec<Leaf<'_>> {
        self.pages_from(|num, p| Leaf { num, inherited: p.resources })
    }

    /// Rough cost of a page in nanoseconds, from the size of its content and
    /// of the forms it can call.
    pub(crate) fn weigh(&self, l: Leaf) -> usize {
        let len = |x: &[u8]| {
            let n = lex::reference(x, 0).and_then(|r| self.get(self.obj(r.0), b"Length"));
            n.and_then(|n| lex::uint(n, 0)).map_or(0, |n| n.0.min(self.data.len()))
        };
        let Node::Page(p) = self.look(l) else { return 0 };
        let mut sum = 40_000; // dictionaries, and its share of the fonts
        if let Some(c) = lex::get(p.dict, b"Contents") {
            let d = self.resolve(c);
            sum += if d.starts_with(b"[") { lex::array(d).take(64).map(len).sum() } else { len(c) } * 10;
        }
        if let Some(x) = self.get(p.resources, b"XObject") {
            // One big form, or hundreds of small ones: both happen.
            for (k, (_, v)) in lex::dict(x).take(1000).enumerate() {
                sum += 5000;
                if k < 8 {
                    let form = lex::reference(v, 0).is_some_and(|r| {
                        lex::get(self.obj(r.0), b"Subtype").and_then(lex::name) == Some(b"Form")
                    });
                    sum += if form { len(v) * 10 } else { 0 };
                }
            }
        }
        sum
    }

    pub fn font(&self, num: u32) -> Arc<OnceLock<Font>> {
        let cell = self.fonts.lock().unwrap().entry(num).or_default().clone();
        cell.get_or_init(|| Font::load(self, self.obj(num)));
        cell
    }
}

impl ObjStm {
    /// All (object number, start in `data`) pairs.
    fn pairs(&self) -> impl Iterator<Item = (u32, usize)> + '_ {
        let (d, mut i) = (&self.data[..], 0);
        (0..self.n).map_while(move |_| {
            let (p, j) = self.pair_at(lex::ws(d, i))?;
            i = j;
            Some(p)
        })
    }

    /// The pair whose number starts at `i`, and the index past it.
    fn pair_at(&self, i: usize) -> Option<((u32, usize), usize)> {
        let d = &self.data[..];
        let (a, j) = lex::uint(d, i)?;
        let (o, j) = lex::uint(d, lex::ws(d, j))?;
        Some(((a as u32, self.first.saturating_add(o).min(d.len())), j))
    }

    /// Same as `pairs().nth(k)`, and how many bytes that walked over.
    fn pair(&self, k: usize) -> (Option<(u32, usize)>, usize) {
        if k >= self.n {
            return (None, 0);
        }
        if self.n > 1024 {
            return (self.table.get(k).copied(), 0);
        }
        #[cfg(target_feature = "avx2")]
        {
            use std::arch::x86_64::*;
            // Numbers starting before `i`, and whether a digit is at i - 1.
            let (mut i, mut seen, mut carry) = (0, 0usize, 0u32);
            let want = 2 * k;
            while i + 32 <= self.data.len() {
                // SAFETY: 32 bytes at `i` are in bounds; AVX2 is enabled.
                let (dig, blank) = unsafe {
                    let v = _mm256_loadu_si256(self.data.as_ptr().add(i) as *const __m256i);
                    let d = _mm256_sub_epi8(v, _mm256_set1_epi8(b'0' as i8));
                    let dig = _mm256_cmpeq_epi8(_mm256_min_epu8(d, _mm256_set1_epi8(9)), d);
                    let eq = |c: u8| _mm256_cmpeq_epi8(v, _mm256_set1_epi8(c as i8));
                    let blank = _mm256_or_si256(eq(b' '), _mm256_or_si256(eq(b'\n'), eq(b'\r')));
                    (_mm256_movemask_epi8(dig) as u32, _mm256_movemask_epi8(blank) as u32)
                };
                let mut starts = dig & !(dig << 1 | carry);
                let here = starts.count_ones() as usize;
                let mut strange = !(dig | blank);
                if seen + here > want {
                    for _ in seen..want {
                        starts &= starts - 1;
                    }
                    strange &= (starts & starts.wrapping_neg()) - 1; // before the hit
                    if strange == 0 {
                        return (self.pair_at(i + starts.trailing_zeros() as usize).map(|p| p.0), i);
                    }
                }
                if strange != 0 {
                    break; // comments, signs, junk: leave it to the slow way
                }
                seen += here;
                carry = dig >> 31;
                i += 32;
            }
        }
        let (mut p, mut at) = (None, 0);
        for _ in 0..=k {
            let Some((q, j)) = self.pair_at(lex::ws(&self.data, at)) else { return (None, at) };
            (p, at) = (Some(q), j);
        }
        (p, at)
    }
}

/// One `oooooooooo ggggg n` + two blanks: (offset, is free). None if the entry
/// is written in any other way.
#[inline(always)]
fn entry20(e: &[u8; 20]) -> Option<(u64, bool)> {
    let w = |i: usize| u64::from_le_bytes(e[i..i + 8].try_into().unwrap());
    // XOR turns digits into 0..=9 and the blank at byte 10 into 0.
    let (a, b) = (w(0) ^ 0x3030_3030_3030_3030, w(8) ^ 0x3030_3030_3020_3030);
    const SIX: u64 = 0x0606_0606_0606_0606;
    const F: u64 = 0xf0f0_f0f0_f0f0_f0f0;
    let bad = (a | b | (a & !F).wrapping_add(SIX) | (b & !F).wrapping_add(SIX)) & F | b & 0xff_0000;
    let blank = |c: u8| c == b' ' || c == b'\n' || c == b'\r';
    if bad != 0 || e[16] != b' ' || !(e[17] == b'n' || e[17] == b'f') || !blank(e[18]) || !blank(e[19]) {
        return None;
    }
    let v = a.wrapping_mul(10).wrapping_add(a >> 8) & 0x00ff_00ff_00ff_00ff;
    let v = v.wrapping_mul(100).wrapping_add(v >> 16) & 0x0000_ffff_0000_ffff;
    let v = v.wrapping_mul(10000).wrapping_add(v >> 32) & 0xffff_ffff;
    Some((v * 100 + (b & 15) * 10 + (b >> 8 & 15), e[17] == b'f'))
}

/// `lex::ws`, but None if there is no end in sight: an object may be asked for
/// a million times, and megabytes of blanks in it be crossed each time.
#[inline]
fn blanks(b: &[u8], i: usize) -> Option<usize> {
    let end = i.saturating_add(GAP);
    let e = lex::ws(&b[..end.min(b.len())], i);
    (e < end).then_some(e)
}

fn obj_header(b: &[u8], at: usize) -> Option<(u32, usize)> {
    if at >= b.len() {
        return None;
    }
    let (n, j) = lex::uint(b, blanks(b, at)?)?;
    let (_, j) = lex::uint(b, blanks(b, j)?)?;
    let j = blanks(b, j)?;
    b[j..].starts_with(b"obj").then_some(())?;
    Some((n as u32, blanks(b, j + 3)?))
}

fn unpredict(d: &mut Vec<u8>, pred: usize, row: usize, bpp: usize) {
    let row = row.min(d.len()); // a longer row is never complete anyway
    if row == 0 {
        return;
    }
    if pred == 2 {
        for r in d.chunks_mut(row) {
            for i in bpp..r.len() {
                r[i] = r[i].wrapping_add(r[i - bpp]);
            }
        }
        return;
    }
    let n = d.len().div_ceil(row + 1);
    let mut o = vec![0u8; (n + 1) * row]; // a zero row sits above the first
    for (k, src) in d.chunks(row + 1).enumerate() {
        let (up, cur) = o[k * row..].split_at_mut(row);
        let src_row = &src[1..];
        for i in 0..src_row.len() {
            let a = if i >= bpp { cur[i - bpp] } else { 0 };
            let (b, c) = (up[i], if i >= bpp { up[i - bpp] } else { 0 });
            let p = match src[0] {
                1 => a,
                2 => b,
                3 => ((a as u16 + b as u16) / 2) as u8,
                4 => {
                    let e = a as i16 + b as i16 - c as i16;
                    let (x, y, z) = ((e - a as i16).abs(), (e - b as i16).abs(), (e - c as i16).abs());
                    if x <= y && x <= z { a } else if y <= z { b } else { c }
                }
                _ => 0,
            };
            cur[i] = src_row[i].wrapping_add(p);
        }
    }
    o.drain(..row);
    *d = o;
}

fn lzw(src: &[u8], out: &mut Vec<u8>, early: usize) {
    let mut tab: Vec<(u32, u32)> = Vec::with_capacity(4096); // (start in out, len)
    let (mut acc, mut nb, mut w) = (0u32, 0, 9);
    let mut prev: Option<(u32, u32)> = None;
    for &b in src {
        if out.len() > BIG {
            return;
        }
        acc = acc << 8 | b as u32;
        nb += 8;
        if nb < w {
            continue;
        }
        nb -= w;
        let c = (acc >> nb & ((1 << w) - 1)) as usize;
        if c == 256 {
            tab.clear();
            w = 9;
            prev = None;
            continue;
        }
        if c == 257 {
            return;
        }
        let at = out.len() as u32;
        if let Some((s, l)) = prev {
            if tab.len() < 4096 - 258 {
                tab.push((s, l + 1)); // the byte after `prev` is written below
            }
        }
        if c < 256 {
            out.push(c as u8);
        } else if let Some(&(s, l)) = tab.get(c - 258) {
            for i in s..s + l {
                out.push(out[i as usize]);
            }
        } else {
            return;
        }
        prev = Some((at, out.len() as u32 - at));
        // The entry for this code is added on the next round, hence the +1.
        w = match tab.len() + 258 + 1 + early - 1 {
            0..=511 => 9,
            512..=1023 => 10,
            1024..=2047 => 11,
            _ => 12,
        };
    }
}

fn a85(src: &[u8], out: &mut Vec<u8>) {
    let (mut v, mut n) = (0u32, 0);
    for &c in src {
        match c {
            _ if out.len() > BIG => return,
            b'z' if n == 0 => out.extend_from_slice(&[0; 4]),
            b'!'..=b'u' => {
                v = v.wrapping_mul(85).wrapping_add((c - b'!') as u32);
                n += 1;
                if n == 5 {
                    out.extend_from_slice(&v.to_be_bytes());
                    (v, n) = (0, 0);
                }
            }
            b'~' => break,
            _ => {}
        }
    }
    if n > 1 {
        for _ in n..5 {
            v = v.wrapping_mul(85).wrapping_add(84);
        }
        out.extend_from_slice(&v.to_be_bytes()[..n - 1]);
    }
}

fn runlength(src: &[u8], out: &mut Vec<u8>) {
    let mut i = 0;
    while i < src.len() && src[i] != 128 && out.len() <= BIG {
        let n = src[i] as usize;
        if n < 128 {
            let e = (i + 2 + n).min(src.len());
            out.extend_from_slice(&src[i + 1..e]);
            i = e;
        } else {
            let Some(&b) = src.get(i + 1) else { break };
            out.resize(out.len() + 257 - n, b);
            i += 2;
        }
    }
}
