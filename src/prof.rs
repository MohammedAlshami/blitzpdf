//! Cheap counters for finding hot spots; used only with `--cfg prof`.
#![cfg_attr(not(prof), allow(dead_code))]
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
pub static T: [AtomicU64; 12] = [const { AtomicU64::new(0) }; 12];
pub static N: [AtomicU64; 12] = [const { AtomicU64::new(0) }; 12];
pub struct Span(usize, std::time::Instant);
pub fn span(i: usize) -> Span {
    Span(i, std::time::Instant::now())
}
impl Drop for Span {
    fn drop(&mut self) {
        T[self.0].fetch_add(self.1.elapsed().as_nanos() as u64, Relaxed);
        N[self.0].fetch_add(1, Relaxed);
    }
}
pub fn dump() {
    const L: [&str; 12] = ["load_xref", "pages()", "open_stm", "font load", "content stream()", "run()", "index_stms", "inflate build", "", "", "", ""];
    for i in 0..12 {
        let n = N[i].swap(0, Relaxed);
        let t = T[i].swap(0, Relaxed);
        if n > 0 {
            eprintln!("  {:18}{:9.3} ms  x{}", L[i], t as f64 / 1e6, n);
        }
    }
}
#[macro_export]
macro_rules! span {
    ($i:expr) => {
        #[cfg(prof)]
        let _span = $crate::prof::span($i);
    };
}

// Sampling profiler for machines where `perf` is locked down: SIGPROF every
// millisecond of CPU time, note the instruction pointer.
#[cfg(all(prof, target_os = "linux", target_arch = "x86_64"))]
pub mod sample {
    use super::*;
    static PC: [AtomicU64; 1 << 16] = [const { AtomicU64::new(0) }; 1 << 16];
    static K: AtomicU64 = AtomicU64::new(0);
    extern "C" {
        fn signal(s: i32, h: usize) -> usize;
        fn setitimer(w: i32, new: *const [i64; 4], old: *mut [i64; 4]) -> i32;
        fn sigaction(s: i32, a: *const Act, o: *mut Act) -> i32;
    }
    #[repr(C)]
    struct Act {
        h: usize,
        mask: [u64; 16],
        flags: i32,
        restorer: usize,
    }
    extern "C" fn on(_: i32, _: usize, uc: *const u64) {
        // ucontext: flags, link, stack (3 words), then gregs; RIP is greg 16.
        let ip = unsafe { *uc.add(5 + 16) };
        PC[K.fetch_add(1, Relaxed) as usize & 0xffff].store(ip, Relaxed);
    }
    pub fn start() {
        unsafe {
            let _ = signal;
            sigaction(27, &Act { h: on as usize, mask: [0; 16], flags: 4 | 0x1000_0000, restorer: 0 }, std::ptr::null_mut());
            setitimer(2, &[0, 1000, 0, 1000], std::ptr::null_mut());
        }
    }
    pub fn dump() {
        let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
        let base = u64::from_str_radix(maps.split('-').next().unwrap(), 16).unwrap();
        for p in &PC[..K.load(Relaxed).min(1 << 16) as usize] {
            println!("{:#x}", p.load(Relaxed).wrapping_sub(base));
        }
    }
}
