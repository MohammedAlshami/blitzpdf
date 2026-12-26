//! romapdf: PDF text extraction with no dependencies beyond std.
#[macro_use]
#[doc(hidden)]
pub mod prof;
mod batch;
mod cmaps;
mod crypt;
mod doc;
mod font;
pub mod image;
mod inflate;
mod interp;
pub mod layout;
mod lex;
pub mod nav;
pub mod outline;
mod shape;
mod simd;
pub mod table;
mod tables;

#[cfg(all(test, guard))]
#[path = "../tools/hostile/guard.rs"]
mod guard;
#[cfg(all(test, guard))]
#[global_allocator]
static ALLOC: guard::Guard = guard::Guard;

pub use batch::{extract_many, Extracted};
pub use doc::Doc;
use doc::{Leaf, Node};
use std::io::{IoSlice, Write};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering::*};
use std::sync::{Condvar, Mutex, OnceLock};

/// Extracted text; pages are separated by form feeds.
pub struct Text {
    pub text: String,
    pub pages: usize,
}

/// `threads == 0` picks a count from the size of the job.
pub fn extract(data: &[u8], threads: usize) -> Result<Text, &'static str> {
    let mut d = job(data, |doc, leaves| run(doc, leaves, threads, true))?;
    let mut bytes = match d.joined.take() {
        Some(b) => b,
        None => d.bufs.pop().unwrap_or_default().bytes, // a single buffer, in order
    };
    bytes.pop();
    // SAFETY: `Worker::pages` found every piece of every buffer to be valid
    // UTF-8, and the byte taken off the end is a form feed.
    let text = unsafe { String::from_utf8_unchecked(bytes) };
    Ok(Text { text, pages: d.pages })
}

/// Writes the text straight from the buffers of the threads that made it, so
/// that it is never copied together. Returns the number of pages.
pub fn extract_to(data: &[u8], threads: usize, out: &mut dyn Write) -> Result<usize, Box<dyn std::error::Error>> {
    let d = job(data, |doc, leaves| run(doc, leaves, threads, false))?;
    d.write(out)?;
    Ok(d.pages)
}

/// Opens the file, has `run` extract the leaves, and tries again more carefully
/// if they turn out not to be what the file claimed.
fn job(
    data: &[u8],
    mut run: impl for<'d> FnMut(&'d Doc<'d>, &'d [Leaf<'d>]) -> Done,
) -> Result<Done, &'static str> {
    let prof = std::env::var_os("ROMAPDF_PROF").is_some();
    // Not asked for unless wanted: WebAssembly has no clock.
    let t0 = prof.then(std::time::Instant::now);
    let since = || t0.map_or(Default::default(), |t| t.elapsed());
    let mut doc = Doc::load(data, true)?;
    let t1 = since();
    loop {
        let mut leaves = doc.leaves();
        let t2 = since();
        let mut d = run(&doc, &leaves);
        if d.lied {
            leaves = doc.pages_as_leaves();
            d = run(&doc, &leaves);
        }
        drop(leaves);
        if doc.is_broken() {
            if doc.is_lazy() {
                doc = Doc::load(data, false)?;
                continue;
            }
            // Wrong even when read with care: scan the file, but keep what
            // there is if that finds fewer pages.
            if !doc.is_repaired() && doc.repair().is_ok() {
                let leaves = doc.pages_as_leaves();
                let r = run(&doc, &leaves);
                if r.pages >= d.pages {
                    d = r;
                }
            }
        }
        if d.bad {
            return Err("internal error: bad UTF-8");
        }
        if d.pages > 0 {
            #[cfg(prof)]
            prof::dump();
            if prof {
                eprintln!("open {t1:?}  pages {:?}  text+join {:?}", t2 - t1, since() - t2);
            }
            return Ok(d);
        }
        doc.repair()?;
    }
}

/// The text of leaves `leaf..` is `bufs[buf][start..end]`.
#[derive(Clone, Copy)]
struct Piece {
    leaf: usize,
    buf: usize,
    start: usize,
    end: usize,
}

