//! A file as read-only memory, and what happens if it shrinks meanwhile.
//!
//! Touching a page that another program cut off the file raises SIGBUS, which
//! ends a process. Checking before every read would cost far more than reading;
//! instead a handler puts a page of zeros in the place of a missing one. The
//! reader takes it for damage, like any other, and `Map::whole` tells the truth
//! at the end.

use std::fs::File;
use std::path::Path;

#[cfg(unix)]
extern "C" {
    fn mmap(a: *mut u8, n: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut u8;
    fn munmap(a: *mut u8, n: usize) -> i32;
}

/// Ends with its owner: a batch may have thousands of files.
pub struct Map {
    #[cfg(unix)]
    data: &'static [u8],
    /// Elsewhere it is a copy.
    #[cfg(not(unix))]
    data: Vec<u8>,
    file: File,
}

impl std::ops::Deref for Map {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        #[allow(clippy::needless_borrow)] // one of the two is a vector
        &self.data
    }
}

#[cfg(unix)]
impl Drop for Map {
    fn drop(&mut self) {
        if !self.data.is_empty() {
            // SAFETY: made by `open`, and the slice is only lent out through
            // `deref`, for no longer than this value lives.
            unsafe { munmap(self.data.as_ptr() as *mut u8, self.data.len()) };
        }
    }
}

impl Map {
    #[cfg(not(unix))]
    pub fn open(path: impl AsRef<Path>) -> std::io::Result<Map> {
        let mut file = File::open(path)?;
        let mut data = Vec::new();
        std::io::Read::read_to_end(&mut file, &mut data)?;
        Ok(Map { data, file })
    }

    #[cfg(unix)]
    pub fn open(path: impl AsRef<Path>) -> std::io::Result<Map> {
        use std::os::fd::AsRawFd;
        let file = File::open(path)?;
        let n = file.metadata()?.len() as usize;
        if n == 0 {
            return Ok(Map { data: &[], file });
        }
        #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
        missing::catch();
        // SAFETY: fresh private read-only mapping; only `drop` ends it. What
        // Rust cannot promise is that no other program writes to the file
        // meanwhile. The bytes are never trusted for that reason: offsets and
        // lengths taken from them are checked where they are used, and that the
        // output is UTF-8 is checked in our own copy. So such a change may mix
        // up the text, but nothing worse.
        let data = unsafe {
            let p = mmap(std::ptr::null_mut(), n, 1, 2, file.as_raw_fd(), 0);
            if p as isize == -1 {
                return Err(std::io::Error::last_os_error());
            }
            std::slice::from_raw_parts(p, n)
        };
        Ok(Map { data, file })
    }

    /// An error if the file has become shorter since it was opened.
    pub fn whole(&self) -> Result<(), &'static str> {
        match self.file.metadata() {
            Ok(m) if m.len() < self.data.len() as u64 => Err("the file was cut short while it was read; text may be missing"),
            _ => Ok(()),
        }
    }
}

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
mod missing {
    use std::sync::Once;

    /// `struct sigaction` of glibc and musl on 64-bit Linux.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Action {
        handler: usize,
        mask: [u64; 16],
        flags: i32,
        restorer: usize,
    }
    /// The start of `siginfo_t` for a memory fault.
    #[repr(C)]
    struct Info {
        signal: i32,
        errno: i32,
        code: i32,
        addr: usize,
    }
    const SIGBUS: i32 = 7;
    /// The address is mapped, but nothing is there.
    const ADRERR: i32 = 2;

    extern "C" {
        fn sigaction(signal: i32, new: *const Action, old: *mut Action) -> i32;
        fn sysconf(name: i32) -> i64;
    }

    static mut PAGE: usize = 4096;

    extern "C" fn handler(signal: i32, info: *const Info, _: *mut u8) {
        // SAFETY: the kernel passes a valid record. Only system calls are made
        // here. The page replaced is one that nothing can be read from, and
        // files are the only thing mapped that can lose pages.
        unsafe {
            if (*info).code == ADRERR {
                let at = (*info).addr & !(PAGE - 1);
                // Read-only, private | fixed | anonymous.
                if super::mmap(at as *mut u8, PAGE, 1, 0x32, -1, 0) as usize == at {
                    return;
                }
            }
            // Not ours: the default action, as soon as the fault repeats.
            sigaction(signal, &Action { handler: 0, mask: [0; 16], flags: 0, restorer: 0 }, std::ptr::null_mut());
        }
    }

    pub fn catch() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            // SA_SIGINFO | SA_ONSTACK | SA_RESTART
            let new = Action { handler: handler as *const () as usize, mask: [0; 16], flags: 0x1800_0004, restorer: 0 };
            // SAFETY: `PAGE` is written before the handler can run; `new` has
            // the layout the C library expects. 30 is _SC_PAGESIZE.
            unsafe {
                PAGE = sysconf(30).max(4096) as usize;
                sigaction(SIGBUS, &new, std::ptr::null_mut());
            }
        });
    }
}

#[cfg(test)]
mod tests {
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    /// A file cut short under a mapping that is read anyway: the missing page
    /// is zeros, and `whole` sees it; the file opened again is whole.
    #[test]
    fn cut_short() {
        let dir = std::env::temp_dir().join(format!("blitzpdf-map-{}", std::process::id()));
        let path = dir.join("a.pdf");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, vec![7u8; 3 << 16]).unwrap();
        let m = super::Map::open(&path).unwrap();
        std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_len(1 << 16).unwrap();
        assert_eq!(m[(2 << 16) + 17], 0);
        assert!(m.whole().is_err());
        assert!(super::Map::open(&path).unwrap().whole().is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
