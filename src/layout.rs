//! Page content -> characters with positions, lines, boxes and pictures.
//!
//! The text path (`interp`) skips everything it can. This one is the opposite:
//! it reads every operator in order and keeps what a program needs that wants
//! to *understand* a page. It is simple on purpose and has no unsafe code.
//!
//! Coordinates: points, origin at the top left corner of the visible page
//! (crop box, page rotation applied), y grows downwards.

use crate::doc::{Doc, Page as DocPage};
use crate::font::{Font, LONG};
use crate::lex;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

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
fn at(m: &M, x: f32, y: f32) -> (f32, f32) {
    (x * m[0] + y * m[2] + m[4], x * m[1] + y * m[3] + m[5])
}

/// What separates a character from the one drawn before it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Gap {
    None,
    /// A word space, drawn or left open.
    Space,
    /// It stands on another line, or far to the left.
    Jump,
}

#[derive(Clone, Copy, Debug)]
pub struct Char {
    /// U+FFFD if the file does not say what the glyph means; see `code`.
    pub ch: char,
    /// The character code in its font.
    pub code: u16,
    /// Index into `Layout::fonts`.
    pub font: u16,
    /// From pen position to pen position (advance width, not ink).
    pub x0: f32,
    pub x1: f32,
    /// The baseline.
    pub y: f32,
    /// Font size as it appears on the page.
    pub size: f32,
    /// Writing direction in degrees, counterclockwise; 0 is normal text.
    pub angle: i16,
    pub gap: Gap,
    /// A blank was drawn before it; otherwise a gap is only a move of the pen.
    pub drawn: bool,
    /// Drawn twice or outlined to look bold.
    pub fake_bold: bool,
    /// Invisible (the text layer of a scan, a hidden layer) or off the page.
    pub hidden: bool,
    /// Fill colour, 0xRRGGBB.
    pub color: u32,
    /// `ch` was read from the shape of the glyph, against or without the file's
    /// own word.
    pub guessed: bool,
    /// Marked-content id: the link to the structure tree. -1 if none.
    pub mcid: i32,
}

#[derive(Clone, Debug, Default)]
pub struct FontInfo {
    /// As in the file, with the subset tag ("ABCDEF+Times-Roman").
    pub name: String,
    pub bold: bool,
    pub italic: bool,
    pub fixed: bool,
    pub serif: bool,
    pub symbolic: bool,
    /// Drawn by little programs (Type 3): the size may mean nothing.
    pub type3: bool,
    /// Object number of the font dictionary, 0 if it has none.
    pub object: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// One straight stroke.
    Line,
    Rect,
    /// Anything else: curves, polygons.
    Path,
}

#[derive(Clone, Copy, Debug)]
pub struct Shape {
    pub kind: Kind,
    /// x0, y0, x1, y1, cut to the clip region.
    pub bbox: [f32; 4],
    pub fill: Option<u32>,
    pub stroke: Option<u32>,
    pub width: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Picture {
    pub bbox: [f32; 4],
    /// Object number for `Layout`'s `image` function; 0 for inline images.
    pub object: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug)]
pub struct Link {
    pub bbox: [f32; 4],
    pub uri: Option<String>,
    /// Page index and height on that page.
    pub target: Option<(usize, f32)>,
}

#[derive(Default, Debug)]
pub struct Page {
    pub width: f32,
    pub height: f32,
    pub chars: Vec<Char>,
    pub shapes: Vec<Shape>,
    pub pictures: Vec<Picture>,
    pub links: Vec<Link>,
}

#[derive(Default, Debug)]
pub struct Layout {
    pub pages: Vec<Page>,
    pub fonts: Vec<FontInfo>,
    pub outline: Vec<crate::nav::Heading>,
    /// (page, marked-content id) -> role in the structure tree ("H1", "P"...).
    pub roles: HashMap<(usize, i32), String>,
}

/// Drawings with more pieces than this are not going to be tables.
const SHAPES: usize = 100_000;
/// More open marked-content sections than this are only counted.
const MARKS: usize = 10_000;
/// Memory for a character: itself, and its entry in `Reader::places`.
const CHAR: usize = 100;
/// The memory for characters is asked for in lots of this many.
const LOT: usize = 1 << 16;

/// Reads the whole document. `threads == 0`: one per core, few for small files.
pub fn layout(data: &[u8], threads: usize) -> Result<Layout, &'static str> {
    let doc = Doc::open(data)?;
    layout_of(&doc, threads)
}

pub fn layout_of(doc: &Doc, threads: usize) -> Result<Layout, &'static str> {
    let list = doc.numbered_pages();
    let fonts = Fonts::default();
    let nav = crate::nav::Nav::new(doc, &list);
    let mut pages: Vec<Page> = (0..list.len()).map(|_| Page::default()).collect();
    let cores = if cfg!(target_family = "wasm") { 1 } else { std::thread::available_parallelism().map_or(1, |n| n.get()) };
    let n = if threads == 0 { cores.min(list.len().div_ceil(4)) } else { threads }.clamp(1, list.len().max(1));
    if n == 1 {
        for (out, p) in pages.iter_mut().zip(&list) {
            *out = page(doc, &p.1, &fonts, &nav);
        }
    } else {
        // Every n-th page to the same thread: heavy pages tend to be neighbours.
        let mut lots: Vec<Vec<(usize, &mut Page)>> = (0..n).map(|_| Vec::new()).collect();
        for (k, p) in pages.iter_mut().enumerate() {
            lots[k % n].push((k, p));
        }
        std::thread::scope(|s| {
            for lot in lots {
                let (fonts, nav, list) = (&fonts, &nav, &list);
                s.spawn(move || {
                    for (k, out) in lot {
                        *out = page(doc, &list[k].1, fonts, nav);
                    }
                });
            }
        });
    }
    let fonts = fonts.0.into_inner().unwrap_or_else(|e| e.into_inner()).info;
    crate::shape::repair(doc, &mut pages, &fonts);
    let (outline, roles) = (nav.outline(), nav.roles());
    Ok(Layout { pages, fonts, outline, roles })
}

