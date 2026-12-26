//! fuzz PACK [SECONDS] [FIRST] : reads every PDF of a pack (see mutate.py) in all the
//! ways there are, in one process, so that a sanitizer can watch.
//!
//! Fails if a file makes the library panic, takes longer than SECONDS (5), or
//! gives another text with other threads or in a batch. FIRST is where to go on
//! after a crash; PACK.now says which file that was. A file that fails is
//! written next to the pack. Prints one hash over all results: builds for
//! different processors must agree on it.
use blitzpdf::{extract, extract_many, extract_to, image, layout, table, Doc};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::panic::catch_unwind;
use std::sync::Mutex;
use std::time::Instant;

#[cfg(guard)]
#[path = "guard.rs"]
mod guard;
#[cfg(guard)]
#[global_allocator]
static ALLOC: guard::Guard = guard::Guard;

fn text(d: &[u8], threads: usize) -> Result<String, String> {
    extract(d, threads).map(|t| t.text).map_err(String::from)
}

/// Everything the library says about one file.
fn read(d: &[u8], hash: &mut DefaultHasher) -> Result<(), String> {
    let one = text(d, 1);
    one.hash(hash);
    let four = text(d, 4);
    if one != four {
        return Err("4 threads give another text than 1".into());
    }
    let mut out = Vec::new();
    let pages = extract_to(d, 2, &mut out).map_err(|e| e.to_string());
    if one.as_ref().map(|t| t.as_bytes()) != pages.as_ref().map(|_| &out[..]) {
        return Err("`extract_to` gives another text".into());
    }
    let Ok(l) = layout::layout(d, 1) else { return Ok(()) };
    for p in &l.pages {
        format!("{:?}{:?}{:?}", p.chars.len(), p.links, p.pictures).hash(hash);
        p.chars.iter().for_each(|c| (c.ch, c.code, c.x0.to_bits()).hash(hash));
    }
    format!("{:?}", l.outline).hash(hash);
    for t in table::all(&l.pages).iter().flatten() {
        t.grid().hash(hash);
    }
    if let Ok(doc) = Doc::open(d) {
        // Any object may be asked for, not only what is a picture.
        for n in 0..40 {
            if let Some(i) = image::image(&doc, n) {
                (i.ext, i.width, i.height, i.data).hash(hash);
            }
        }
    }
    Ok(())
}

fn main() {
    let mut a = std::env::args().skip(1);
    let path = a.next().expect("usage: fuzz PACK [SECONDS] [FIRST]");
    if path == "probe" {
        // For build.sh: reads just outside an allocation, which must be fatal.
        let v = std::hint::black_box(vec![1u8; 4096]);
        let at = if a.next().as_deref() == Some("before") { -1 } else { 4096 };
        // SAFETY: none, that is the point.
        println!("not noticed: {}", unsafe { v.as_ptr().offset(at).read_volatile() });
        return;
    }
    let most: f64 = a.next().map_or(5.0, |s| s.parse().unwrap());
    let first: usize = a.next().map_or(0, |s| s.parse().unwrap());
    let pack = std::fs::read(&path).unwrap();
    let (mut files, mut b) = (Vec::new(), &pack[..]);
    while let Some((n, rest)) = b.split_first_chunk() {
        let (f, rest) = rest.split_at(u32::from_le_bytes(*n) as usize);
        files.push(Box::<[u8]>::from(f)); // on its own, so that reading past its end shows
        b = rest;
    }
    drop(pack);
    let (mut bad, mut hash, mut slowest) = (0, DefaultHasher::new(), (0.0, 0));
    let mut fail = |k: usize, why: &str| {
        let name = format!("{path}.{k}.pdf");
        std::fs::write(&name, &files[k]).unwrap();
        println!("BAD {name}: {why}");
        bad += 1;
    };
    for (k, f) in files.iter().enumerate().skip(first) {
        // What to look at if the process dies.
        std::fs::write(format!("{path}.now"), k.to_string()).unwrap();
        let t = Instant::now();
        let r = catch_unwind(|| {
            let mut h = DefaultHasher::new();
            read(f, &mut h).map(|_| h.finish())
        });
        let s = t.elapsed().as_secs_f64();
        if s > slowest.0 {
            slowest = (s, k);
        }
        match r {
            Err(_) => fail(k, "panic"),
            Ok(Err(e)) => fail(k, &e),
            Ok(Ok(h)) => h.hash(&mut hash),
        }
        if s > most {
            fail(k, &format!("{s:.1} s"));
        }
    }
    std::fs::write(format!("{path}.now"), "batch").unwrap();
    for threads in [1, 3, 8] {
        let sizes: Vec<u64> = files.iter().map(|f| f.len() as u64).collect();
        let got: Mutex<Vec<Option<Result<String, String>>>> = Mutex::new(vec![None; files.len()]);
        extract_many(&sizes, threads, |k| Ok(&files[k][..]), |k, r| {
            let r = r.map(|t| {
                let mut v = Vec::new();
                t.write_to(&mut v).unwrap();
                String::from_utf8(v).expect("valid text")
            });
            got.lock().unwrap()[k] = Some(r);
        });
        for (k, r) in got.into_inner().unwrap().into_iter().enumerate() {
            if catch_unwind(|| text(&files[k], 1)).ok() != r {
                fail(k, &format!("a batch with {threads} threads gives another text"));
            }
        }
    }
    println!("{} files, {bad} bad, slowest {:.2} s (number {}), hash {:016x}", files.len(), slowest.0, slowest.1, hash.finish());
    std::process::exit((bad > 0) as i32);
}
