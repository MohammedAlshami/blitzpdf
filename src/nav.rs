//! What a file says about itself besides the page content: outline (bookmarks),
//! links, hidden layers and the structure tree of tagged files.

use crate::doc::{Doc, Page};
use crate::layout::{carry, rect, view, Link};
use crate::lex;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug)]
pub struct Heading {
    pub title: String,
    /// 0 for the outermost.
    pub level: usize,
    /// Page index and height on that page.
    pub target: Option<(usize, f32)>,
}

pub(crate) struct Nav<'d> {
    doc: &'d Doc<'d>,
    root: &'d [u8],
    index: HashMap<u32, usize>,
    pages: Vec<&'d [u8]>,
    named: HashMap<Vec<u8>, &'d [u8]>,
    /// Object numbers of layers that are switched off.
    pub hidden: HashSet<u32>,
    /// Strings in encrypted files are encrypted too; not supported yet.
    readable: bool,
}

/// A text string object as text (UTF-16, UTF-8 or Latin).
pub(crate) fn text(v: &[u8]) -> String {
    let mut b = Vec::new();
    match v.first() {
        Some(b'(') => {
            lex::unescape(v, 0, &mut b);
        }
        Some(b'<') if v.get(1) != Some(&b'<') => lex::hex(&v[1..], &mut b),
        _ => return String::new(),
    }
    match &b[..] {
        [0xfe, 0xff, r @ ..] => utf16(r, u16::from_be_bytes),
        [0xff, 0xfe, r @ ..] => utf16(r, u16::from_le_bytes),
        [0xef, 0xbb, 0xbf, r @ ..] => String::from_utf8_lossy(r).into_owned(),
        r => r.iter().map(|&c| crate::font::doc_char(c)).collect(),
    }
}
fn utf16(b: &[u8], make: fn([u8; 2]) -> u16) -> String {
    let units = b.chunks_exact(2).map(|c| make([c[0], c[1]]));
    char::decode_utf16(units).map(|c| c.unwrap_or('\u{fffd}')).collect()
}

const MANY: usize = 200_000;