/// All fonts of the document, numbered in the order they are met.
#[derive(Default)]
struct Fonts(std::sync::Mutex<FontList>);
#[derive(Default)]
struct FontList {
    by_object: HashMap<u32, u16>,
    info: Vec<FontInfo>,
}

type Cell = Arc<OnceLock<Font>>;

impl Fonts {
    fn add(&self, doc: &Doc, value: &[u8]) -> (Cell, u16, FontInfo) {
        let num = lex::reference(value, 0).map_or(0, |r| r.0);
        let dict = doc.resolve(value);
        let cell = if num != 0 { doc.font(num) } else { Arc::new(OnceLock::from(Font::load(doc, dict))) };
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&k) = g.by_object.get(&num).filter(|_| num != 0) {
            return (cell, k, g.info[k as usize].clone());
        }
        let info = FontInfo { object: num, ..describe(doc, dict) };
        let k = g.info.len().min(u16::MAX as usize) as u16;
        if g.info.len() <= k as usize {
            g.info.push(info.clone());
        }
        g.by_object.insert(num, k);
        (cell, k, info)
    }
}

fn describe(doc: &Doc, d: &[u8]) -> FontInfo {
    let name = doc.get(d, b"BaseFont").or_else(|| doc.get(d, b"Name")).and_then(lex::name).unwrap_or(b"");
    let name = String::from_utf8_lossy(&lex::plain_name(name)).into_owned();
    let below = doc.get(d, b"DescendantFonts").and_then(|a| lex::array(a).next()).map(|x| doc.resolve(x));
    let desc = doc.get(below.unwrap_or(d), b"FontDescriptor").unwrap_or(b"");
    let number = |k: &[u8]| doc.get(desc, k).and_then(lex::num).unwrap_or(0.0);
    let flags = number(b"Flags") as u32;
    let low = name.to_ascii_lowercase();
    let has = |w: &[&str]| w.iter().any(|w| low.contains(w));
    FontInfo {
        bold: has(&["bold", "black", "heavy", "semibold", "demi"]) || low.ends_with(".b") || flags >> 18 & 1 == 1 || number(b"FontWeight") >= 600.0,
        italic: has(&["italic", "oblique", "slanted"]) || low.ends_with(".i") || flags >> 6 & 1 == 1 || number(b"ItalicAngle").abs() > 2.0,
        fixed: flags & 1 == 1,
        serif: flags >> 1 & 1 == 1,
        symbolic: flags >> 2 & 1 == 1,
        type3: doc.get(d, b"Subtype").and_then(lex::name) == Some(b"Type3"),
        name,
        object: 0,
    }
}

/// The attribute of a page, or of the nearest node above that has it.
pub(crate) fn inherited<'d>(doc: &'d Doc<'d>, mut d: &'d [u8], key: &[u8]) -> Option<&'d [u8]> {
    for _ in 0..32 {
        if let Some(v) = doc.get(d, key).filter(|v| !v.starts_with(b"null")) {
            return Some(v);
        }
        d = doc.get(d, b"Parent")?;
    }
    None
}

pub(crate) fn rect(doc: &Doc, v: &[u8]) -> Option<[f32; 4]> {
    let n: Vec<f32> = lex::array(v).take(4).filter_map(|x| lex::num(doc.resolve(x))).collect();
    let &[a, b, c, d] = &n[..] else { return None };
    Some([a.min(c), b.min(d), a.max(c), b.max(d)])
}

/// Page space -> what the reader sees, and the size of that.
pub(crate) fn view(doc: &Doc, d: &[u8]) -> (M, f32, f32) {
    const LETTER: [f32; 4] = [0.0, 0.0, 612.0, 792.0];
    let solid = |r: &[f32; 4]| r[2] - r[0] > 1.0 && r[3] - r[1] > 1.0;
    let boxed = |k: &[u8]| inherited(doc, d, k).and_then(|v| rect(doc, v)).filter(solid);
    let media = boxed(b"MediaBox").unwrap_or(LETTER);
    let crop = boxed(b"CropBox").map(|c| cut(&c, &media)).filter(solid).unwrap_or(media);
    let turn = inherited(doc, d, b"Rotate").and_then(lex::num).unwrap_or(0.0) as i32;
    let [x0, y0, x1, y1] = crop;
    let (w, h) = (x1 - x0, y1 - y0);
    match turn.rem_euclid(360) / 90 {
        1 => ([0.0, 1.0, 1.0, 0.0, -y0, -x0], h, w),
        2 => ([-1.0, 0.0, 0.0, 1.0, x1, -y0], w, h),
        3 => ([0.0, -1.0, -1.0, 0.0, y1, x1], h, w),
        _ => ([1.0, 0.0, 0.0, -1.0, -x0, y1], w, h),
    }
}

fn cut(a: &[f32; 4], b: &[f32; 4]) -> [f32; 4] {
    [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])]
}

/// The box around a box after a transformation.
pub(crate) fn carry(m: &M, r: &[f32; 4]) -> [f32; 4] {
    let p = [at(m, r[0], r[1]), at(m, r[2], r[1]), at(m, r[0], r[3]), at(m, r[2], r[3])];
    let mut o = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for (x, y) in p {
        o = [o[0].min(x), o[1].min(y), o[2].max(x), o[3].max(y)];
    }
    o
}

#[derive(Clone, Copy)]
struct State {
    ctm: M,
    /// Index into `Reader::fonts`.
    font: usize,
    fs: f32,
    tc: f32,
    tw: f32,
    th: f32,
    tl: f32,
    rise: f32,
    mode: u8,
    fill: u32,
    stroke: u32,
    width: f32,
    clip: [f32; 4],
}

enum Arg<'a> {
    Num(f32),
    Obj(&'a [u8]),
}

/// One marked-content section that is still open.
struct Mark {
    mcid: i32,
    hidden: bool,
    /// Replacement text, and where the characters it replaces begin.
    text: Option<(String, usize)>,
}

/// A piece of a path: its box, and whether it is a plain line or rectangle.
struct Sub {
    b: [f32; 4],
    points: u32,
    kind: Kind,
    first: (f32, f32),
}

