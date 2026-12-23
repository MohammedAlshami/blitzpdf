//! Many files with one pool of threads.
//!
//! While there are files nobody has opened yet, every thread takes a whole one
//! (largest first): that shares nothing and keeps a file in one cache. Only
//! when none is left do idle threads join files still under way and take pages
//! from them, so the big ones end up split over the cores and all threads
//! finish within about one page of each other.

use crate::doc::{Doc, Leaf};
use crate::{interp, job, Buf, Done, Shared, Worker, HEAVY, NEW, TAKEN, WINDOW};
use std::io::Write;
use std::ops::Deref;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering::*};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};

/// The text of one file of a batch.
pub struct Extracted(Done);

impl Extracted {
    pub fn pages(&self) -> usize {
        self.0.pages
    }
    /// Writes the same bytes as `extract_to`, without joining them first.
    pub fn write_to(&self, out: &mut dyn Write) -> std::io::Result<()> {
        self.0.write(out)
    }
}

/// Extracts `sizes.len()` files. `sizes` (in bytes) only decides the order.
/// `open(k)` provides the bytes of file `k`, `done(k, ..)` gets its text or
/// what went wrong; both are called once per file, on any thread, `done` right
/// when the file is ready. A broken file has no effect on the others.
/// `threads == 0` picks a count from the amount of data.
pub fn extract_many<D: Deref<Target = [u8]>>(
    sizes: &[u64],
    threads: usize,
    open: impl Fn(usize) -> std::io::Result<D> + Sync,
    done: impl Fn(usize, Result<&Extracted, String>) + Sync,
) {
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by_key(|&k| std::cmp::Reverse(sizes[k])); // stable: deterministic
    let threads = match threads {
        0 => {
            // One to two nanoseconds of work per byte; worth a thread from 250 us.
            let n = sizes.iter().fold(0u64, |a, &b| a.saturating_add(b)) / 250_000 + 1;
            std::thread::available_parallelism().map_or(1, |c| c.get()).min(n as usize)
        }
        n => n,
    };
    let pool = Pool {
        board: Mutex::new(Board {
            next: 0,
            busy: 0,
            asleep: 0,
            slots: (0..threads).map(|_| Slot::default()).collect(),
            spare: Vec::new(),
        }),
        work: Condvar::new(),
        left: Condvar::new(),
        files: order.len(),
    };
    let file = |k: usize, id: usize, kit: &mut Kit| {
        let k = order[k];
        let data = match open(k) {
            Ok(d) => d,
            Err(e) => return done(k, Err(e.to_string())),
        };
        let r = catch_unwind(AssertUnwindSafe(|| job(&data, |doc, leaves| pool.pages(doc, leaves, id, kit))));
        match r {
            Ok(Ok(d)) => {
                let d = Extracted(d);
                done(k, Ok(&d));
                pool.recycle(d.0.bufs);
            }
            Ok(Err(e)) => done(k, Err(e.into())),
            Err(_) => {
                *kit = Kit::default(); // whatever state it was in
                done(k, Err("internal error: panic".into()))
            }
        }
    };
    std::thread::scope(|s| spawn(s, &pool, &file, 0, threads));
}

/// Like `crate::thread`: every new thread helps to start the rest.
fn spawn<'s, 'e: 's>(
    s: &'s std::thread::Scope<'s, 'e>,
    pool: &'e Pool,
    file: &'e (dyn Fn(usize, usize, &mut Kit) + Sync),
    id: usize,
    mut end: usize,
) {
    while end - id > 1 {
        let mid = (id + end + 1) / 2;
        let e = std::mem::replace(&mut end, mid);
        // If there are no more threads to be had, those there are will do.
        let _ = std::thread::Builder::new().spawn_scoped(s, move || spawn(s, pool, file, mid, e));
    }
    pool.work(file, id);
}

/// What a thread keeps from file to file.
#[derive(Default)]
struct Kit {
    sc: interp::Scratch,
    buf: Buf,
}

/// A file that others may help with.
trait Job: Sync {
    /// Pages nobody has taken yet (at most).
    fn left(&self) -> usize;
    fn help(&self, kit: &mut Kit);
}

/// Thread `id` publishes the file it works on in slot `id`.
#[derive(Default)]
struct Slot {
    /// Not really 'static: see `Pool::pages`.
    job: Option<&'static dyn Job>,
    helpers: usize,
    panicked: bool,
    bufs: Vec<Buf>,
}

struct Board {
    /// The next file to open.
    next: usize,
    /// Threads that have a file of their own, and so may yet want help.
    busy: usize,
    asleep: usize,
    slots: Vec<Slot>,
    spare: Vec<Buf>,
}

struct Pool {
    board: Mutex<Board>,
    /// A job was published, or the last file is done.
    work: Condvar,
    /// A helper left.
    left: Condvar,
    files: usize,
}

/// Runs its closure when dropped, that is, also when a panic passes through.
struct Finally<F: FnMut()>(F);
impl<F: FnMut()> Drop for Finally<F> {
    fn drop(&mut self) {
        (self.0)()
    }
}

