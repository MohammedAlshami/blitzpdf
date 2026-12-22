use std::time::Instant;

extern "C" {
    fn mmap(a: *mut u8, n: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut u8;
}

/// Maps the file read-only. It must not be truncated while we read it.
fn map(path: &str) -> std::io::Result<&'static [u8]> {
    use std::os::fd::AsRawFd;
    let f = std::fs::File::open(path)?;
    let n = f.metadata()?.len() as usize;
    if n == 0 {
        return Ok(&[]);
    }
    // SAFETY: fresh private read-only mapping that is never unmapped.
    unsafe {
        let p = mmap(std::ptr::null_mut(), n, 1, 2, f.as_raw_fd(), 0);
        if p as isize == -1 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(std::slice::from_raw_parts(p, n))
    }
}

/// `--tables`: every table as tab-separated lines; `--images`: every picture as a file.
fn parts(path: &str, threads: usize, tables: bool, images: Option<&str>) -> Result<(), String> {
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
    Ok(())
}

fn main() {
    let (mut path, mut threads, mut bench) = (None, 0, 0);
    let (mut tables, mut images) = (false, None);
    let mut a = std::env::args().skip(1);
    while let Some(x) = a.next() {
        if x == "--images" {
            images = a.next();
            continue;
        }
        let mut n = || a.next().and_then(|v| v.parse().ok()).unwrap_or(0);
        match x.as_str() {
            "--tables" => tables = true,
            "-t" => threads = n(),
            "--bench" => bench = n(),
            _ => path = Some(x),
        }
    }
    let Some(path) = path else {
        eprintln!("usage: blitzpdf FILE.pdf [-t THREADS] [--bench RUNS] [--tables] [--images FOLDER]");
        std::process::exit(2);
    };
    if tables || images.is_some() {
        if let Err(e) = parts(&path, threads, tables, images.as_deref()) {
            eprintln!("{path}: {e}");
            std::process::exit(1);
        }
        return;
    }
    let run = || -> Result<blitzpdf::Text, String> {
        let data = map(&path).map_err(|e| e.to_string())?;
        Ok(blitzpdf::extract(data, threads)?)
    };
    #[cfg(prof)]
    if std::env::var_os("BLITZ_SAMPLE").is_some() {
        blitzpdf::prof::sample::start();
        (0..bench.max(1)).for_each(|_| drop(run()));
        return blitzpdf::prof::sample::dump();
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
        return;
    }
    // `std::io::stdout` would push everything through a line buffer.
    use std::os::fd::FromRawFd;
    // SAFETY: descriptor 1 is not used by anything else in this program, and
    // `ManuallyDrop` keeps it open.
    let mut out = std::mem::ManuallyDrop::new(unsafe { std::fs::File::from_raw_fd(1) });
    let done = map(&path)
        .map_err(|e| e.to_string())
        .and_then(|d| blitzpdf::extract_to(d, threads, &mut *out).map_err(|e| e.to_string()));
    match done {
        Ok(_) => {}
        Err(e) => {
            eprintln!("{path}: {e}");
            std::process::exit(1);
        }
    }
}
