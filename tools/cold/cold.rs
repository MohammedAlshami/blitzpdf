// cold A B THREADS RUNS FILTER: interleaved whole-process wall time (spawn .. reaped),
// stdout to /dev/null, machine-wide lock per file. Prints min and median per binary.
use std::process::{Command, Stdio};
use std::time::Instant;
extern "C" { fn flock(fd: i32, op: i32) -> i32; }
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (t, n) = (&a[3], a[4].parse::<usize>().unwrap());
    let flt = a.get(5).cloned().unwrap_or_default();
    let mut files: Vec<_> = std::fs::read_dir("corpus").unwrap().map(|e| e.unwrap().path().display().to_string())
        .filter(|p| p.ends_with(".pdf") && p.contains(&flt)).collect();
    files.sort();
    println!("{:22}{:>9}{:>9}{:>9}{:>9}  speedup(median)", "cold process, ms", "A min", "A med", "B min", "B med");
    let (mut g, nf) = (0f64, files.len() as f64);
    for f in files {
        let lock = std::fs::File::create("/tmp/romapdf_bench.lock").unwrap();
        unsafe { flock(std::os::fd::AsRawFd::as_raw_fd(&lock), 2) };
        let mut r = [vec![], vec![]];
        for _ in 0..n {
            for k in 0..2 {
                let mut c = Command::new(&a[1 + k]);
                c.args([&f, "-t", t]).stdout(Stdio::null());
                let s = Instant::now();
                c.status().unwrap();
                r[k].push(s.elapsed().as_secs_f64() * 1e3);
            }
        }
        r.iter_mut().for_each(|v| v.sort_by(f64::total_cmp));
        let m = [r[0][n / 2], r[1][n / 2]];
        g += (m[0] / m[1]).ln();
        println!("{:22}{:9.3}{:9.3}{:9.3}{:9.3}  x{:.3}", f.rsplit('/').next().unwrap(), r[0][0], m[0], r[1][0], m[1], m[0] / m[1]);
    }
    println!("geomean x{:.3}", (g / nf).exp());
}