/// Buffers of files with very much text are not kept.
const KEEP: usize = 16 << 20;

impl Pool {
    fn lock(&self) -> MutexGuard<'_, Board> {
        // Nothing panics while holding it; its contents are always sound.
        self.board.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn recycle(&self, bufs: Vec<Buf>) {
        let mut g = self.lock();
        for mut b in bufs {
            if b.bytes.capacity() <= KEEP {
                b.bytes.clear();
                b.pieces.clear();
                b.pages = 0;
                g.spare.push(b);
            }
        }
    }

    /// Life of thread `id`.
    fn work(&self, file: &(dyn Fn(usize, usize, &mut Kit) + Sync), id: usize) {
        let mut kit = Kit::default();
        let mut g = self.lock();
        loop {
            if g.next < self.files {
                let k = g.next;
                g.next += 1;
                g.busy += 1;
                drop(g);
                let end = Finally(|| {
                    let mut g = self.lock();
                    g.busy -= 1;
                    if g.busy == 0 && g.next >= self.files {
                        self.work.notify_all();
                    }
                });
                file(k, id, &mut kit);
                drop(end);
                g = self.lock();
                continue;
            }
            // Where a helper has most to do.
            let share = |s: &Slot| s.job.map_or(0, |j| j.left()) * 64 / (s.helpers + 1);
            let best = (0..g.slots.len()).max_by_key(|&k| share(&g.slots[k])).filter(|&k| share(&g.slots[k]) > 0);
            if let Some(k) = best {
                let job = g.slots[k].job.unwrap();
                g.slots[k].helpers += 1;
                kit.buf = g.spare.pop().unwrap_or_default();
                drop(g);
                let r = catch_unwind(AssertUnwindSafe(|| job.help(&mut kit)));
                if r.is_err() {
                    kit = Kit::default();
                }
                // `job` must not be touched once `helpers` is counted down.
                g = self.lock();
                let s = &mut g.slots[k];
                s.panicked |= r.is_err();
                s.bufs.push(std::mem::take(&mut kit.buf));
                s.helpers -= 1;
                if s.helpers == 0 {
                    self.left.notify_all();
                }
                continue;
            }
            if g.busy == 0 {
                return;
            }
            g.asleep += 1;
            g = self.work.wait(g).unwrap_or_else(|e| e.into_inner());
            g.asleep -= 1;
        }
    }

    /// The counterpart of `crate::run`: extracts `leaves` on this thread and
    /// on any that come to help.
    fn pages<'d>(&self, doc: &'d Doc<'d>, leaves: &'d [Leaf<'d>], id: usize, kit: &mut Kit) -> Done {
        let sh = Shared {
            doc,
            leaves,
            order: Vec::new(),
            next: AtomicUsize::new(0),
            state: leaves.iter().map(|_| AtomicU8::new(NEW)).collect(),
            weighed: AtomicUsize::new(0),
            lied: AtomicBool::new(false),
            bad: AtomicBool::new(false),
            join: false,
            bufs: Mutex::default(),
            all_in: Condvar::new(),
            layout: OnceLock::new(),
        };
        let mut own;
        let mut helped = Vec::new();
        {
            let job: &dyn Job = &sh;
            // SAFETY: only the lifetime changes. Other threads get at the
            // reference through the slot alone, and count as `helpers` (under
            // the lock) for as long as they use it. `end` below empties the
            // slot and then waits for `helpers == 0`; as a destructor it does
            // so on every way out of this block, before `sh` can go away.
            let job = unsafe { std::mem::transmute::<&dyn Job, &'static dyn Job>(job) };
            let mut panicked = false;
            let end = Finally(|| {
                let mut g = self.lock();
                g.slots[id].job = None;
                while g.slots[id].helpers > 0 {
                    g = self.left.wait(g).unwrap_or_else(|e| e.into_inner());
                }
                let s = std::mem::take(&mut g.slots[id]);
                (helped, panicked) = (s.bufs, s.panicked);
            });
            let mut g = self.lock();
            if leaves.len() > 1 {
                g.slots[id].job = Some(job);
                if g.asleep > 0 {
                    self.work.notify_all();
                }
            }
            kit.buf = g.spare.pop().unwrap_or_default();
            drop(g);
            sh.take_pages(kit, false);
            own = std::mem::take(&mut kit.buf);
            drop(end);
            if panicked {
                resume_unwind(Box::new("a helper panicked"));
            }
        }
        let mut order = std::mem::take(&mut own.pieces);
        let mut bufs = vec![own];
        if !helped.is_empty() {
            for mut b in helped {
                b.pieces.iter_mut().for_each(|p| p.buf = bufs.len());
                order.append(&mut b.pieces);
                bufs.push(b);
            }
            order.sort_unstable_by_key(|p| p.leaf);
        }
        Done {
            pages: bufs.iter().map(|b| b.pages).sum(),
            bufs,
            order,
            joined: None,
            lied: sh.lied.into_inner(),
            bad: sh.bad.into_inner(),
        }
    }
}

impl Job for Shared<'_> {
    fn left(&self) -> usize {
        self.leaves.len().saturating_sub(self.next.load(Relaxed))
    }
    fn help(&self, kit: &mut Kit) {
        self.take_pages(kit, true);
    }
}