#[derive(Default)]
struct Buf {
    bytes: Vec<u8>,
    pieces: Vec<Piece>,
    pages: usize,
}

#[derive(Default)]
struct Done {
    bufs: Vec<Buf>,
    /// All pieces in page order.
    order: Vec<Piece>,
    joined: Option<Vec<u8>>,
    pages: usize,
    lied: bool,
    bad: bool,
}

impl Done {
    fn write(&self, out: &mut dyn Write) -> std::io::Result<()> {
        let mut s: Vec<IoSlice> = self.order.iter().map(|p| IoSlice::new(&self.bufs[p.buf].bytes[p.start..p.end])).collect();
        // The last page has no form feed behind it.
        if let Some((p, l)) = self.order.iter().zip(&mut s).rev().find(|(p, _)| p.end > p.start) {
            *l = IoSlice::new(&self.bufs[p.buf].bytes[p.start..p.end - 1]);
        }
        let mut s = &mut s[..];
        IoSlice::advance_slices(&mut s, 0); // drops empty ones in front
        while !s.is_empty() {
            match out.write_vectored(s) {
                Ok(0) => return Err(std::io::ErrorKind::WriteZero.into()),
                Ok(n) => IoSlice::advance_slices(&mut s, n),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}

/// Up to this many leaves are all weighed before any thread is started.
const FEW: usize = 64;
/// In longer documents, how many leaves at the end are searched for heavy
/// pages first, so that none of those is met when all else is done.
const WINDOW: usize = 256;
/// Weight (roughly nanoseconds) from which a page is worth doing early.
const HEAVY: usize = 400_000;

const NEW: u8 = 0;
const LIGHT: u8 = 1;
const TAKEN: u8 = 2;

struct Shared<'d> {
    doc: &'d Doc<'d>,
    leaves: &'d [Leaf<'d>],
    /// If not empty: the order in which to take the leaves.
    order: Vec<u32>,
    next: AtomicUsize,
    /// State of the last `state.len()` leaves while they are being weighed.
    state: Vec<AtomicU8>,
    weighed: AtomicUsize,
    lied: AtomicBool,
    bad: AtomicBool,
    join: bool,
    bufs: Mutex<(Vec<Buf>, usize)>,
    all_in: Condvar,
    layout: OnceLock<Layout>,
}

/// Everything needed to copy the pieces to their final places.
struct Layout {
    bufs: Vec<Buf>,
    order: Vec<Piece>,
    /// Pieces are copied in groups `cuts[k]..cuts[k + 1]`; with target offset.
    cuts: Vec<(usize, usize)>,
    next: AtomicUsize,
    /// Capacity for all pieces; the length stays 0 until all are copied.
    dst: Mutex<Vec<u8>>,
    ptr: SendPtr,
}
struct SendPtr(*mut u8);
// SAFETY: only used for writes to disjoint ranges, see `Layout::copy`.
unsafe impl Send for SendPtr {}
// SAFETY: as above.
unsafe impl Sync for SendPtr {}

impl Layout {
    fn new(mut bufs: Vec<Buf>, join: bool) -> Layout {
        let mut order: Vec<Piece> = Vec::with_capacity(bufs.iter().map(|b| b.pieces.len()).sum());
        for (k, b) in bufs.iter_mut().enumerate() {
            b.pieces.iter_mut().for_each(|p| p.buf = k);
            order.append(&mut b.pieces);
        }
        order.sort_unstable_by_key(|p| p.leaf);
        let (mut cuts, mut at) = (Vec::new(), 0);
        if join {
            let mut group = 0;
            for (k, p) in order.iter().enumerate() {
                if k == 0 || at - group >= 1 << 16 {
                    cuts.push((k, at));
                    group = at;
                }
                at += p.end - p.start;
            }
            cuts.push((order.len(), at));
        }
        let mut dst = Vec::with_capacity(at);
        let ptr = SendPtr(dst.as_mut_ptr());
        Layout { bufs, order, cuts, next: AtomicUsize::new(0), dst: Mutex::new(dst), ptr }
    }

