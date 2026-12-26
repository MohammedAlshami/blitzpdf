#![cfg_attr(all(unix, not(test)), no_main)] // the test harness brings its own
mod map;

use map::Map;
use std::ffi::OsStr;
use std::time::Instant;

#[cfg(unix)]
extern "C" {
    fn fcntl(fd: i32, cmd: i32, ...) -> i32;
    fn open(path: *const std::ffi::c_char, flags: i32, ...) -> i32;
    fn _exit(code: i32) -> !;
}

/// Names for the output files: `a.pdf` becomes `a.txt`. Files that share a name
/// get their directories in front, and a number if that is not enough.
fn names(files: &[&OsStr]) -> Vec<String> {
    let files: Vec<String> = files
        .iter()
        .map(|f| f.to_string_lossy().into_owned())
        .map(|f| if cfg!(windows) { f.replace('\\', "/").replace(':', "") } else { f })
        .collect();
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

/// Makes the file `path` through another one that is then given its name. A
/// link that waits there under that name is replaced, not followed to whatever
/// it points at, and nobody ever finds half a file.
fn write_file(path: &std::path::Path, fill: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>) -> std::io::Result<()> {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let part = path.with_file_name(format!(".blitzpdf-{}-{n}.part", std::process::id()));
    // `create_new` follows no link either, and never opens what is there.
    let mut f = std::fs::File::create_new(&part)?;
    let r = fill(&mut f).and_then(|_| std::fs::rename(&part, path));
    if r.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    r
}

/// Writes the text of every file into directory `out`; false if any failed.
fn batch(out: &OsStr, files: &[&OsStr], threads: usize) -> bool {
    if let Err(e) = std::fs::create_dir_all(out) {
        eprintln!("{}: {e}", out.display());
        return false;
    }
    let names = names(files);
    let (mut sizes, mut inputs) = (Vec::new(), std::collections::HashSet::new());
    for f in files {
        let m = std::fs::metadata(f).ok();
        sizes.push(m.as_ref().map_or(0, |m| m.len()));
        inputs.extend(identity(std::path::Path::new(f)));
    }
    let good = std::sync::atomic::AtomicBool::new(true);
    blitzpdf::extract_many(
        &sizes,
        threads,
        |k| Map::open(files[k]),
        |k, r| {
            let cut = std::fs::metadata(files[k]).is_ok_and(|m| m.len() < sizes[k]);
            let r = r.and_then(|t| {
                let path = std::path::Path::new(out).join(&names[k]);
                // Not over an input: it may be mapped at this moment.
                if identity(&path).is_some_and(|i| inputs.contains(&i)) {
                    return Err(format!("{} is an input file", path.display()));
                }
                let w = write_file(&path, |f| t.write_to(f));
                w.map_err(|e| format!("{}: {e}", path.display()))
            });
            let r = if cut { Err("the file was cut short while it was read; text may be missing".to_string()) } else { r };
            if let Err(e) = r {
                eprintln!("{}: {e}", files[k].display());
                good.store(false, std::sync::atomic::Ordering::Relaxed);
            }
        },
    );
    good.into_inner()
}

/// The same for two paths to one file.
#[cfg(unix)]
fn identity(path: &std::path::Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).ok().map(|m| (m.dev(), m.ino()))
}
#[cfg(not(unix))]
fn identity(path: &std::path::Path) -> Option<std::path::PathBuf> {
    std::fs::canonicalize(path).ok()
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
                write_file(&std::path::Path::new(dir).join(&name), |f| f.write_all(&i.data)).map_err(|e| e.to_string())?;
                say(format!("{name}\t{}x{}", i.width, i.height))?;
            }
        }
    }
    out.flush().map_err(|e| e.to_string())
}

/// The C entry point. std's own one first reads /proc/self/maps, installs signal
/// handlers and more, which takes as long as the text of a short paper.
#[cfg(unix)]
#[cfg_attr(not(test), export_name = "main")]
#[cfg_attr(test, allow(dead_code))]
extern "C" fn start(argc: i32, argv: *const *const std::ffi::c_char) -> i32 {
    use std::{ffi::CStr, os::unix::ffi::OsStrExt};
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

#[cfg(not(unix))]
fn main() {
    let args = std::env::args_os().skip(1).map(|a| &*Box::leak(a.into_boxed_os_str()));
    std::process::exit(real_main(args))
}

/// Standard output without the line buffer of `std::io::stdout`.
#[cfg(unix)]
fn output() -> std::mem::ManuallyDrop<std::fs::File> {
    use std::os::fd::FromRawFd;
    // SAFETY: descriptor 1 is not used by anything else in this program, and
    // `ManuallyDrop` keeps it open.
    std::mem::ManuallyDrop::new(unsafe { std::fs::File::from_raw_fd(1) })
}
#[cfg(not(unix))]
fn output() -> Box<std::io::BufWriter<std::io::Stdout>> {
    Box::new(std::io::BufWriter::with_capacity(1 << 20, std::io::stdout()))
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
        let m = Map::open(path).map_err(|e| e.to_string())?;
        let text = blitzpdf::extract(&m, threads)?;
        m.whole()?;
        Ok(text)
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
    let mut out = output();
    let done = Map::open(path).map_err(|e| e.to_string()).and_then(|m| {
        let done = blitzpdf::extract_to(&m, threads, &mut *out).map_err(|e| e.to_string());
        std::io::Write::flush(&mut *out).map_err(|e| e.to_string())?;
        m.whole()?; // the better explanation if both went wrong
        done
    });
    match done {
        Ok(_) => 0,
        Err(e) => {
            eprintln!("{}: {e}", path.display());
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A link planted in the output folder must not lead the text elsewhere.
    #[cfg(unix)]
    #[test]
    fn links_are_not_followed() {
        let dir = std::env::temp_dir().join(format!("blitzpdf-out-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (own, out) = (dir.join("own"), dir.join("a.txt"));
        std::fs::write(&own, "mine").unwrap();
        std::os::unix::fs::symlink(&own, &out).unwrap();
        std::fs::write(dir.join("a.pdf"), "%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Count 1/Kids[3 0 R]>>endobj\n3 0 obj<</Type/Page>>endobj\ntrailer<</Root 1 0 R>>").unwrap();
        assert!(batch(dir.as_os_str(), &[dir.join("a.pdf").as_os_str()], 1));
        assert_eq!(std::fs::read_to_string(&own).unwrap(), "mine");
        assert!(std::fs::symlink_metadata(&out).unwrap().is_file());
        // Nothing half done is left, not even when writing fails.
        assert!(write_file(&out, |_| Err(std::io::ErrorKind::Other.into())).is_err());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn output_names() {
        let n = |f: &[&str]| names(&f.iter().map(OsStr::new).collect::<Vec<_>>());
        assert_eq!(n(&["x/a.pdf", "y/a.PDF", "b", "../../etc/passwd", "a.pdf"]), ["x_a.txt", "y_a.txt", "b.txt", "passwd.txt", "a.txt"]);
        for name in n(&["..", "/", "../..", "a/..", "", "a/", "x/../a.pdf", "y/../a.pdf"]) {
            assert!(!name.contains('/') && name.ends_with(".txt") && name != "..", "{name}");
        }
    }
}