impl Shared<'_> {
    /// Extracts pages into `kit.buf` until none is left to take.
    fn take_pages(&self, kit: &mut Kit, helper: bool) {
        kit.sc.next_doc();
        #[cfg(test)]
        tests::trip(self.doc.data, helper);
        let (sc, buf) = (std::mem::take(&mut kit.sc), std::mem::take(&mut kit.buf));
        let mut w = Worker { sh: self, sc, buf };
        let mut page = |l: usize| {
            if self.state[l].swap(TAKEN, Relaxed) != TAKEN {
                w.pages(l..l + 1);
            }
        };
        let n = self.leaves.len();
        if helper {
            // Heavy pages near the end first, lest one is met when all else
            // is done.
            let base = n.saturating_sub(WINDOW);
            while !self.lied.load(Relaxed) {
                let l = base + self.weighed.fetch_add(1, Relaxed);
                if l >= n {
                    break;
                }
                if self.state[l].load(Relaxed) != TAKEN && self.doc.weigh(self.leaves[l]) >= HEAVY {
                    page(l);
                }
            }
        }
        while !self.lied.load(Relaxed) {
            let l = self.next.fetch_add(1, Relaxed);
            if l >= n {
                break;
            }
            page(l);
        }
        (kit.sc, kit.buf) = (w.sc, w.buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static CAME: AtomicBool = AtomicBool::new(false);
    /// Makes the owner or a helper of a file panic if the file says so. The
    /// owner of the second kind waits until a helper is there to do it.
    pub fn trip(data: &[u8], helper: bool) {
        let has = |m: &[u8]| data.ends_with(m);
        if has(b"%owner") && !helper {
            panic!("owner");
        }
        if has(b"%helper") && helper {
            CAME.store(true, SeqCst);
            panic!("helper");
        }
        while has(b"%helper") && !CAME.load(SeqCst) {
            std::thread::yield_now();
        }
    }

    fn pdf(name: usize, pages: usize, mark: &str) -> Vec<u8> {
        let mut o = format!("%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Count {pages}/Kids[");
        (0..pages).for_each(|p| o += &format!("{} 0 R ", 4 + 2 * p));
        o += "]/Resources<</Font<</F 3 0 R>>>>>>endobj\n3 0 obj<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>endobj\n";
        for p in 0..pages {
            let c = format!("BT /F 9 Tf 9 9 Td (file {name} page {p}) Tj ET");
            let (a, b) = (4 + 2 * p, 5 + 2 * p);
            o += &format!("{a} 0 obj<</Type/Page/Parent 2 0 R/Contents {b} 0 R>>endobj\n{b} 0 obj<</Length {}>>stream\n{c}\nendstream endobj\n", c.len());
        }
        (o + "trailer<</Root 1 0 R>>\n" + mark).into_bytes()
    }

    #[test]
    fn one_bad_file_harms_no_other() {
        for threads in [1, 2, 3, 8, 16] {
            CAME.store(false, SeqCst);
            let files: Vec<Vec<u8>> = (0..60)
                .map(|k| match k {
                    7 => Vec::new(),
                    8 => b"%PDF junk".to_vec(),
                    9 => pdf(k, 50, "%owner"),
                    10 if threads > 1 => pdf(k, 50, "%helper"),
                    _ => pdf(k, 1 + k * k % 97, ""),
                })
                .collect();
            let sizes: Vec<u64> = files.iter().map(|f| f.len() as u64).collect();
            let got = Mutex::new(vec![None; files.len()]);
            let open = |k: usize| if k == 11 { Err(std::io::ErrorKind::NotFound.into()) } else { Ok(&files[k][..]) };
            extract_many(&sizes, threads, open, |k, r| {
                let r = r.map(|t| {
                    let mut v = Vec::new();
                    t.write_to(&mut v).unwrap();
                    assert_eq!(v.split(|&b| b == 12).count(), t.pages());
                    String::from_utf8(v).unwrap()
                });
                assert!(got.lock().unwrap()[k].replace(r).is_none(), "file {k} reported twice");
            });
            for (k, r) in got.into_inner().unwrap().into_iter().enumerate() {
                let r = r.expect("every file is reported");
                let bad = (7..12).contains(&k) && !(k == 10 && threads == 1);
                assert_eq!(r.is_err(), bad, "file {k}, {threads} threads: {r:?}");
                if !bad {
                    assert_eq!(r.unwrap(), crate::extract(&files[k], 1).unwrap().text);
                }
            }
        }
    }

    #[test]
    fn nothing_to_do() {
        extract_many(&[], 0, |_| Ok(&b""[..]), |_, _| panic!());
    }
}
