//! An allocator for tests that gives every allocation pages of its own, with
//! an unreadable page before and behind: a read or write out of bounds ends the
//! program at once, also in assembly, which no sanitizer watches. Used when
//! built with `--cfg guard`; data then ends at the page behind (up to the
//! alignment), or with `--cfg guard="front"` begins at the one before.
//! Freed memory is unmapped, so that using it again is noticed as well.
use std::alloc::{GlobalAlloc, Layout};
use std::ffi::c_void;

extern "C" {
    fn mmap(at: *mut c_void, len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut c_void;
    fn munmap(at: *mut c_void, len: usize) -> i32;
    fn mprotect(at: *mut c_void, len: usize, prot: i32) -> i32;
}

pub struct Guard;

const PAGE: usize = 4096;
const FRONT: bool = cfg!(guard = "front");

fn pages(l: Layout) -> usize {
    l.size().max(1).next_multiple_of(PAGE)
}

// SAFETY: every allocation is a mapping of its own, large enough, and aligned
// (alignments above a page are refused).
unsafe impl GlobalAlloc for Guard {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = self.alloc_zeroed(l);
        if !p.is_null() {
            // Not zeros: reading what nobody wrote should show.
            p.write_bytes(0xa5, l.size().min(1 << 16));
        }
        p
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        let n = pages(l);
        if l.align() > PAGE {
            return std::ptr::null_mut();
        }
        // PROT_NONE; MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE.
        let m = mmap(std::ptr::null_mut(), n + 2 * PAGE, 0, 0x4022, -1, 0);
        if m as isize == -1 {
            return std::ptr::null_mut();
        }
        let p = (m as *mut u8).add(PAGE);
        if mprotect(p as *mut c_void, n, 3) != 0 {
            munmap(m, n + 2 * PAGE);
            return std::ptr::null_mut();
        }
        if FRONT { p } else { p.add((n - l.size()) & !(l.align() - 1)) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        let first = (p as usize & !(PAGE - 1)) - PAGE;
        munmap(first as *mut c_void, pages(l) + 2 * PAGE);
    }
}