    /// Copies groups until none is left; any number of threads may help.
    fn copy(&self) {
        loop {
            let k = self.next.fetch_add(1, Relaxed);
            let Some(&[(a, mut at), (b, _)]) = self.cuts.get(k..k + 2).map(|c| <&[_; 2]>::try_from(c).unwrap()) else {
                return;
            };
            for p in &self.order[a..b] {
                let s = &self.bufs[p.buf].bytes[p.start..p.end];
                // SAFETY: the pieces laid end to end fill `dst` exactly (`at`
                // is the sum of the lengths before), and `next` hands each
                // group to one thread, so writes are in bounds and disjoint.
                unsafe { std::ptr::copy_nonoverlapping(s.as_ptr(), self.ptr.0.add(at), s.len()) };
                at += s.len();
            }
        }
    }
}

struct Worker<'a, 'd> {
    sh: &'a Shared<'d>,
    sc: interp::Scratch,
    buf: Buf,
}

impl Worker<'_, '_> {
    /// Extracts leaves `r`, which are neighbours, as one piece.
    fn pages(&mut self, r: std::ops::Range<usize>) {
        let (start, leaf) = (self.buf.bytes.len(), r.start);
        for l in &self.sh.leaves[r] {
            match self.sh.doc.look(*l) {
                Node::Page(p) => {
                    interp::Interp::page(self.sh.doc, &p, &mut self.buf.bytes, &mut self.sc);
                    self.buf.bytes.push(12);
                    self.buf.pages += 1;
                }
                Node::Nothing => {}
                Node::Tree => self.sh.lied.store(true, Relaxed),
            }
        }
        let end = self.buf.bytes.len();
        // Checked while it is still in the cache.
        if std::str::from_utf8(&self.buf.bytes[start..]).is_err() {
            self.sh.bad.store(true, Relaxed);
        }
        self.buf.pieces.push(Piece { leaf, buf: 0, start, end });
    }

    fn run(&mut self) {
        let (sh, n) = (self.sh, self.sh.leaves.len());
        let stop = || sh.lied.load(Relaxed);
        // First look for heavy pages near the end, and do them at once.
        let base = n - sh.state.len();
        while !stop() {
            let k = sh.weighed.fetch_add(1, Relaxed);
            let Some(state) = sh.state.get(k) else { break };
            if sh.doc.weigh(sh.leaves[base + k]) >= HEAVY {
                // Ours in any case: who came by before it was weighed left it
                // to us, who comes later sees that it is taken.
                state.store(TAKEN, Relaxed);
                self.pages(base + k..base + k + 1);
            } else if state.swap(LIGHT, Relaxed) == TAKEN {
                // Somebody came by before it was weighed and left it to us.
                self.pages(base + k..base + k + 1);
            }
        }
        while !stop() {
            // Large steps in the middle of a long document, small at the end.
            let step = if sh.order.is_empty() && sh.next.load(Relaxed) < base { 4 } else { 1 };
            let k = sh.next.fetch_add(step, Relaxed);
            if k >= n {
                break;
            }
            for k in k..(k + step).min(n) {
                let l = sh.order.get(k).map_or(k, |&l| l as usize);
                if l < base || sh.state[l - base].swap(TAKEN, Relaxed) == LIGHT {
                    self.pages(l..l + 1);
                }
            }
        }
    }
}

/// Counts a thread as finished even if it panics: nobody waits forever.
struct Arrive<'a, 'd>(&'a Shared<'d>, Buf);
impl Drop for Arrive<'_, '_> {
    fn drop(&mut self) {
        self.0.arrive(vec![std::mem::take(&mut self.1)], 1);
    }
}

impl Shared<'_> {
    /// `n` threads are done (or never came to be); the last one lays out.
    fn arrive(&self, mut b: Vec<Buf>, n: usize) {
        let mut g = self.bufs.lock().unwrap_or_else(|e| e.into_inner());
        g.0.append(&mut b);
        g.1 -= n;
        if g.1 == 0 {
            let _ = self.layout.set(Layout::new(std::mem::take(&mut g.0), self.join));
            self.all_in.notify_all();
        }
    }
}

