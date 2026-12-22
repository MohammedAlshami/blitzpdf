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

fn main() {
    let (mut path, mut threads, mut bench) = (None, 0, 0);
    let mut a = std::env::args().skip(1);
    while let Some(x) = a.next() {
        let mut n = || a.next().and_then(|v| v.parse().ok()).unwrap_or(0);
        match x.as_str() {
            "-t" => threads = n(),
            "--bench" => bench = n(),
            _ => path = Some(x),
        }
    }
    let Some(path) = path else {
        eprintln!("usage: blitzpdf FILE.pdf [-t THREADS] [--bench RUNS]");
        std::process::exit(2);
    };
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
