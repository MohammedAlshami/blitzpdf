// sweep RUNS CMD... : every CMD (one shell-less, space separated string each), interleaved; min / median ms
use std::process::{Command, Stdio};
extern "C" { fn flock(fd: i32, op: i32) -> i32; }
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let n: usize = a[0].parse().unwrap();
    let mut r = vec![vec![]; a.len() - 1];
    let lock = std::fs::File::create("/tmp/romapdf_bench.lock").unwrap();
    unsafe { flock(std::os::fd::AsRawFd::as_raw_fd(&lock), 2) };
    for _ in 0..n {
        for (k, c) in a[1..].iter().enumerate() {
            let w: Vec<&str> = c.split(' ').collect();
            let mut c = Command::new(w[0]);
            c.args(&w[1..]).stdout(Stdio::null()).stderr(Stdio::null());
            let s = std::time::Instant::now();
            c.status().unwrap();
            r[k].push(s.elapsed().as_secs_f64() * 1e3);
        }
    }
    for (k, c) in a[1..].iter().enumerate() {
        r[k].sort_by(f64::total_cmp);
        println!("{:8.3} {:8.3}  {}", r[k][0], r[k][n / 2], c);
    }
}