struct Reader<'d, 'a> {
    doc: &'d Doc<'d>,
    all: &'a Fonts,
    hidden_layers: &'a HashSet<u32>,
    /// Only what is not on the page counts as hidden.
    plain: bool,
    fonts: Vec<(Cell, u16, bool)>,
    by_object: HashMap<u32, usize>,
    out: Page,
    st: State,
    tm: M,
    tlm: M,
    /// End of the last character: x, y along its baseline.
    pen: Option<(f32, f32)>,
    blank: bool,
    marks: Vec<Mark>,
    /// How many of `marks` have a replacement text, and how many more are open
    /// than are kept there.
    texts: usize,
    more_marks: usize,
    /// Characters that memory has been asked for; whether it was refused.
    paid: usize,
    full: bool,
    open_forms: Vec<u32>,
    /// Characters already drawn, by place: finds text printed twice.
    places: HashMap<u64, u32, Quick>,
}

/// Hashes one number with a multiplication: the standard hash took a quarter of
/// the time. The seed is random, so a file cannot be made to collide.
#[derive(Clone)]
struct Quick(u64);
impl Default for Quick {
    fn default() -> Quick {
        static SEED: OnceLock<u64> = OnceLock::new();
        Quick(*SEED.get_or_init(|| std::hash::BuildHasher::hash_one(&std::hash::RandomState::new(), 1)))
    }
}
impl std::hash::BuildHasher for Quick {
    type Hasher = Quick;
    fn build_hasher(&self) -> Quick {
        self.clone()
    }
}
impl std::hash::Hasher for Quick {
    fn write(&mut self, b: &[u8]) {
        b.iter().for_each(|&b| self.write_u64(b as u64));
    }
    fn write_u64(&mut self, v: u64) {
        let m = (self.0 ^ v) as u128 * 0x9e37_79b9_7f4a_7c15;
        self.0 = m as u64 ^ (m >> 64) as u64;
    }
    fn finish(&self) -> u64 {
        self.0
    }
}

/// Resources by name, looked up once per content stream.
type Names<'d> = HashMap<&'d [u8], &'d [u8]>;
struct Res<'d> {
    list: Vec<&'d [u8]>,
    maps: HashMap<&'static [u8], Names<'d>>,
}
impl<'d> Res<'d> {
    fn get(&mut self, doc: &'d Doc<'d>, kind: &'static [u8], name: &[u8]) -> Option<&'d [u8]> {
        let list = &self.list;
        let map = self.maps.entry(kind).or_insert_with(|| {
            let mut m = Names::new();
            // The innermost dictionary wins; the ones around it help out.
            for r in list.iter().rev() {
                if let Some(d) = doc.get(r, kind) {
                    let mut it = lex::dict(d);
                    m.extend(it.by_ref());
                    // Done again for every form that is shown.
                    if !doc.spend(64 + 8 * it.at()) {
                        break;
                    }
                }
            }
            m
        });
        if let Some(v) = map.get(name) {
            return Some(v);
        }
        if !doc.spend(16 * map.len()) {
            return None;
        }
        let want = lex::plain_name(name);
        map.iter().find(|(k, _)| (k.contains(&b'#') || name.contains(&b'#')) && lex::plain_name(k) == want).map(|(_, v)| *v)
    }
}

/// The characters of a page for `rtl::compose`: all that plain text has, also
/// the text layer of a scan. What is not on the page is marked as hidden, and
/// a glyph without any meaning has the character 0.
pub(crate) fn letters<'d>(doc: &'d Doc<'d>, p: &DocPage<'d>) -> Vec<Char> {
    let (fonts, none) = (Fonts::default(), HashSet::new());
    let (r, _) = read(doc, p, &fonts, &none, true);
    doc.release(CHAR * r.paid);
    r.out.chars
}

fn page<'d>(doc: &'d Doc<'d>, p: &DocPage<'d>, all: &Fonts, nav: &crate::nav::Nav<'d>) -> Page {
    let (mut r, ctm) = read(doc, p, all, &nav.hidden, false);
    let (width, height) = (r.out.width, r.out.height);
    // Characters are paid for in lots: a page with few takes no more than they need.
    doc.release(CHAR * r.paid.saturating_sub(r.out.chars.len()));
    let (drawn, seen) = (r.out.shapes.len() + r.out.pictures.len(), r.out.chars.len().saturating_sub(r.paid));
    if !doc.hold(CHAR * seen + size_of::<Shape>() * drawn) {
        r.out = Page { width, height, ..Page::default() };
    }
    r.out.links = nav.links(p.dict, &ctm);
    fix_type3(&mut r.out.chars, all);
    spread(&mut r.out.chars);
    r.out
}

fn read<'d, 'a>(doc: &'d Doc<'d>, p: &DocPage<'d>, all: &'a Fonts, hidden_layers: &'a HashSet<u32>, plain: bool) -> (Reader<'d, 'a>, M) {
    let (ctm, width, height) = view(doc, p.dict);
    let mut r = Reader {
        doc,
        all,
        hidden_layers,
        plain,
        fonts: Vec::new(),
        by_object: HashMap::new(),
        out: Page { width, height, ..Page::default() },
        st: State {
            ctm,
            font: usize::MAX,
            fs: 1.0,
            tc: 0.0,
            tw: 0.0,
            th: 1.0,
            tl: 0.0,
            rise: 0.0,
            mode: 0,
            fill: 0,
            stroke: 0,
            width: 1.0,
            clip: [0.0, 0.0, width, height],
        },
        tm: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        tlm: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        pen: None,
        blank: false,
        marks: Vec::new(),
        texts: 0,
        more_marks: 0,
        paid: 0,
        full: !doc.hold(0),
        open_forms: Vec::new(),
        places: HashMap::with_capacity_and_hasher(3000, Quick::default()),
    };
    let mut content = Vec::new();
    let mut add = |c: &[u8]| {
        if let Some((n, _)) = lex::reference(c, 0) {
            doc.stream(n, &mut content, usize::MAX);
            content.push(b' ');
        }
    };
    if let Some(c) = lex::get(p.dict, b"Contents") {
        let direct = doc.resolve(c);
        if direct.starts_with(b"[") {
            lex::array(direct).for_each(&mut add);
        } else {
            add(c);
        }
    }
    r.run(&content, Res { list: vec![p.resources], maps: HashMap::new() });
    (r, ctm)
}