/// Body of thread `id`, which first starts threads `id + 1..end`: each new one
/// takes over half of that, so the last starts after log2(n) spawns, not n.
fn thread<'s, 'e: 's>(s: &'s std::thread::Scope<'s, 'e>, sh: &'e Shared<'e>, id: usize, mut end: usize) {
    while end - id > 1 {
        let mid = (id + end + 1) / 2;
        let e = std::mem::replace(&mut end, mid);
        if std::thread::Builder::new().spawn_scoped(s, move || thread(s, sh, mid, e)).is_err() {
            // No more threads to be had: carry on with those there are.
            sh.arrive(Vec::new(), e - mid);
        }
    }
    let mut a = Arrive(sh, Buf::default());
    let mut w = Worker { sh, sc: Default::default(), buf: Buf::default() };
    w.buf.bytes.reserve(1 << 16);
    w.run();
    a.1 = std::mem::take(&mut w.buf);
    // Little text is copied faster than a thread wakes up.
    let help = sh.join && a.1.bytes.len() >= 1 << 15;
    drop(a);
    if id == 0 || help {
        let mut g = sh.bufs.lock().unwrap_or_else(|e| e.into_inner());
        while g.1 > 0 {
            g = sh.all_in.wait(g).unwrap_or_else(|e| e.into_inner());
        }
        drop(g);
        if let Some(l) = sh.layout.get() {
            l.copy();
        }
    }
}

fn run<'d>(doc: &'d Doc<'d>, leaves: &'d [Leaf<'d>], threads: usize, join: bool) -> Done {
    let n = leaves.len();
    let mut order = Vec::new();
    let mut want = threads;
    // Each thread costs about 0.1 ms, mostly for memory it touches first, so
    // work / n + n * 0.1 ms is least at the root of work / 0.1 ms. Hardware
    // siblings (the second half of the cores) are only for really long jobs.
    // Asking for the number of cores reads several files (control groups), so
    // that is left until there is work for more than one.
    let cores = std::cell::LazyCell::new(|| std::thread::available_parallelism().map_or(1, |n| n.get()));
    let auto = |ns: usize| match ((ns / 25_000).isqrt() + 1) / 2 {
        0 | 1 => 1,
        k => k.min(if ns < 10_000_000 { cores.div_ceil(2) } else { *cores }),
    };
    if threads == 0 {
        want = auto(n * 60_000);
    }
    if n <= FEW && threads != 1 {
        let mut w: Vec<(usize, u32)> = leaves.iter().zip(0..).map(|(l, k)| (doc.weigh(*l), k)).collect();
        if threads == 0 {
            let sum: usize = w.iter().map(|x| x.0).sum();
            let max = w.iter().map(|x| x.0).max().unwrap_or(0);
            // More threads than the heaviest page allows for are no use.
            want = auto(sum).min(sum / max.max(1) + 2);
        }
        w.sort_unstable_by_key(|x| std::cmp::Reverse(x.0));
        order = w.iter().map(|x| x.1).collect();
    }
    let threads = want.min(n).max(1);
    let window = if threads > 1 && order.is_empty() { n.min(WINDOW) } else { 0 };
    let mut sh = Shared {
        doc,
        leaves,
        order: if threads > 1 { order } else { Vec::new() },
        next: AtomicUsize::new(0),
        state: (0..window).map(|_| AtomicU8::new(NEW)).collect(),
        weighed: AtomicUsize::new(0),
        lied: AtomicBool::new(false),
        bad: AtomicBool::new(false),
        join: join && threads > 1,
        bufs: Mutex::new((Vec::new(), threads)),
        all_in: Condvar::new(),
        layout: OnceLock::new(),
    };
    std::thread::scope(|s| thread(s, &sh, 0, threads));
    let l = sh.layout.take().unwrap();
    let mut d = Done {
        pages: l.bufs.iter().map(|b| b.pages).sum(),
        bufs: l.bufs,
        order: l.order,
        joined: None,
        lied: sh.lied.into_inner(),
        bad: sh.bad.into_inner(),
    };
    if sh.join {
        let mut v = l.dst.into_inner().unwrap();
        // SAFETY: `copy` filled exactly this many bytes; every thread is done.
        unsafe { v.set_len(l.cuts.last().unwrap().1) };
        d.joined = Some(v);
    }
    d
}

