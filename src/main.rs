#![cfg_attr(not(test), no_main)] // the test harness brings its own
use std::ffi::{CStr, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::time::Instant;

extern "C" {
    fn mmap(a: *mut u8, n: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut u8;
    fn munmap(a: *mut u8, n: usize) -> i32;
    fn fcntl(fd: i32, cmd: i32, ...) -> i32;
    fn open(path: *const std::ffi::c_char, flags: i32, ...) -> i32;
    fn _exit(code: i32) -> !;
}

/// Maps the file read-only. It must not be truncated while we read it.
fn map(path: &OsStr) -> std::io::Result<&'static [u8]> {
    use std::os::fd::AsRawFd;
    let f = std::fs::File::open(path)?;
    let n = f.metadata()?.len() as usize;
    if n == 0 {
        return Ok(&[]);
    }
    // SAFETY: fresh private read-only mapping; only `Mapped` ever ends one.
    unsafe {
        let p = mmap(std::ptr::null_mut(), n, 1, 2, f.as_raw_fd(), 0);
        if p as isize == -1 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(std::slice::from_raw_parts(p, n))
    }
}

/// A mapping that ends with its owner: a batch may have thousands of files.
struct Mapped(&'static [u8]);
impl std::ops::Deref for Mapped {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        self.0
    }
}
impl Drop for Mapped {
    fn drop(&mut self) {
        if !self.0.is_empty() {
            // SAFETY: made by `map`, and nobody else holds the slice: it is
            // only lent out through `deref`.
            unsafe { munmap(self.0.as_ptr() as *mut u8, self.0.len()) };
        }
    }
}

/// Names for the output files: `a.pdf` becomes `a.txt`. Files that share a name
/// get their directories in front, and a number if that is not enough.
fn names(files: &[&OsStr]) -> Vec<String> {
    let files: Vec<String> = files.iter().map(|f| f.to_string_lossy().into_owned()).collect();
    let stem = |p: &str| match p.len().checked_sub(4).and_then(|k| p.get(k..)) {
        Some(e) if e.eq_ignore_ascii_case(".pdf") => p[..p.len() - 4].to_string(),
        _ => p.to_string(),
    };
    let base: Vec<String> = files.iter().map(|f| stem(f.rsplit('/').next().unwrap())).collect();
    let mut count = std::collections::HashMap::new();
    base.iter().for_each(|b| *count.entry(b.clone()).or_insert(0usize) += 1);
    let mut used = std::collections::HashSet::new();
    let name = |(b, f): (&String, &String)| {
        let dirs = || stem(f.trim_start_matches(['.', '/'])).replace('/', "_");
        let n = if count[b] == 1 { b.clone() } else { dirs() };
        (1..).map(|k| if k == 1 { format!("{n}.txt") } else { format!("{n}.{k}.txt") }).find(|n| used.insert(n.clone())).unwrap()
    };
    base.iter().zip(&files).map(name).collect()
}

/// Writes the text of every file into directory `out`; false if any failed.
fn batch(out: &OsStr, files: &[&OsStr], threads: usize) -> bool {
    if let Err(e) = std::fs::create_dir_all(out) {
        eprintln!("{}: {e}", out.display());
        return false;
    }
    let names = names(files);
    use std::os::unix::fs::MetadataExt;
    let (mut sizes, mut inputs) = (Vec::new(), std::collections::HashSet::new());
    for f in files {
        let m = std::fs::metadata(f).ok();
        sizes.push(m.as_ref().map_or(0, |m| m.len()));
        inputs.extend(m.map(|m| (m.dev(), m.ino())));
    }
    let good = std::sync::atomic::AtomicBool::new(true);
    blitzpdf::extract_many(
        &sizes,
        threads,
        |k| map(files[k]).map(Mapped),
        |k, r| {
            let r = r.and_then(|t| {
                let path = std::path::Path::new(out).join(&names[k]);
                // Not over an input: it may be mapped at this moment.
                if std::fs::metadata(&path).is_ok_and(|m| inputs.contains(&(m.dev(), m.ino()))) {
                    return Err(format!("{} is an input file", path.display()));
                }
                let w = std::fs::File::create(&path).and_then(|mut f| t.write_to(&mut f));
                w.map_err(|e| format!("{}: {e}", path.display()))
            });
            if let Err(e) = r {
                eprintln!("{}: {e}", files[k].display());
                good.store(false, std::sync::atomic::Ordering::Relaxed);
            }
        },
    );
    good.into_inner()
}

/// `--tables`: every table as tab-separated lines; `--images`: every picture as a file.
fn parts(path: &OsStr, threads: usize, tables: bool, images: Option<&OsStr>) -> Result<(), String> {
    use std::io::Write;
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    let doc = blitzpdf::layout::layout(&data, threads)?;
    let mut out = std::io::BufWriter::new(std::io::stdout());
    let mut say = |s: String| writeln!(out, "{s}").map_err(|e| e.to_string());
    if tables {
        for (n, t) in blitzpdf::table::all(&doc.pages).iter().enumerate().flat_map(|(n, p)| p.iter().map(move |t| (n, t))) {
            say(format!("# page {}: {}", n + 1, t.caption))?;
            for r in t.grid() {
                say(r.join("\t"))?;
            }
            say(String::new())?;
        }
    }
    if let Some(dir) = images {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let pdf = blitzpdf::Doc::open(&data)?;
        let mut seen = std::collections::HashSet::new();
        for (n, p) in doc.pages.iter().enumerate() {
            for x in p.pictures.iter().filter(|x| x.object != 0) {
                if !seen.insert(x.object) {
                    continue;
                }
                let Some(i) = blitzpdf::image::image(&pdf, x.object) else { continue };
                let name = format!("page{}-{}.{}", n + 1, x.object, i.ext);
                std::fs::write(std::path::Path::new(dir).join(&name), &i.data).map_err(|e| e.to_string())?;
                say(format!("{name}\t{}x{}", i.width, i.height))?;
            }
        }
    }
    out.flush().map_err(|e| e.to_string())
}

/// The C entry point. std's own one first reads /proc/self/maps, installs signal
/// handlers and more, which takes as long as the text of a short paper.
#[cfg_attr(not(test), export_name = "main")]
#[cfg_attr(test, allow(dead_code))]
extern "C" fn start(argc: i32, argv: *const *const std::ffi::c_char) -> i32 {
    // SAFETY: the C runtime passes `argc` valid strings that live forever; the
    // other calls take no memory of ours. As in std, a missing standard stream
    // becomes /dev/null (1 = F_GETFD, 2 = O_RDWR), or the first file we open
    // would take its place. `_exit` ends the process: nothing is buffered, and
    // the kernel frees memory faster than we could.
    unsafe {
        for fd in 0..3 {
            if fcntl(fd, 1) == -1 {
                open(c"/dev/null".as_ptr(), 2);
            }
        }
        let args = (1..argc.max(1) as usize).map(|i| OsStr::from_bytes(CStr::from_ptr(*argv.add(i)).to_bytes()));
        _exit(std::panic::catch_unwind(|| real_main(args)).unwrap_or(101))
    }
}

fn real_main(mut a: impl Iterator<Item = &'static OsStr>) -> i32 {
    let (mut path, mut threads, mut bench) = (None, 0, 0);
    let (mut tables, mut images, mut out, mut files) = (false, None, None, Vec::new());
    while let Some(x) = a.next() {
        if x == "--images" {
            images = a.next();
            continue;
        }
        if x == "--batch" {
            out = a.next();
            if out.is_none() {
                path = None;
                break;
            }
            continue;
        }
        let mut n = || a.next().and_then(|v| v.to_str()?.parse().ok()).unwrap_or(0);
        match x.to_str().unwrap_or("") {
            "--tables" => tables = true,
            "-t" => threads = n(),
            "--bench" => bench = n(),
            _ if out.is_some() => files.push(x),
            _ => path = Some(x),
        }
    }
    if let Some(out) = out {
        files.extend(path); // named before `--batch`
        return !batch(out, &files, threads) as i32;
    }
    let Some(path) = path else {
        eprintln!("usage: blitzpdf FILE.pdf [-t THREADS] [--bench RUNS] [--tables] [--images FOLDER]\n       blitzpdf --batch FOLDER [-t THREADS] FILES.pdf...");
        return 2;
    };
    if tables || images.is_some() {
        if let Err(e) = parts(path, threads, tables, images) {
            eprintln!("{}: {e}", path.display());
            return 1;
        }
        return 0;
    }
    let run = || -> Result<blitzpdf::Text, String> {
        let data = map(path).map_err(|e| e.to_string())?;
        Ok(blitzpdf::extract(data, threads)?)
    };
    #[cfg(prof)]
    if std::env::var_os("BLITZ_SAMPLE").is_some() {
        blitzpdf::prof::sample::start();
        (0..bench.max(1)).for_each(|_| drop(run()));
        blitzpdf::prof::sample::dump();
        return 0;
    }
    if bench > 0 {
        let mut t: Vec<f64> = (0..bench)
            .map(|_| {
                let s = Instant::now();
                let r = run();
                let e = s.elapsed().as_secs_f64() * 1e3;
                std::hint::black_box(&r);
                e
            })
            .collect();
        t.sort_by(f64::total_cmp);
        println!("{:.3} {:.3}", t[0], t[t.len() / 2]);
        return 0;
    }
    // `std::io::stdout` would push everything through a line buffer.
    use std::os::fd::FromRawFd;
    // SAFETY: descriptor 1 is not used by anything else in this program, and
    // `ManuallyDrop` keeps it open.
    let mut out = std::mem::ManuallyDrop::new(unsafe { std::fs::File::from_raw_fd(1) });
    let done = map(path)
        .map_err(|e| e.to_string())
        .and_then(|d| blitzpdf::extract_to(d, threads, &mut *out).map_err(|e| e.to_string()));
    match done {
        Ok(_) => 0,
        Err(e) => {
            eprintln!("{}: {e}", path.display());
            1
        }
    }
}