/// Type 3 fonts may be defined at any scale: judge the size by the widths.
fn fix_type3(chars: &mut [Char], all: &Fonts) {
    let g = all.0.lock().unwrap_or_else(|e| e.into_inner());
    let mut sums: HashMap<(u16, u32), (f32, f32)> = HashMap::new();
    for c in chars.iter().filter(|c| g.info[c.font as usize].type3 && c.ch.is_ascii_lowercase()) {
        let s = sums.entry((c.font, c.size.to_bits())).or_default();
        *s = (s.0 + c.x1 - c.x0, s.1 + 1.0);
    }
    for c in chars.iter_mut() {
        if let Some(&(w, n)) = sums.get(&(c.font, c.size.to_bits())) {
            // Lower-case letters are a little under half an em wide.
            let guess = w / n / 0.46;
            if n >= 5.0 && guess > 0.0 && !(0.5..2.0).contains(&(c.size / guess)) {
                c.size = guess;
            }
        }
    }
}

fn byte(v: f32) -> u32 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u32
}
fn color(v: &[f32]) -> Option<u32> {
    match *v {
        [g] => Some(byte(g) * 0x10101),
        [r, g, b] => Some(byte(r) << 16 | byte(g) << 8 | byte(b)),
        [c, m, y, k] => Some(byte((1.0 - c) * (1.0 - k)) << 16 | byte((1.0 - m) * (1.0 - k)) << 8 | byte((1.0 - y) * (1.0 - k))),
        _ => None,
    }
}