#[cfg(test)]
mod tests {
    /// One page with a font `F`, whose codes are read by `cmap`, without an index.
    /// `Z` has no width, all other glyphs are half an em wide.
    fn page(cmap: &str, content: &str, properties: &str) -> String {
        let pdf = format!(
            "%PDF-1.7\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Count 1/Kids[3 0 R]>>endobj\n\
             3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 600 800]/Contents 4 0 R/Resources<</Font<</F 5 0 R>>/Properties<<{properties}>>>>>>endobj\n\
             5 0 obj<</Type/Font/Subtype/TrueType/BaseFont/X/ToUnicode 6 0 R/FirstChar 1/LastChar 126/Widths[{}]>>endobj\n\
             6 0 obj<</Length {}>>stream\n{cmap}\nendstream endobj\n4 0 obj<</Length {}>>stream\n{content}\nendstream endobj\n\
             trailer<</Root 1 0 R>>\n",
            (1..127).map(|c| if c == b'Z' { "0 " } else { "500 " }).collect::<String>(),
            cmap.len(),
            content.len()
        );
        super::extract(pdf.as_bytes(), 1).ok().unwrap().text.trim().to_string()
    }

    const HEBREW: &str = "4 beginbfchar <61> <05D0> <62> <05D1> <63> <05D2> <64> <05D3> endbfchar";
    const LATIN: &str = "3 beginbfchar <41> <0041> <42> <0042> <43> <0043> endbfchar";

    #[test]
    fn actual_text_named_in_the_properties() {
        let got = page(LATIN, "BT /F 10 Tf 50 700 Td /Span /P1 BDC (A) Tj EMC (B) Tj ET", "/P1 <</ActualText (xy)>>");
        assert_eq!(got, "xyB");
    }

    #[test]
    fn actual_text_over_glyphs_without_meaning() {
        let got = page(LATIN, "BT /F 10 Tf 50 700 Td (A) Tj /Span <</ActualText (xy)>> BDC <09> Tj EMC (A) Tj ET", "");
        assert_eq!(got, "AxyA");
    }

    #[test]
    fn right_to_left_actual_text_keeps_its_order() {
        // Drawn from left to right: gimel, then a glyph that stands for "alef bet".
        let got = page(HEBREW, "BT /F 10 Tf 50 700 Td (c) Tj /Span <</ActualText <FEFF05D005D1>>> BDC (d) Tj EMC ET", "");
        assert_eq!(got, "\u{5d0}\u{5d1}\u{5d2}");
    }

    #[test]
    fn letters_moved_left_one_by_one_in_an_array() {
        // Stored in reading order, each drawn to the left of the one before.
        let got = page(HEBREW, "BT /F 10 Tf 300 700 Td [(a) 1100 (b) 1100 (c) 1100 (d)] TJ ET", "");
        assert_eq!(got, "\u{5d0}\u{5d1}\u{5d2}\u{5d3}");
    }

    #[test]
    fn arabic_decimal_separator() {
        let cmap = "4 beginbfchar <61> <0661> <62> <066B> <63> <0662> <64> <0628> endbfchar";
        assert_eq!(page(cmap, "BT /F 10 Tf 50 700 Td (abc d) Tj ET", "").split_whitespace().last(), Some("\u{661}\u{66b}\u{662}"));
    }