impl<'d> Nav<'d> {
    pub fn new(doc: &'d Doc<'d>, list: &[(u32, Page<'d>)]) -> Self {
        let root = doc.root();
        let mut nav = Nav {
            doc,
            root,
            index: list.iter().enumerate().map(|(k, p)| (p.0, k)).collect(),
            pages: list.iter().map(|p| p.1.dict).collect(),
            named: HashMap::new(),
            hidden: HashSet::new(),
            readable: !doc.encrypted(),
        };
        if let Some(d) = doc.get(root, b"Dests") {
            nav.named.extend(lex::dict(d).map(|(k, v)| (lex::plain_name(k), v)));
        }
        if let Some(d) = doc.get(root, b"Names").and_then(|n| doc.get(n, b"Dests")) {
            nav.name_tree(d);
        }
        let off = doc.get(root, b"OCProperties").and_then(|o| doc.get(o, b"D")).and_then(|d| doc.get(d, b"OFF"));
        nav.hidden = off.map_or(HashSet::new(), |a| lex::array(a).filter_map(|x| Some(lex::reference(x, 0)?.0)).collect());
        nav
    }

    fn name_tree(&mut self, top: &'d [u8]) {
        let (mut stack, mut seen) = (vec![top], HashSet::new());
        while let Some(d) = stack.pop() {
            if !seen.insert(d.as_ptr()) || seen.len() > MANY || self.named.len() > MANY {
                continue;
            }
            // Any number of nodes may share one list.
            if let Some(a) = self.doc.get(d, b"Names").filter(|a| self.doc.spend(8 * lex::skip(a, 0))) {
                let mut it = lex::array(a);
                while let (Some(k), Some(v)) = (it.next(), it.next()) {
                    self.named.insert(key(k), v);
                }
            }
            if let Some(k) = self.doc.get(d, b"Kids").filter(|k| self.doc.spend(8 * lex::skip(k, 0))) {
                stack.extend(lex::array(k).map(|x| self.doc.resolve(x)));
            }
        }
    }

    /// Where a destination (array, name or string) or a GoTo action leads.
    fn target(&self, d: &'d [u8]) -> Option<(usize, f32)> {
        let mut v = self.doc.get(d, b"Dest").or_else(|| {
            let a = self.doc.get(d, b"A")?;
            (self.doc.get(a, b"S").and_then(lex::name) == Some(b"GoTo")).then(|| self.doc.get(a, b"D"))?
        })?;
        for _ in 0..4 {
            v = match v.first()? {
                b'[' => break,
                b'/' => self.named.get(&lex::plain_name(lex::name(v)?))?,
                b'<' if v.starts_with(b"<<") => self.doc.get(v, b"D")?,
                _ => self.named.get(&key(v))?,
            };
            v = self.doc.resolve(v);
        }
        let mut it = lex::array(v);
        let first = it.next()?;
        let page = match lex::reference(first, 0) {
            Some((n, _)) => *self.index.get(&n)?,
            None => lex::num(first)? as usize,
        };
        let (m, ..) = view(self.doc, self.pages.get(page)?);
        let kind = it.next().and_then(lex::name).unwrap_or(b"");
        let mut n = it.map(|x| lex::num(self.doc.resolve(x)).unwrap_or(f32::NAN));
        let (x, y) = match kind {
            b"XYZ" => (n.next().unwrap_or(0.0), n.next()?),
            b"FitH" | b"FitBH" => (0.0, n.next()?),
            b"FitR" => (n.next()?, n.nth(2)?),
            _ => return Some((page, 0.0)),
        };
        let (x, y) = (if x.is_nan() { 0.0 } else { x }, y);
        let y = if y.is_nan() { 0.0 } else { x * m[1] + y * m[3] + m[5] };
        Some((page, y))
    }

    pub fn links(&self, page: &'d [u8], m: &[f32; 6]) -> Vec<Link> {
        let mut out = Vec::new();
        for a in self.doc.get(page, b"Annots").into_iter().flat_map(lex::array).take(MANY) {
            if !self.doc.spend(512) {
                break;
            }
            let a = self.doc.resolve(a);
            if self.doc.get(a, b"Subtype").and_then(lex::name) != Some(b"Link") {
                continue;
            }
            let Some(r) = self.doc.get(a, b"Rect").and_then(|r| rect(self.doc, r)) else { continue };
            let uri = self.doc.get(a, b"A").and_then(|x| self.doc.get(x, b"URI")).filter(|_| self.readable).and_then(|u| self.kept(u));
            let target = self.target(a);
            if (uri.is_some() || target.is_some()) && self.doc.hold(size_of::<Link>()) {
                out.push(Link { bbox: carry(m, &r), uri, target });
            }
        }
        out
    }

    /// A string of the file as text that stays: paid for, as many places may
    /// refer to the same long one.
    fn kept(&self, v: &[u8]) -> Option<String> {
        let n = lex::skip(v, 0);
        (self.doc.spend(8 * n) && self.doc.hold(2 * n)).then(|| text(v))
    }

    pub fn outline(&self) -> Vec<Heading> {
        let mut out = Vec::new();
        if !self.readable {
            return out;
        }
        let first = |d: &'d [u8]| lex::get(d, b"First").and_then(|f| Some(lex::reference(f, 0)?.0));
        let mut stack: Vec<(u32, usize)> = self.doc.get(self.root, b"Outlines").and_then(first).map(|n| (n, 0)).into_iter().collect();
        let mut seen = HashSet::new();
        while let Some((n, level)) = stack.pop() {
            if !seen.insert(n) || out.len() > MANY {
                continue;
            }
            let d = self.doc.obj(n);
            let title = self.doc.get(d, b"Title").and_then(|t| self.kept(t)).unwrap_or_default();
            let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
            out.push(Heading { title, level, target: self.target(d) });
            if let Some((n, _)) = lex::get(d, b"Next").and_then(|x| lex::reference(x, 0)) {
                stack.push((n, level));
            }
            if let Some(n) = first(d) {
                stack.push((n, level + 1));
            }
        }
        out
    }

    /// (page, marked-content id) -> the role of the element it belongs to.
    pub fn roles(&self) -> HashMap<(usize, i32), String> {
        let doc = self.doc;
        let mut out = HashMap::new();
        let Some(tree) = doc.get(self.root, b"StructTreeRoot") else { return out };
        let map: HashMap<&[u8], &[u8]> = doc.get(tree, b"RoleMap").map_or(HashMap::new(), |d| {
            lex::dict(d).filter_map(|(k, v)| Some((k, lex::name(doc.resolve(v))?))).collect()
        });
        // (element or marked-content id, page, role)
        let mut stack: Vec<(&[u8], Option<usize>, &[u8])> = vec![(lex::get(tree, b"K").unwrap_or(b""), None, b"")];
        let mut seen = HashSet::new();
        while let Some((v, page, role)) = stack.pop() {
            if out.len() > 4 * MANY || !doc.spend(64) {
                break;
            }
            if let Some((n, _)) = lex::reference(v, 0) {
                if !seen.insert(n) {
                    continue;
                }
            }
            let v = doc.resolve(v);
            match v.first() {
                Some(b'[') => {
                    if !doc.spend(16 * lex::skip(v, 0)) {
                        break;
                    }
                    stack.extend(lex::array(v).map(|x| (x, page, role)));
                }
                Some(b'<') => {
                    let on = lex::get(v, b"Pg").and_then(|p| self.index.get(&lex::reference(p, 0)?.0).copied()).or(page);
                    if let (Some(m), Some(p)) = (doc.get(v, b"MCID").and_then(lex::num), on) {
                        out.insert((p, m as i32), String::from_utf8_lossy(role).into_owned());
                    }
                    let mut own = doc.get(v, b"S").and_then(lex::name).map_or(role, |n| &n[..n.len().min(128)]);
                    for _ in 0..8 {
                        match map.get(own) {
                            Some(r) if *r != own => own = r,
                            _ => break,
                        }
                    }
                    // A span says nothing: what counts is what it is in.
                    if matches!(own, b"Span" | b"Link" | b"Reference" | b"NonStruct") && !role.is_empty() {
                        own = role;
                    }
                    if let Some(k) = lex::get(v, b"K") {
                        stack.push((k, on, own));
                    }
                }
                Some(b'0'..=b'9') => {
                    if let (Some(m), Some(p)) = (lex::num(v), page) {
                        out.insert((p, m as i32), String::from_utf8_lossy(role).into_owned());
                    }
                }
                _ => {}
            }
        }
        out
    }
}

/// The bytes of a string, as a key.
fn key(v: &[u8]) -> Vec<u8> {
    let mut b = Vec::new();
    match v.first() {
        Some(b'(') => {
            lex::unescape(v, 0, &mut b);
        }
        Some(b'<') => lex::hex(&v[1..], &mut b),
        _ => {}
    }
    b
}