impl<'d> Reader<'d, '_> {
    fn run(&mut self, b: &[u8], mut res: Res<'d>) {
        if !self.doc.spend(b.len()) {
            return;
        }
        let mut args: Vec<Arg> = Vec::with_capacity(8);
        let mut stack: Vec<State> = Vec::new();
        let marks = self.marks.len();
        let (mut path, mut pos): (Vec<Sub>, (f32, f32)) = (Vec::new(), (0.0, 0.0));
        let mut clip = false;
        let mut i = 0;
        loop {
            i = lex::ws(b, i);
            let Some(&c) = b.get(i).filter(|_| !self.full) else { break };
            let from = i;
            match c {
                b'0'..=b'9' | b'-' | b'+' | b'.' => {
                    let v = match lex::decimal(b, i) {
                        Some((v, e)) => {
                            i = e;
                            v
                        }
                        None => {
                            i = lex::token_end(b, i + 1);
                            lex::num(&b[from..i]).unwrap_or(0.0)
                        }
                    };
                    if args.len() < 64 {
                        args.push(Arg::Num(v));
                    }
                    continue;
                }
                b'/' | b'(' | b'[' | b'<' => {
                    i = match c {
                        b'(' => lex::skip_string(b, i),
                        b'/' => lex::token_end(b, i + 1),
                        _ => lex::skip(b, i),
                    }
                    .max(i + 1);
                    if args.len() < 64 {
                        args.push(Arg::Obj(&b[from..i.min(b.len())]));
                    }
                    continue;
                }
                _ => i = lex::token_end(b, i).max(i + 1),
            }
            let op = &b[from..i];
            // The last `N` operands as numbers.
            macro_rules! nums {
                ($n:literal) => {{
                    let mut v = [0f32; $n];
                    let k = args.len().saturating_sub($n);
                    for (v, a) in v.iter_mut().zip(&args[k..]) {
                        if let Arg::Num(x) = a {
                            *v = *x;
                        }
                    }
                    v
                }};
            }
            let last = match args.last() {
                Some(Arg::Obj(o)) => *o,
                _ => &b""[..],
            };
            match op {
                b"q" => {
                    if stack.len() < 4096 {
                        stack.push(self.st);
                    }
                }
                b"Q" => {
                    if let Some(s) = stack.pop() {
                        self.st = s;
                    }
                }
                b"cm" => self.st.ctm = mul(&nums!(6), &self.st.ctm),
                b"w" => self.st.width = nums!(1)[0],

                b"BT" => {
                    self.tm = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
                    self.tlm = self.tm;
                }
                b"Tm" => {
                    self.tm = nums!(6);
                    self.tlm = self.tm;
                }
                b"Td" | b"TD" => {
                    let [x, y] = nums!(2);
                    if op == b"TD" {
                        self.st.tl = -y;
                    }
                    self.next_line(x, y);
                }
                b"T*" => self.next_line(0.0, -self.st.tl),
                b"Tc" => self.st.tc = nums!(1)[0],
                b"Tw" => self.st.tw = nums!(1)[0],
                b"Tz" => self.st.th = nums!(1)[0] * 0.01,
                b"TL" => self.st.tl = nums!(1)[0],
                b"Ts" => self.st.rise = nums!(1)[0],
                b"Tr" => self.st.mode = nums!(1)[0] as u8,
                b"Tf" => {
                    self.st.fs = nums!(1)[0];
                    let name = args.iter().rev().find_map(|a| match a {
                        Arg::Obj(o) => lex::name(o),
                        _ => None,
                    });
                    if let Some(f) = name.and_then(|n| res.get(self.doc, b"Font", n)) {
                        self.st.font = self.font(f);
                    }
                }
                b"gs" => {
                    let g = lex::name(last).and_then(|n| res.get(self.doc, b"ExtGState", n)).map(|g| self.doc.resolve(g));
                    if let Some(f) = g.and_then(|g| self.doc.get(g, b"Font")) {
                        let mut it = lex::array(f);
                        if let (Some(f), Some(s)) = (it.next(), it.next().and_then(lex::num)) {
                            self.st.font = self.font(f);
                            self.st.fs = s;
                        }
                    }
                }
                b"Tj" => self.show(last),
                b"TJ" => self.show(last),
                b"'" => {
                    self.next_line(0.0, -self.st.tl);
                    self.show(last);
                }
                b"\"" => {
                    if let [.., Arg::Num(w), Arg::Num(c), _] = args[..] {
                        (self.st.tw, self.st.tc) = (w, c);
                    }
                    self.next_line(0.0, -self.st.tl);
                    self.show(last);
                }

                b"g" | b"rg" | b"k" | b"sc" | b"scn" | b"G" | b"RG" | b"K" | b"SC" | b"SCN" => {
                    let v: Vec<f32> = args.iter().filter_map(|a| if let Arg::Num(v) = a { Some(*v) } else { None }).collect();
                    // Patterns and the like: some middle grey.
                    let c = color(&v).unwrap_or(0x808080);
                    if op[0].is_ascii_lowercase() {
                        self.st.fill = c;
                    } else {
                        self.st.stroke = c;
                    }
                }
                b"cs" => self.st.fill = 0,
                b"CS" => self.st.stroke = 0,

                b"m" => {
                    let [x, y] = nums!(2);
                    pos = at(&self.st.ctm, x, y);
                    if path.len() < SHAPES {
                        path.push(Sub { b: [pos.0, pos.1, pos.0, pos.1], points: 1, kind: Kind::Line, first: pos });
                    }
                }
                b"l" | b"c" | b"v" | b"y" => {
                    let v = nums!(6);
                    let to = if op == b"l" { nums!(2) } else { [v[4], v[5]] };
                    let to = at(&self.st.ctm, to[0], to[1]);
                    if let Some(s) = path.last_mut() {
                        s.points += 1;
                        s.b = [s.b[0].min(to.0), s.b[1].min(to.1), s.b[2].max(to.0), s.b[3].max(to.1)];
                        // Mitred ends of a border are short slanted steps.
                        let (dx, dy) = ((to.0 - pos.0).abs(), (to.1 - pos.1).abs());
                        let straight = op == b"l" && (dx.min(dy) < 0.3 || dx.max(dy) < 1.5);
                        s.kind = match (s.points, straight) {
                            _ if op != b"l" => Kind::Path,
                            (2, _) => Kind::Line,
                            // Four or five corners, all steps along the axes.
                            (3..=5, true) if s.kind != Kind::Path => Kind::Rect,
                            _ => Kind::Path,
                        };
                    }
                    pos = to;
                }
                b"h" => {
                    if let Some(s) = path.last() {
                        pos = s.first;
                    }
                }
                b"re" => {
                    let [x, y, w, h] = nums!(4);
                    let r = carry(&self.st.ctm, &[x.min(x + w), y.min(y + h), x.max(x + w), y.max(y + h)]);
                    pos = at(&self.st.ctm, x, y);
                    if path.len() < SHAPES {
                        path.push(Sub { b: r, points: 5, kind: Kind::Rect, first: pos });
                    }
                }
                b"W" | b"W*" => clip = true,
                b"n" | b"f" | b"F" | b"f*" | b"S" | b"s" | b"B" | b"B*" | b"b" | b"b*" => {
                    let fill = matches!(op[0], b'f' | b'F' | b'B' | b'b').then_some(self.st.fill);
                    let stroke = matches!(op[0], b'S' | b's' | b'B' | b'b').then_some(self.st.stroke);
                    if op != b"n" && !self.concealed() {
                        self.paint(&path, fill, stroke);
                    }
                    if std::mem::take(&mut clip) && !path.is_empty() {
                        let mut r = path[0].b;
                        for s in &path {
                            r = [r[0].min(s.b[0]), r[1].min(s.b[1]), r[2].max(s.b[2]), r[3].max(s.b[3])];
                        }
                        self.st.clip = cut(&self.st.clip, &r);
                    }
                    path.clear();
                }

                b"Do" => {
                    let x = lex::name(last).and_then(|n| res.get(self.doc, b"XObject", n));
                    if let Some((n, _)) = x.and_then(|x| lex::reference(x, 0)) {
                        self.object(n, &res);
                    }
                }
                b"BI" => i = self.inline_image(b, i),

                b"BMC" => self.push_mark(Mark { mcid: self.mcid(), hidden: self.concealed(), text: None }),
                b"BDC" => {
                    let props = match lex::name(last) {
                        Some(n) => res.get(self.doc, b"Properties", n),
                        None => Some(last),
                    };
                    let layer = matches!(args.first(), Some(Arg::Obj(b"/OC")));
                    self.mark(props.unwrap_or(b""), layer);
                }
                b"EMC" => {
                    if self.marks.len() > marks {
                        self.unmark();
                    }
                }
                _ => {}
            }
            args.clear();
        }
        while self.marks.len() > marks {
            self.unmark();
        }
    }

    fn mcid(&self) -> i32 {
        self.marks.last().map_or(-1, |m| m.mcid)
    }
    fn concealed(&self) -> bool {
        self.marks.last().is_some_and(|m| m.hidden)
    }

    fn push_mark(&mut self, m: Mark) {
        if self.marks.len() < MARKS {
            self.texts += m.text.is_some() as usize;
            self.marks.push(m);
        } else {
            self.more_marks += 1;
        }
    }

    fn mark(&mut self, props: &[u8], layer: bool) {
        let doc = self.doc;
        // The same properties can be named by any number of sections.
        let d = if doc.spend(256) { doc.resolve(props) } else { b"" };
        let mcid = doc.get(d, b"MCID").and_then(lex::num).map_or(self.mcid(), |n| n as i32);
        let off = |v: &[u8]| lex::reference(v, 0).is_some_and(|(n, _)| self.hidden_layers.contains(&n));
        let hidden = self.concealed() || layer && (off(props) || {
            // A membership dictionary: hidden if all its layers are.
            let g = lex::get(d, b"OCGs").unwrap_or(b"");
            let list = doc.resolve(g);
            off(g) || list.starts_with(b"[") && doc.spend(8 * lex::skip(list, 0)) && lex::array(list).count() > 0 && lex::array(list).all(off)
        });
        let text = doc.get(d, b"ActualText").filter(|t| self.texts == 0 && doc.spend(8 * lex::skip(t, 0)));
        let text = text.map(|t| (crate::nav::text(t), self.out.chars.len()));
        self.push_mark(Mark { mcid, hidden, text });
    }

    fn unmark(&mut self) {
        if self.more_marks > 0 {
            self.more_marks -= 1;
            return;
        }
        let Some(Mark { text: Some((text, from)), .. }) = self.marks.pop() else { return };
        self.texts -= 1;
        let chars = &mut self.out.chars;
        let from = from.min(chars.len());
        let old = &chars[from..];
        let Some(&first) = old.first() else {
            // A blank glyph that stands for no blank.
            self.blank &= !crate::interp::no_width(&text);
            return;
        };
        // Whole paragraphs may carry a replacement as well. Their glyphs say
        // the same and where it stands, so only short pieces are replaced.
        let one_line = old.iter().all(|c| (c.y - first.y).abs() < 0.6 * first.size);
        let text: Vec<char> = text.chars().filter(|c| !c.is_control()).collect();
        let mut shown: Vec<char> = text.iter().copied().filter(|c| !c.is_whitespace()).collect();
        // Characters stand from left to right, whatever their direction.
        if shown.iter().copied().all(crate::interp::is_right) {
            shown.reverse();
        }
        if !one_line || shown.is_empty() || old.len() > 12 || old.iter().map(|c| c.ch).eq(shown.iter().copied()) {
            return;
        }
        let x1 = old.iter().fold(first.x1, |m, c| m.max(c.x1));
        let step = (x1 - first.x0) / shown.len() as f32;
        chars.truncate(from);
        for (k, &ch) in shown.iter().enumerate() {
            let x0 = first.x0 + step * k as f32;
            chars.push(Char { ch, x0, x1: x0 + step, gap: if k == 0 { first.gap } else { Gap::None }, ..first });
        }
        self.blank |= text.last().is_some_and(|c| c.is_whitespace());
    }

    fn font(&mut self, value: &'d [u8]) -> usize {
        let num = lex::reference(value, 0).map_or(0, |r| r.0);
        if let Some(&k) = self.by_object.get(&num).filter(|_| num != 0) {
            return k;
        }
        // One without a number is read again at every `Tf`.
        if !self.doc.spend(64) {
            return usize::MAX;
        }
        let (cell, id, info) = self.all.add(self.doc, value);
        self.fonts.push((cell, id, info.type3));
        self.by_object.insert(num, self.fonts.len() - 1);
        self.fonts.len() - 1
    }

    fn next_line(&mut self, x: f32, y: f32) {
        let t = &mut self.tlm;
        t[4] += x * t[0] + y * t[2];
        t[5] += x * t[1] + y * t[3];
        self.tm = self.tlm;
    }

    /// Shows a string or the array of a `TJ`.
    fn show(&mut self, what: &[u8]) {
        let Some((cell, id, _)) = self.fonts.get(self.st.font) else { return };
        let (cell, id) = (cell.clone(), *id);
        let Some(f) = cell.get() else { return };
        let mut bytes = Vec::new();
        let mut string = |me: &mut Self, s: &[u8]| {
            bytes.clear();
            if s.starts_with(b"<") {
                lex::hex(&s[1..], &mut bytes);
            } else {
                lex::unescape(s, 0, &mut bytes);
            }
            for s in bytes.chunks(LOT) {
                me.glyphs(f, id, s);
            }
        };
        match what.first() {
            Some(b'(' | b'<') => string(self, what),
            Some(b'[') => {
                for x in lex::array(what) {
                    if matches!(x[0], b'(' | b'<') {
                        string(self, x);
                    } else if let Some(k) = lex::num(x) {
                        self.pen_by(-k * 0.001 * self.st.fs * self.st.th);
                    }
                }
            }
            _ => {}
        }
    }

    /// Moves the pen along the line, in text space.
    fn pen_by(&mut self, d: f32) {
        self.tm[4] += d * self.tm[0];
        self.tm[5] += d * self.tm[1];
    }

    fn glyphs(&mut self, f: &Font, id: u16, s: &[u8]) {
        while self.out.chars.len() > self.paid && !self.full {
            self.paid += LOT;
            self.full = !self.doc.hold(CHAR * LOT);
        }
        if self.full {
            return;
        }
        let st = self.st;
        let m = mul(&self.tm, &st.ctm);
        let along = (m[0] * m[0] + m[1] * m[1]).sqrt();
        let up = (m[2] * m[2] + m[3] * m[3]).sqrt();
        let size = up * st.fs.abs();
        let (ux, uy) = if along > 0.0 { (m[0] / along, m[1] / along) } else { (1.0, 0.0) };
        let angle = (-uy).atan2(ux).to_degrees().round() as i16;
        let unseen = matches!(st.mode, 3 | 7) || self.concealed();
        let (mcid, doc) = (self.mcid(), self.doc);
        let mut pen = 0f32;
        for c in s.chunks(1 + f.wide as usize) {
            let (code, g) = match *c {
                [h, l] => ((h as u16) << 8 | l as u16, f.two[f.hi[h as usize] as usize][l as usize]),
                [c] if !f.wide => (c as u16, f.one[c as usize]),
                _ => break,
            };
            let w = (g as i64 >> 48) as f32 * 0.001 * st.fs * st.th;
            let n = g >> 40 & 255;
            let packed = g.to_le_bytes();
            let mut long = Vec::new();
            let text: &[u8] = if n == LONG {
                f.text(doc, g, &mut long);
                &long
            } else {
                &packed[..n as usize]
            };
            let text = std::str::from_utf8(text).unwrap_or("\u{fffd}");
            let text = match text {
                "\u{fb00}" => "ff",
                "\u{fb01}" => "fi",
                "\u{fb02}" => "fl",
                "\u{fb03}" => "ffi",
                "\u{fb04}" => "ffl",
                "\u{fb05}" | "\u{fb06}" => "st",
                t => t,
            };
            let (x, y) = at(&m, pen, st.rise);
            let (x2, y2) = at(&m, pen + w, st.rise);
            pen += w + (st.tc + if !f.wide && code == 32 { st.tw } else { 0.0 }) * st.th;
            if !text.is_empty() && text.chars().all(char::is_whitespace) {
                self.blank = true;
                continue;
            }
            // An unnamed code that takes no room is not a character.
            if text.is_empty() && w == 0.0 {
                continue;
            }
            // Too small to be seen: marks for machines.
            let tiny = size < 1.6;
            // Along and across the line, from where the last character ended.
            let mut end = (x2, y2);
            let gap = match self.pen {
                None => Gap::Jump,
                Some((px, py)) => {
                    let (dx, dy) = (x - px, y - py);
                    let (a, c) = (dx * ux + dy * uy, (dy * ux - dx * uy).abs());
                    // An accent over the letter before: the line goes on where the letter ended.
                    if c < 0.6 * size && a < 0.0 && a > -size && (x2 - px) * ux + (y2 - py) * uy < 0.0 {
                        end = (px, py);
                    }
                    if c > 0.6 * size || a < -size {
                        Gap::Jump
                    } else if a > if self.blank { 0.05 } else { 0.146 } * size {
                        // A blank that was drawn and then taken back is none.
                        Gap::Space
                    } else {
                        Gap::None
                    }
                }
            };
            if !tiny {
                self.pen = Some(end);
            }
            let drawn = self.blank;
            self.blank &= tiny;
            let mut one = Char {
                ch: '\u{fffd}',
                code,
                font: id,
                x0: x.min(x2),
                x1: x.max(x2),
                y,
                size,
                angle,
                gap,
                drawn,
                fake_bold: st.mode == 2,
                hidden: !self.plain && (unseen || tiny) || cropped(&st.clip, x, x2, y, size) || x.max(x2) < -1.0 || x > self.out.width + 1.0 || y < -1.0 || y > self.out.height + size,
                color: if st.mode == 1 { st.stroke } else { st.fill },
                guessed: false,
                mcid,
            };
            // Not a vowel mark, which the letter before may have as well.
            let mut first = text.chars().next().unwrap_or('\u{fffd}');
            if text.len() > first.len_utf8() && !first.is_ascii() {
                first = text.chars().find(|c| c.is_alphabetic()).unwrap_or(first);
            }
            if self.printed_twice(first, x, y, size) {
                continue;
            }
            // Ligatures: every letter gets its share of the width.
            let k = text.chars().count().max(1);
            let step = (one.x1 - one.x0) / k as f32;
            let x0 = one.x0;
            for (j, ch) in text.chars().chain(text.is_empty().then_some(if self.plain { '\0' } else { '\u{fffd}' })).enumerate() {
                one.ch = ch;
                one.x0 = x0 + step * j as f32;
                one.x1 = one.x0 + step;
                self.out.chars.push(one);
                one.gap = Gap::None;
                one.drawn = false;
            }
        }
        self.pen_by(pen);
    }

    /// Shadows and fake bold: the same character again, nearly in place.
    fn printed_twice(&mut self, ch: char, x: f32, y: f32, size: f32) -> bool {
        if ch == '\u{fffd}' {
            return false;
        }
        let near = 0.12 * size;
        let cell = |v: f32| (v / 2.0).floor() as i32;
        let here = self.out.chars.len() as u32;
        let (cx, cy) = (cell(x), cell(y));
        // A character has 21 bits. Places that differ by 2^21 cells are not
        // told apart here, but below.
        let key = |gx: i32, gy: i32| (ch as u64) << 43 | (gx as u64 & 0x3f_ffff) << 21 | gy as u64 & 0x1f_ffff;
        for gx in cell(x - near)..=cell(x + near).min(cell(x - near).saturating_add(8)) {
            for gy in cell(y - near)..=cell(y + near).min(cell(y - near).saturating_add(8)) {
                if let Some(&k) = self.places.get(&key(gx, gy)) {
                    if let Some(c) = self.out.chars.get_mut(k as usize) {
                        if c.ch == ch && (c.x0 - x).abs() < near && (c.y - y).abs() < near && (c.size - size).abs() < near {
                            c.fake_bold = true;
                            return true;
                        }
                    }
                }
            }
        }
        self.places.insert(key(cx, cy), here);
        false
    }

    fn paint(&mut self, path: &[Sub], fill: Option<u32>, stroke: Option<u32>) {
        let scale = (self.st.ctm[0] * self.st.ctm[3] - self.st.ctm[1] * self.st.ctm[2]).abs().sqrt();
        let width = self.st.width * scale;
        for s in path {
            if s.points < 2 || self.out.shapes.len() >= SHAPES || stroke.is_none() && s.kind == Kind::Line {
                continue;
            }
            let b = cut(&s.b, &self.st.clip);
            if b[0] > b[2] || b[1] > b[3] {
                continue; // clipped away
            }
            self.out.shapes.push(Shape { kind: s.kind, bbox: b, fill, stroke, width });
        }
    }

    fn picture(&mut self, object: u32, width: u32, height: u32) {
        let b = cut(&carry(&self.st.ctm, &[0.0, 0.0, 1.0, 1.0]), &self.st.clip);
        if b[0] < b[2] && b[1] < b[3] && !self.concealed() && self.out.pictures.len() < SHAPES {
            self.out.pictures.push(Picture { bbox: b, object, width, height });
        }
    }

    fn object(&mut self, n: u32, res: &Res<'d>) {
        let doc = self.doc;
        if !doc.spend(256) {
            return;
        }
        let d = doc.obj(n);
        let int = |k: &[u8]| doc.get(d, k).and_then(lex::num).unwrap_or(0.0) as u32;
        match doc.get(d, b"Subtype").and_then(lex::name) {
            Some(b"Image") => self.picture(n, int(b"Width"), int(b"Height")),
            Some(b"Form") if self.open_forms.len() < 12 && !self.open_forms.contains(&n) => {
                let mut buf = Vec::new();
                doc.stream(n, &mut buf, usize::MAX);
                let (st, tm, tlm) = (self.st, self.tm, self.tlm);
                if let Some(m) = doc.get(d, b"Matrix") {
                    let v: Vec<f32> = lex::array(m).filter_map(|x| lex::num(doc.resolve(x))).collect();
                    if let Ok(m) = <M>::try_from(v) {
                        self.st.ctm = mul(&m, &self.st.ctm);
                    }
                }
                if let Some(b) = doc.get(d, b"BBox").and_then(|b| rect(doc, b)) {
                    self.st.clip = cut(&self.st.clip, &carry(&self.st.ctm, &b));
                }
                let mut list = res.list.clone();
                if let Some(r) = doc.get(d, b"Resources") {
                    list.insert(0, r);
                }
                self.open_forms.push(n);
                let layer = lex::get(d, b"OC");
                self.mark(layer.unwrap_or(b""), layer.is_some());
                self.run(&buf, Res { list, maps: HashMap::new() });
                self.unmark();
                self.open_forms.pop();
                (self.st, self.tm, self.tlm) = (st, tm, tlm);
            }
            _ => {}
        }
    }

    /// `i` is just past `BI`; returns the index past `EI`.
    fn inline_image(&mut self, b: &[u8], mut i: usize) -> usize {
        let (mut w, mut h, mut bits, mut parts, mut raw) = (0usize, 0usize, 8usize, 1usize, true);
        loop {
            i = lex::ws(b, i);
            if b.get(i) != Some(&b'/') {
                break;
            }
            let e = lex::token_end(b, i + 1);
            let key = &b[i + 1..e];
            let v = lex::ws(b, e);
            let z = lex::skip(b, v).max(v);
            let val = &b[v.min(z)..z];
            let int = || lex::num(val).unwrap_or(0.0).max(0.0) as usize;
            match key {
                b"W" | b"Width" => w = int(),
                b"H" | b"Height" => h = int(),
                b"BPC" | b"BitsPerComponent" => bits = int(),
                b"IM" | b"ImageMask" if val == b"true" => bits = 1,
                b"CS" | b"ColorSpace" => {
                    parts = match lex::name(val) {
                        Some(b"RGB" | b"DeviceRGB") => 3,
                        Some(b"CMYK" | b"DeviceCMYK") => 4,
                        _ => 1,
                    }
                }
                b"F" | b"Filter" => raw = false,
                _ => {}
            }
            if z <= i {
                break;
            }
            i = z;
        }
        self.picture(0, w as u32, h as u32);
        // Past "ID" and the one blank behind it.
        let mut k = lex::find(b, b"ID", i).map_or(b.len(), |k| k + 3);
        if raw {
            // Without a filter the length is known.
            let row = w.saturating_mul(bits).saturating_mul(parts).div_ceil(8);
            let end = k.saturating_add(row.saturating_mul(h));
            if end < b.len() {
                k = end;
            }
        }
        while let Some(e) = lex::find(b, b"EI", k) {
            let after = &b[e + 2..(e + 12).min(b.len())];
            // Real content goes on as text; image data hardly ever does.
            if after.first().map_or(true, |&c| lex::is_ws(c)) && after.iter().all(|&c| lex::is_ws(c) || (32..127).contains(&c)) {
                return e + 2;
            }
            k = e + 1;
        }
        b.len()
    }
}