    /// Points, a blank glyph the pen goes back over, and pieces in any order.
    #[test]
    fn marks_and_pieces_of_a_line() {
        let cmap = "6 beginbfchar <61> <05D0> <62> <05D1> <63> <05D2> <64> <05D3> <65> <05B8> <66> <200C> endbfchar";
        let at = |x: i32, s: &str| format!("1 0 0 1 {x} 700 Tm {s} Tj ");
        let font = "BT /F 10 Tf ";
        // The width of every glyph is 5 (the font has none): the point is drawn over its letter.
        let word = [at(100, "(c)"), at(105, "(b)"), at(110, "(a)")];
        let mut orders = vec![word.concat(), [&word[2], &word[0], &word[1]].map(|s| s.as_str()).concat()];
        orders.push([&word[2], &word[1], &word[0]].map(|s| s.as_str()).concat());
        for o in orders {
            assert_eq!(page(cmap, &format!("{font}{o}ET"), ""), "\u{5d0}\u{5d1}\u{5d2}", "{o}");
        }
        // Two words, the left one drawn first.
        let two = page(cmap, &format!("{font}{}{}ET", at(100, "(dc)"), at(120, "(ba)")), "");
        assert_eq!(two, "\u{5d0}\u{5d1} \u{5d2}\u{5d3}");
    }

    /// InDesign puts these between the letters of a web address.
    #[test]
    fn blank_that_stands_for_no_blank() {
        let cmap = "4 beginbfchar <20> <0020> <41> <0041> <42> <0042> <43> <0043> endbfchar";
        let zero = "/Span <</ActualText <FEFF200B>>> BDC ( ) Tj EMC";
        let got = page(cmap, &format!("BT /F 10 Tf 50 700 Td (A) Tj {zero} (B) Tj {zero} (C) Tj ( A) Tj ET"), "");
        assert_eq!(got, "ABC A");
    }

    #[test]
    fn gaps_between_letters() {
        let cmap = "5 beginbfchar <5A> <0301> <20> <0020> <41> <0041> <42> <0042> <43> <0043> endbfchar";
        let show = |c: &str| page(cmap, &format!("BT /F 10 Tf 50 700 Td {c} ET"), "");
        // A heading with room between its letters, and with more between its words.
        assert_eq!(show("[(A)-250(B)-250(C)-250(A)-600(B)-250(C)-250(A)] TJ"), "ABCA BCA");
        assert_eq!(show("[(A)-250(B)-250(C)-250( )-250(A)-250(B)] TJ"), "ABC AB");
        // Words that happen to be short are still words.
        assert_eq!(show("[(AB)-250(CA)-250(B)-250(ABC)-250(CA)] TJ"), "AB CA B ABC CA");
        // A mark drawn a step back does not leave a gap behind it.
        assert_eq!(show("[(A)220(Z)] TJ 5 0 Td (B) Tj"), "A\u{301}B");
        assert_eq!(show("[(A)220(Z)-220(B)] TJ"), "A\u{301}B");
        assert_eq!(show("(A) Tj 2 0 Td (Z) Tj 3 0 Td (B) Tj 7 0 Td (C) Tj"), "A\u{301}B C");
    }

    /// A page that begins with a glyph without meaning and a gap: what comes out
    /// must not depend on whether another page was read before it.
    #[test]
    fn pages_do_not_see_each_other() {
        let content = "BT /F 10 Tf 50 700 Td [(\\001)-900(\\001)-900(A)] TJ ET";
        let mut pdf = String::from("%PDF-1.7\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n");
        pdf += "2 0 obj<</Type/Pages/Count 2/Kids[3 0 R 4 0 R]/MediaBox[0 0 600 800]/Resources<</Font<</F 6 0 R>>>>>>endobj\n";
        pdf += "3 0 obj<</Type/Page/Parent 2 0 R/Contents 5 0 R>>endobj\n4 0 obj<</Type/Page/Parent 2 0 R/Contents 5 0 R>>endobj\n";
        pdf += &format!("5 0 obj<</Length {}>>stream\n{content}\nendstream endobj\n", content.len());
        pdf += "6 0 obj<</Type/Font/Subtype/TrueType/BaseFont/X/ToUnicode 7 0 R>>endobj\n";
        pdf += "7 0 obj<</Length 36>>stream\n1 beginbfchar <41> <0041> endbfchar  \nendstream endobj\ntrailer<</Root 1 0 R>>\n";
        let text = super::extract(pdf.as_bytes(), 1).ok().unwrap().text;
        let (a, b) = text.split_once('\u{c}').unwrap();
        assert_eq!(a, b);
    }
}