/// Outside the clip region, not just touching its edge: what a cropped figure
/// does not show, often a whole page of an earlier version.
fn cropped(c: &[f32; 4], x: f32, x2: f32, y: f32, size: f32) -> bool {
    let mid = (x + x2) / 2.0;
    let half = 0.3 * size;
    mid < c[0] - half || mid > c[2] + half || y < c[1] - 0.1 * size || y - 0.7 * size > c[3] + 0.1 * size
}

/// Text set with extra room between all letters ("A B S T R A C T") is not a
/// row of one-letter words: only gaps that stand out are word spaces.
fn spread(all: &mut [Char]) {
    let mut from = 0;
    let mut gaps: Vec<f32> = Vec::new();
    while from < all.len() {
        let first = all[from];
        let same = |c: &Char| c.gap != Gap::Jump && c.font == first.font && (c.size - first.size).abs() < 0.01;
        let n = 1 + all[from + 1..].iter().take_while(|c| same(c)).count();
        let c = &mut all[from..from + n];
        from += n;
        // Vertical or slanted lines have no gaps along x.
        if n < 5 || first.angle.abs() > 2 {
            continue;
        }
        gaps.clear();
        gaps.extend(c.windows(2).map(|w| w[1].x0 - w[0].x1));
        let k = gaps.len() / 3;
        let usual = *gaps.select_nth_unstable_by(k, f32::total_cmp).1;
        if usual < 0.07 * first.size || usual > 0.6 * first.size {
            continue;
        }
        for k in 1..n {
            c[k].gap = if c[k].x0 - c[k - 1].x1 > usual + 0.146 * first.size { Gap::Space } else { Gap::None };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-page file with this content, without an index: `Doc` finds the objects.
    fn page(content: &str) -> Vec<u8> {
        format!(
            "%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Count 1/Kids[3 0 R]>>endobj\n\
             3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 600 800]/Contents 4 0 R/Resources<</Font<</F 5 0 R>>>>>>endobj\n\
             5 0 obj<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>endobj\n\
             4 0 obj<</Length {}>>stream\n{content}\nendstream endobj\ntrailer<</Root 1 0 R>>\n",
            content.len()
        )
        .into_bytes()
    }

    /// Text placed beyond what an i32 can count, on every side.
    #[test]
    fn places_far_away() {
        for v in ["99999999999", "-99999999999", "4294967290", "340282350000000000000000000000000000000"] {
            for at in [format!("{v} 700"), format!("50 {v}"), format!("{v} {v}")] {
                let l = layout(&page(&format!("BT /F 12 Tf {at} Td (ab) Tj ET")), 1).ok().unwrap();
                assert_eq!(l.pages[0].chars.iter().map(|c| c.ch).collect::<String>(), "ab", "{at}");
            }
        }
    }
}
