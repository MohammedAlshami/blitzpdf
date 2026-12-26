//! DEFLATE decoder tuned for PDF: thousands of tiny streams, so building the
//! tables matters as much as the decode loop. Two ideas carry the speed:
//!
//! * One table entry holds up to two literals *and* a match length, and an
//!   entry without a match selects a null distance. Each loop turn then does
//!   the same work whatever the symbols are, so there is almost nothing for
//!   the branch predictor to get wrong.
//! * Fused entries are inserted as if they were codes of their own while the
//!   table grows by doubling: one store per pair instead of a pass over it.
//!
//! Truncated or corrupt input keeps what was decoded before the error.

const LT: u32 = 11;
const DT: u32 = 9;
const DM: usize = (1 << DT) - 1;
const LN: usize = 4608;
const DN: usize = 2048;

// The bit buffer keeps 3 stale bits below the next unread one, so masking it
// gives a byte offset into a table of u64: unscaled loads are a cycle faster.
//
// Litlen entry, laid out so that adding two entries fuses them:
//   0..8   bits to consume, extra bits included
//   8..10  number of literals; 12..14 kind and 15 flag of exceptional entries
//   16..22 where the extra bits start in the buffer; subtable: its index bits
//   24..33 length base (0 = no match); 24..38 subtable: its start
//   36..52 literals
//   52..64 mask for the distance table (0 = no match, reads the null distance)
const EXC: u64 = 1 << 15;
const EOB: u64 = EXC | 1 << 12;
const SUB: u64 = EXC | 2 << 12;
const BAD: u64 = EXC | 3 << 12;
const KIND: u64 = 3 << 12;
const DMASK: u64 = (DM as u64) << 55;
// Distance entry: 0..8 as above, 8..14 like 16..22, 16..32 base or start.
const DEXC: u64 = 1 << 15;
const DBAD: u64 = DEXC | 1 << 14;

/// Room the loop needs per turn: 2 literals + 258 + one oversized copy.
const SLACK: usize = 384;
/// Input bytes one turn may touch: up to 4 fills, which all together move on by
/// no more than the bits used (at most 15 bytes) before the last reads its 8. The
/// assembly fills only once per turn and may go `NEAR - 8` bytes further.
const NEAR: usize = 24;
const PAD: usize = 96;
/// Code lengths, with room for a last repeat that runs too far.
const LENS: usize = 1024;

const fn lit_templates() -> [u64; 288] {
    let mut t = [BAD; 288];
    let mut i = 0;
    while i < 256 {
        t[i] = (1 << 8) | ((i as u64) << 36);
        i += 1;
    }
    t[256] = EOB;
    let mut base = 3;
    i = 0;
    while i < 28 {
        let ext = if i < 8 { 0 } else { (i as u64 - 4) / 4 };
        t[257 + i] = DMASK | (base << 24) | ext;
        base += 1 << ext;
        i += 1;
    }
    t[285] = DMASK | (258 << 24);
    t
}
const fn dist_templates() -> [u64; 32] {
    let mut t = [DBAD; 32];
    let (mut i, mut base) = (0, 1);
    while i < 30 {
        let ext = if i < 4 { 0 } else { (i as u64 - 2) / 2 };
        t[i] = (base << 16) | ext;
        base += 1 << ext;
        i += 1;
    }
    t
}
static LIT_T: [u64; 288] = lit_templates();
static DIST_T: [u64; 32] = dist_templates();
/// Code-length code: 0..8 bits with extra, 8..16 where the extra starts in the
/// buffer, 16..24 repeat base, 24..28 value, 28..32 mask that keeps the last value.
static PRE_T: [u64; 19] = {
    let mut t = [0u64; 19];
    let mut i = 0;
    while i < 16 {
        t[i] = (i as u64) << 24 | 1 << 16 | 3 << 8;
        i += 1;
    }
    t[16] = 15 << 28 | 3 << 16 | 3 << 8 | 2;
    t[17] = 3 << 16 | 3 << 8 | 3;
    t[18] = 11 << 16 | 3 << 8 | 7;
    t
};
/// A hole: repeats so often that the loop over the lengths ends.
const PRE_BAD: u64 = 1 << 32 | 248 << 16 | 3 << 8;
/// Masks for the first `n` bytes; runs of 7 and more are always zeros.
static RUN: [u64; 8] = [0, !0 >> 56, !0 >> 48, !0 >> 40, !0 >> 32, !0 >> 24, !0 >> 16, 0];

#[inline(always)]
fn low(x: u64, n: u32) -> u64 {
    #[cfg(all(target_arch = "x86_64", target_feature = "bmi2"))]
    // SAFETY: the instruction is statically enabled.
    return unsafe { std::arch::x86_64::_bzhi_u64(x, n) };
    #[cfg(not(all(target_arch = "x86_64", target_feature = "bmi2")))]
    return x & ((1u64 << (n & 63)) - 1);
}

/// Working memory for building one table. Reused, never cleared.
struct Codes {
    count: [u16; 16],
    offs: [u16; 17],
    complete: bool,
    max: u32,
    /// Symbols in canonical order, and their bit-reversed codes.
    sym: [u16; 288 + 16],
    rev: [u16; 288 + 16],
    /// Entries of the short codes as first and as second of a pair.
    one: [u64; 288],
    two: [u64; 288],
}

impl Codes {
    /// Sorts the symbols in `used` (minus `bias`; those with a code, rising).
    /// `count` must hold how often each length occurs among them.
    #[inline(always)]
    fn sort(&mut self, lens: &[u8; LENS], used: &[u16], bias: u16) -> Option<()> {
        let (mut left, mut code, mut at) = (1i32, 0u32, 0u32);
        self.max = 0;
        debug_assert!(used.len() <= 288);
        for l in 1..16 {
            let c = self.count[l] as u32;
            self.offs[l] = at as u16;
            left = (left << 1) - c as i32;
            code <<= 1;
            if c != 0 {
                if left < 0 || at + c > 288 {
                    return None;
                }
                self.max = l as u32;
                let mut k = 0;
                while k < c {
                    // A full vector each time; the array has room for it.
                    let r: &mut [u16; 16] = (&mut self.rev[(at + k) as usize..][..16]).try_into().unwrap();
                    for (i, r) in r.iter_mut().enumerate() {
                        *r = (((code + k) as u16).wrapping_add(i as u16) << (16 - l)).reverse_bits();
                    }
                    k += 16;
                }
            }
            code += c;
            at += c;
        }
        self.offs[16] = at as u16;
        self.complete = left == 0;
        let mut o = self.offs;
        for &u in used {
            let k = &mut o[lens[u as usize % LENS] as usize & 15];
            self.sym[*k as usize % 300] = u - bias;
            *k += 1;
        }
        Some(())
    }
}

/// Doubles a table of `cur` entries.
#[inline(always)]
fn double<T: Copy, const N: usize>(tab: &mut [T], cur: usize) {
    debug_assert!(cur.max(N) + cur <= tab.len());
    let mut i = 0;
    while i < cur {
        // SAFETY: tables have room for one vector past the doubled size.
        unsafe {
            let p = tab.as_mut_ptr();
            let v = (p.add(i) as *const [T; N]).read_unaligned();
            (p.add(cur + i) as *mut [T; N]).write_unaligned(v);
        }
        i += N;
    }
}

/// Codes longer than the root table. Canonical order keeps codes with a
/// common prefix adjacent. `tab` starts at the root, subtables follow it.
fn long_codes(
    s: &Codes,
    tab: &mut [u64],
    tb: u32,
    hole: u64,
    link: impl Fn(u64, u32) -> u64,
    entry: impl Fn(usize, u32) -> u64,
) -> Option<()> {
    let size = 1usize << tb;
    let (mut next, mut prefix, mut start, mut sb) = (size, usize::MAX, 0usize, 0u32);
    for l in tb + 1..=s.max {
        for k in s.offs[l as usize] as usize..s.offs[l as usize + 1] as usize {
            let rev = s.rev[k] as usize;
            let p = rev & (size - 1);
            if p != prefix {
                prefix = p;
                sb = l - tb;
                let mut used = s.offs[l as usize + 1] as usize - k;
                while used < (1 << sb) && tb + sb < s.max {
                    sb += 1;
                    used = (used << 1) + s.count[(tb + sb) as usize] as usize;
                }
                start = next;
                next += 1 << sb;
                let sub = tab.get_mut(start..next)?;
                if !s.complete {
                    sub.fill(hole);
                }
                tab[p] = link(start as u64, sb);
            }
            let e = entry(k, l - tb);
            let mut i = rev >> tb;
            while i < (1 << sb) {
                tab[start + i] = e;
                i += 1 << (l - tb);
            }
        }
    }
    Some(())
}

fn build_lit(s: &mut Codes, tab: &mut [u64; LN]) -> Option<()> {
    let mut lits = [0u16; 16]; // end of the literals within each length
    let mut min = 16;
    tab[0] = BAD;
    let mut cur = 1usize;
    for l in 1..=LT.min(s.max) as usize {
        double::<u64, 4>(tab, cur);
        cur <<= 1;
        let (from, to) = (s.offs[l] as usize, s.offs[l + 1] as usize);
        let mut nl = from;
        for k in from..to {
            let sym = s.sym[k] as usize % 288;
            let t = LIT_T[sym] + (l | l << 16) as u64;
            // Only the first adds the 3 stale bits.
            let one = t + (3 << 16);
            s.one[k] = one;
            // A second literal goes one byte further.
            s.two[k] = if sym < 256 { t + ((sym as u64 * 255) << 36) } else { t };
            nl += (sym < 256) as usize;
            tab[s.rev[k] as usize & ((1 << LT) - 1)] = one;
        }
        lits[l] = nl as u16;
        if to > from && min == 16 {
            min = l;
        }
        // Pairs that take `l` bits together act like codes of length `l`.
        for l1 in min..(l + 1).saturating_sub(min) {
            let l2 = l - l1;
            let first = s.offs[l1] as usize..lits[l1] as usize;
            let (from, to) = (s.offs[l2] as usize, s.offs[l2 + 1] as usize);
            for i in first {
                let (e, r) = (s.one[i], s.rev[i] as usize);
                for (&two, &rev) in s.two[from..to].iter().zip(&s.rev[from..to]) {
                    tab[(r | (rev as usize) << l1) & ((1 << LT) - 1)] = e + two;
                }
            }
        }
    }
    while cur < 1 << LT {
        double::<u64, 4>(tab, cur);
        cur <<= 1;
    }
    if s.max > LT {
        let link = |start, sb| SUB | start << 24 | (sb << 16 | LT) as u64;
        long_codes(s, tab, LT, BAD, link, |k, l| LIT_T[s.sym[k] as usize] + (l | (l + 3) << 16) as u64)?;
    }
    Some(())
}

/// The null distance is entry 0, the root table starts at `DM`.
fn build_dist(s: &Codes, tab: &mut [u64; DN]) -> Option<()> {
    tab[0] = 3 << 8; // no extra bits: skips the stale ones
    let tab = &mut tab[DM..];
    tab[0] = DBAD;
    let mut cur = 1usize;
    let e = |k: usize, l: u32| DIST_T[s.sym[k] as usize & 31] + (l | (l + 3) << 8) as u64;
    for l in 1..=DT as usize {
        double::<u64, 4>(tab, cur);
        cur <<= 1;
        for k in s.offs[l] as usize..s.offs[l + 1] as usize {
            tab[s.rev[k] as usize] = e(k, l as u32);
        }
    }
    if s.max > DT {
        long_codes(s, tab, DT, DBAD, |start, sb| DEXC | start << 16 | (sb << 8 | DT) as u64, e)?;
    }
    Some(())
}

struct Tables {
    lit: [u64; LN],
    dist: [u64; DN],
}

/// Called when a streaming buffer is full (`out.len()` = bytes decoded so far;
/// this stream began at the given offset, or earlier). It may drop bytes from
/// the front as long as 32 KB of history stay, and returns the new offset.
/// `None` = nothing could be dropped, the buffer must grow.
pub type Sink<'a> = dyn FnMut(&mut Vec<u8>, usize) -> Option<usize> + 'a;
/// Streaming buffers are drained at this size: they stay inside the L2 cache.
/// (`--cfg tiny` makes them minimal to put window edges everywhere in tests.)
pub const WINDOW: usize = if cfg!(tiny) { 45 << 10 } else { 192 << 10 };

pub struct Inflater {
    dynamic: Tables,
    /// Kept apart, so that it is built once: some writers mix both kinds.
    fixed: Option<Box<Tables>>,
    codes: Codes,
}

impl Default for Inflater {
    fn default() -> Self {
        Self::new()
    }
}

enum End {
    Block,
    Full,
    Error,
}

/// Reader and writer state. Pointers, because the input switches to a padded
/// copy of its last bytes, and the output moves when it grows.
struct St<'a, 'b> {
    p: *const u8,
    /// A turn may start with `p` up to here; 0 once `p` points into `pad`.
    lim: usize,
    end: *const u8,
    bb: u64,
    /// Valid bits plus 3; only the low 6 bits of the number count.
    bits: u32,
    op: *mut u8,
    op_lim: usize,
    base: usize,
    max: usize,
    out: &'a mut Vec<u8>,
    sink: Option<&'a mut Sink<'b>>,
    pad: &'a mut [u8; PAD],
    /// Output length at the last check for the end of the input.
    good: usize,
    /// In the pad: decode on into the zeros first, check afterwards.
    #[allow(dead_code)] // only the fast code asks
    hope: bool,
}

impl St<'_, '_> {
    /// SAFETY: 8 bytes must be readable at `p`: `near_end` was called if `p > lim`.
    #[inline(always)]
    unsafe fn fill(&mut self) {
        self.bb |= u64::from_le((self.p as *const u64).read_unaligned()) << (self.bits & 63);
        self.p = self.p.add((!self.bits >> 3 & 7) as usize);
        self.bits |= 56;
    }

    #[inline(always)]
    fn take(&mut self, n: u32) -> u32 {
        let v = low(self.bb >> 3, n);
        self.bb >>= n;
        self.bits = self.bits.wrapping_sub(n);
        v as u32
    }

    #[inline(always)]
    fn refill(&mut self) -> Option<()> {
        if self.p as usize > self.lim {
            self.near_end()?;
        }
        // SAFETY: checked above.
        unsafe { self.fill() };
        Some(())
    }

    /// Were more bits used than exist? Only meaningful in the pad.
    fn over(&self) -> bool {
        let left = self.end as isize - self.p as isize;
        left * 8 + ((self.bits & 63) as isize) < 3
    }

    /// Moves the last bytes to the zero-padded buffer. There, takes back what
    /// was decoded since the last check if that used more bits than exist.
    #[cold]
    #[inline(never)]
    fn near_end(&mut self) -> Option<()> {
        if self.lim != 0 {
            // `p <= end`, as every fill so far only took real bytes. Whole
            // bytes in the buffer come along: a stored block gives them back.
            let n = self.end as usize - self.p as usize;
            let held = (self.bits & 63).saturating_sub(3) as usize / 8;
            // SAFETY: `n` bytes are left and `held` were read from just
            // before `p`; the slice checks the pad.
            unsafe {
                let to = self.pad[..held + n].as_mut_ptr();
                std::ptr::copy_nonoverlapping(self.p.sub(held), to, held + n);
            }
            self.p = self.pad.as_ptr().wrapping_add(held);
            self.end = self.p.wrapping_add(n);
            self.lim = 0;
        } else if self.over() {
            self.op = self.out.as_mut_ptr().wrapping_add(self.good);
            return None;
        }
        self.good = self.len();
        Some(())
    }

    fn len(&self) -> usize {
        self.op as usize - self.out.as_ptr() as usize
    }

    fn full(&self) -> bool {
        self.len() - self.base >= self.max
    }

    fn set_limit(&mut self) {
        let start = self.out.as_ptr() as usize;
        let cap = self.out.capacity() - SLACK;
        self.op_lim = start + cap.min(self.base.saturating_add(self.max));
    }

    #[cold]
    #[inline(never)]
    fn grow(&mut self, extra: usize) {
        let mut n = self.len();
        // SAFETY: everything below `op` is initialised and within capacity.
        unsafe { self.out.set_len(n) };
        // Bytes that may still be taken back must not reach the sink.
        let certain = self.lim != 0 || !self.over();
        if let Some(f) = self.sink.as_mut().filter(|_| certain && n >= WINDOW - SLACK) {
            if let Some(b) = f(self.out, self.base) {
                self.base = b;
                n = self.out.len();
                self.good = n;
            }
        }
        if self.out.capacity() - n < extra + SLACK * 2 {
            self.out.reserve(n.max(extra + SLACK * 4));
        }
        self.op = self.out.as_mut_ptr().wrapping_add(n);
        self.set_limit();
    }
}

/// Copies `size_of::<T>()` bytes. As `MaybeUninit`, since a short match near
/// the end of the output is copied with bytes behind it that nobody wrote yet;
/// those are overwritten later, or never counted as output.
/// SAFETY: so many bytes are in bounds at `s` and at `d`.
#[inline(always)]
unsafe fn copy_as<T>(s: *const u8, d: *mut u8) {
    use std::mem::MaybeUninit;
    (d as *mut MaybeUninit<T>).write_unaligned((s as *const MaybeUninit<T>).read_unaligned());
}
/// SAFETY: 32 bytes in bounds at `s` and writable at `d`.
#[inline(always)]
unsafe fn copy32(s: *const u8, d: *mut u8) {
    // As a vector: a plain array copy also spills to the stack.
    #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
    copy_as::<std::arch::x86_64::__m256i>(s, d);
    #[cfg(not(all(target_arch = "x86_64", target_feature = "avx2")))]
    copy_as::<[u8; 32]>(s, d);
}

/// Matches that overlap or are longer than the inline copy.
/// SAFETY: `off` >= 1 bytes before `dst` are initialised, `len + 32` bytes
/// from `dst` are writable.
#[inline(always)]
unsafe fn copy(mut dst: *mut u8, off: usize, len: usize) {
    let end = dst.add(len);
    let mut s = dst.sub(off) as *const u8;
    macro_rules! by {
        ($n:expr) => {
            while dst < end {
                copy_as::<[u8; $n]>(s, dst);
                dst = dst.add($n);
                s = s.add($n);
            }
        };
    }
    if off >= 32 {
        while dst < end {
            copy32(s, dst);
            dst = dst.add(32);
            s = s.add(32);
        }
    } else if off >= 8 {
        by!(8)
    } else {
        let mut v = [0u8; 8];
        for (i, b) in v.iter_mut().enumerate() {
            *b = *s.add(i % off.max(1));
        }
        let step = [8, 8, 8, 6, 8, 5, 6, 7][off];
        while dst < end {
            (dst as *mut [u8; 8]).write_unaligned(v);
            dst = dst.add(step);
        }
    }
}

/// The turn of `block` by hand: rustc spills in it and splits dependency
/// chains badly. Leaves before a turn it cannot do (exit 0: exceptional entry,
/// end of a buffer), at a bad distance (1), or with a copy left to do (2).
#[cfg(all(target_arch = "x86_64", target_feature = "avx2", target_feature = "bmi2"))]
macro_rules! turns {
    ($p:ident, $bb:ident, $bits:ident, $op:ident, $lit:ident, $dist:ident, $ctx:ident, $off:ident, $len:ident, $exit:ident) => {
        std::arch::asm!(
            // Fill once, so that later turns can take the table index from
            // the buffer before their own fill.
            "shlx rcx, [{p}], {bits:r}",
            "or {bb}, rcx",
            "mov ecx, {bits:e}",
            "or {bits:e}, 56",
            "xor ecx, {bits:e}",
            "shr ecx, 3",
            "add {p}, rcx",
            ".p2align 5",
            "2:",
            "cmp {p}, [{ctx}]",
            "ja 6f",
            "cmp {op}, [{ctx} + 8]",
            "jae 6f",
            "mov {x:e}, {bb:e}",
            "shlx rcx, [{p}], {bits:r}",
            "and {x:e}, {lmask}",
            "or {bb}, rcx",
            "mov rax, [{lit} + {x}]",
            "mov ecx, {bits:e}",
            "or {bits:e}, 56",
            "xor ecx, {bits:e}",
            "shr ecx, 3",
            "add {p}, rcx",
            "test ax, ax",
            "js 6f",
            "shrx {b2}, {bb}, rax",
            "mov {x}, rax",
            "shr {x}, 52",
            "lea {y}, [{dist} + {x}]",
            "and {x:e}, {b2:e}",
            "mov {d}, [{y} + {x}]",
            "sub {bits:e}, eax",
            // Literals.
            "rorx rcx, rax, 36",
            "mov [{op}], cx",
            "movzx ecx, ah",
            "add {op}, rcx",
            // Length.
            "lea ecx, [rax + 3]",
            "bzhi {x}, {bb}, rcx",
            "rorx rcx, rax, 16",
            "shrx {x}, {x}, rcx",
            "rorx rcx, rax, 24",
            "and ecx, 511",
            "add {x}, rcx",
            // Distance.
            "test {d:x}, {d:x}",
            "js 5f",
            "lea ecx, [{d} + 3]",
            "bzhi {y}, {b2}, rcx",
            "rorx ecx, {d:e}, 8",
            "shrx {y}, {y}, rcx",
            "shrx {bb}, {b2}, {d}",
            "sub {bits:e}, {d:e}",
            "shr {d:e}, 16",
            "add {y}, {d}",
            "mov {d}, {op}",
            "sub {d}, {y}",
            "cmp {d}, [{ctx} + 16]",
            "jb 7f",
            "vmovdqu ymm0, [{d}]",
            "vmovdqu [{op}], ymm0",
            "cmp {x}, 32",
            "ja 3f",
            "cmp {y}, {x}",
            "jb 3f",
            "add {op}, {x}",
            "jmp 2b",
            // Long or overlapping.
            "3:",
            "cmp {y}, 32",
            "jb 8f",
            "mov ecx, 32",
            "4:",
            "vmovdqu ymm0, [{d} + rcx]",
            "vmovdqu [{op} + rcx], ymm0",
            "add ecx, 32",
            "cmp ecx, {x:e}",
            "jb 4b",
            "add {op}, {x}",
            "jmp 2b",
            // Long distance code: undo the first half of the turn.
            "5:",
            "add {bits:e}, eax",
            "movzx ecx, ah",
            "sub {op}, rcx",
            "6:",
            "xor eax, eax",
            "jmp 9f",
            "7:",
            "mov eax, 1",
            "jmp 9f",
            "8:",
            "mov eax, 2",
            "9:",
            p = inout(reg) $p, bb = inout(reg) $bb, bits = inout(reg) $bits => $bits,
            op = inout(reg) $op,
            lit = in(reg) $lit.as_ptr(), dist = in(reg) $dist.as_ptr(), ctx = in(reg) $ctx.as_ptr(),
            x = out(reg) $len, y = out(reg) $off, d = out(reg) _, b2 = out(reg) _,
            lmask = const ((1u32 << LT) - 1) << 3,
            out("rax") $exit, out("rcx") _, out("ymm0") _,
            options(nostack)
        )
    };
}

/// Decodes one block. `RUNS` is the variant for blocks that are mostly
/// literals, where predicting "another literal" beats the fixed-work turn.
#[inline(never)]
fn block<const RUNS: bool>(st: &mut St, lit: &[u64; LN], dist: &[u64; DN]) -> End {
    let (mut p, mut bb, mut bits, mut op) = (st.p, st.bb, st.bits, st.op);
    let mut lim = st.lim;
    let mut op_lim = st.op_lim;
    let mut start = st.out.as_ptr() as usize + st.base;
    macro_rules! save {
        () => {
            (st.p, st.bb, st.bits, st.op) = (p, bb, bits, op);
        };
    }
    macro_rules! fill {
        () => {
            bb |= u64::from_le((p as *const u64).read_unaligned()) << (bits & 63);
            p = p.add((!bits >> 3 & 7) as usize);
            bits |= 56;
        };
    }
    macro_rules! drop {
        ($e:expr) => {
            bb >>= $e & 63;
            bits = bits.wrapping_sub($e as u32);
        };
    }
    macro_rules! look {
        () => {
            *lit.as_ptr().byte_add(bb as usize & ((1 << LT) - 1) << 3)
        };
    }
    // SAFETY (whole loop): the check on top guarantees 8 readable bytes for
    // each fill, and SLACK writable bytes, more than one turn can use. In the
    // pad there are at most 30 real bytes. `near_end` lets `p` go on from 8
    // behind them, a turn adds at most 3 * 7, and the first fill of the
    // assembly, which comes before its own check, another 7: the last read
    // ends 44 behind them, below PAD. Root indices are masked below the array
    // sizes; subtable starts were bounds checked by `long_codes`. A match only
    // starts once `off` was checked.
    unsafe {
        loop {
            #[cfg(all(target_arch = "x86_64", target_feature = "avx2", target_feature = "bmi2"))]
            if !RUNS && (op as usize) < op_lim && if lim != 0 { p as usize <= lim + NEAR - 8 } else { st.hope } {
                let tail = lim == 0;
                let last = if tail { st.end as usize + 8 } else { lim + NEAR - 8 };
                let ctx = [last, op_lim, start];
                let before = (p, bb, bits, op);
                let (off, len, exit): (usize, usize, u32);
                turns!(p, bb, bits, op, lit, dist, ctx, off, len, exit);
                if tail {
                    save!();
                    if st.over() {
                        st.hope = false;
                        (p, bb, bits, op) = before;
                        continue;
                    }
                }
                if exit == 1 {
                    save!();
                    return End::Error;
                }
                if exit == 2 {
                    copy(op, off, len);
                    op = op.add(len);
                    continue;
                }
            }
            if p as usize > lim || op as usize >= op_lim {
                save!();
                if op as usize >= op_lim {
                    if st.full() {
                        return End::Full;
                    }
                    st.grow(0);
                }
                if p as usize > lim && st.near_end().is_none() {
                    return End::Error;
                }
                (p, op, lim, op_lim) = (st.p, st.op, st.lim, st.op_lim);
                start = st.out.as_ptr() as usize + st.base;
            }
            fill!();
            let mut e = look!();
            if RUNS {
                macro_rules! lits {
                    () => {
                        (op as *mut u16).write_unaligned(((e >> 36) as u16).to_le());
                        op = op.add((e >> 8 & 3) as usize);
                        drop!(e);
                    };
                }
                if e & (EXC | DMASK) == 0 {
                    lits!();
                    e = look!();
                    if e & (EXC | DMASK) == 0 {
                        lits!();
                        e = look!();
                        if e & (EXC | DMASK) == 0 {
                            lits!();
                            e = look!();
                            if e & (EXC | DMASK) == 0 {
                                lits!();
                                continue;
                            }
                        }
                    }
                }
                fill!();
            }
            if e & EXC != 0 {
                if e & KIND == SUB & KIND {
                    drop!(LT);
                    e = *lit.get_unchecked((e >> 24 & 0x3fff) as usize + low(bb >> 3, (e >> 16) as u32 & 15) as usize);
                    fill!();
                }
                if e & EXC != 0 {
                    // A literal may be fused in front.
                    (op as *mut u16).write_unaligned(((e >> 36) as u16).to_le());
                    op = op.add((e >> 8 & 3) as usize);
                    if e & KIND == EOB & KIND {
                        drop!(e);
                        save!();
                        return End::Block;
                    }
                    save!();
                    return End::Error;
                }
            }
            (op as *mut u16).write_unaligned(((e >> 36) as u16).to_le());
            let to = op.add((e >> 8 & 3) as usize);
            let len = (e >> 24 & 511) as usize + (low(bb, (e as u32 + 3) & 255) >> (e >> 16 & 63)) as usize;
            drop!(e);
            let m = (e >> 52) as usize;
            let mut d = *dist.as_ptr().byte_add(m).byte_add(bb as usize & m);
            if d & DEXC != 0 {
                if d & DBAD == DBAD {
                    op = to;
                    save!();
                    return End::Error;
                }
                drop!(DT);
                d = *dist.get_unchecked(DM + (d >> 16) as usize + low(bb >> 3, (d >> 8) as u32 & 15) as usize);
                fill!();
                if d & DEXC != 0 {
                    op = to;
                    save!();
                    return End::Error;
                }
            }
            let off = (d >> 16) as usize + (low(bb, (d as u32 + 3) & 255) >> (d >> 8 & 63)) as usize;
            drop!(d);
            if off > to as usize - start {
                op = to;
                save!();
                return End::Error;
            }
            op = to.add(len);
            if len > 32 || off < len {
                copy(to, off, len);
            } else {
                copy32(to.sub(off), to);
            }
        }
    }
}

impl Inflater {
    pub fn new() -> Self {
        Inflater {
            dynamic: Tables { lit: [0; LN], dist: [0; DN] },
            fixed: None,
            codes: Codes {
                count: [0; 16],
                offs: [0; 17],
                complete: false,
                max: 0,
                sym: [0; 304],
                rev: [0; 304],
                one: [0; 288],
                two: [0; 288],
            },
        }
    }

    /// Appends the decoded bytes to `out`, stopping once `max` bytes exist.
    /// Returns None on corrupt data; bytes decoded so far stay in `out`.
    pub fn zlib(&mut self, src: &[u8], out: &mut Vec<u8>, max: usize, sink: Option<&mut Sink>) -> Option<()> {
        let hdr = src.len() >= 2
            && src[0] & 15 == 8
            && (((src[0] as u32) << 8) | src[1] as u32) % 31 == 0;
        self.raw(if hdr { &src[2..] } else { src }, out, max, sink)
    }

    pub fn raw(&mut self, src: &[u8], out: &mut Vec<u8>, max: usize, sink: Option<&mut Sink>) -> Option<()> {
        if src.is_empty() {
            return None; // its pointer may dangle
        }
        let base = out.len();
        let guess = src.len().min(1 << 26) * 4 + SLACK * 2;
        out.reserve(if sink.is_some() { guess.min(WINDOW) } else { guess });
        let r = src.as_ptr_range();
        let mut st = St {
            p: r.start,
            // Never 0 for a real slice, so 0 can mean "in the pad".
            lim: (r.end as usize).saturating_sub(NEAR).max(1),
            end: r.end,
            bb: 0,
            bits: 3,
            op: out.as_mut_ptr().wrapping_add(base),
            op_lim: 0,
            base,
            max,
            out,
            sink,
            pad: &mut [0; PAD],
            good: base,
            hope: true,
        };
        st.set_limit();
        let mut r = self.run(&mut st);
        if st.lim == 0 && st.near_end().is_none() {
            r = None;
        }
        let n = st.len();
        // SAFETY: `run` initialised everything below `op`, within capacity.
        unsafe { st.out.set_len(n) };
        r
    }

    fn run(&mut self, st: &mut St) -> Option<()> {
        loop {
            st.refill()?;
            let last = st.take(1);
            let (mut runs, mut fixed) = (false, false);
            match st.take(2) {
                0 => {
                    st.stored()?;
                    if last == 1 || st.full() {
                        return Some(());
                    }
                    continue;
                }
                1 => {
                    // zlib's partial flush: an empty block, 7 zero bits.
                    if st.bb >> 3 & 127 == 0 {
                        st.take(7);
                        if last == 1 {
                            return Some(());
                        }
                        continue;
                    }
                    fixed = true;
                    if self.fixed.is_none() {
                        let mut l = [8u8; LENS];
                        l[144..256].fill(9);
                        l[256..280].fill(7);
                        l[288..].fill(5);
                        let u: [u16; 320] = std::array::from_fn(|i| i as u16);
                        let mut t = Box::new(Tables { lit: [0; LN], dist: [0; DN] });
                        let c = &mut self.codes;
                        c.count = [0, 0, 0, 0, 0, 0, 0, 24, 152, 112, 0, 0, 0, 0, 0, 0];
                        c.sort(&l, &u[..288], 0)?;
                        build_lit(c, &mut t.lit)?;
                        c.count = [0, 0, 0, 0, 0, 32, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
                        c.sort(&l, &u[288..], 288)?;
                        build_dist(c, &mut t.dist)?;
                        self.fixed = Some(t);
                    }
                }
                2 => {
                    runs = self.dynamic(st)?;
                }
                _ => return None,
            }
            let t = match &self.fixed {
                Some(t) if fixed => &**t,
                _ => &self.dynamic,
            };
            let r = if runs {
                block::<true>(st, &t.lit, &t.dist)
            } else {
                block::<false>(st, &t.lit, &t.dist)
            };
            match r {
                End::Block if last == 1 => return Some(()),
                End::Block => {}
                End::Full => return Some(()),
                End::Error => return None,
            }
        }
    }

    /// Reads a dynamic header and builds the tables; tells if literals dominate.
    #[inline(always)]
    fn dynamic(&mut self, st: &mut St) -> Option<bool> {
        let nl = st.take(5) as usize + 257;
        let nd = st.take(5) as usize + 1;
        let nc = st.take(4) as usize + 4;
        const ORD: [u8; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
        let mut cl = [0u8; 19];
        for (i, &o) in ORD[..nc].iter().enumerate() {
            if i == 12 {
                st.refill()?;
            }
            cl[o as usize] = st.take(3) as u8;
        }
        let mut pre = [PRE_BAD; 128 + 4];
        {
            let mut at = [0u8; 9];
            for &l in &cl {
                at[(l as usize & 7) + 1] += 1;
            }
            at[1] = 0;
            for l in 1..8 {
                at[l + 1] += at[l];
            }
            let (mut o, mut sorted) = (at, [0u8; 32]);
            for (s, &l) in cl.iter().enumerate() {
                if l != 0 {
                    let k = &mut o[l as usize & 7];
                    sorted[*k as usize & 31] = s as u8;
                    *k += 1;
                }
            }
            let (mut code, mut cur) = (0u32, 1usize);
            for l in 1..8u32 {
                double::<u64, 4>(&mut pre, cur);
                cur <<= 1;
                code <<= 1;
                for k in at[l as usize]..at[l as usize + 1] {
                    if code >> l != 0 {
                        return None;
                    }
                    let t = PRE_T[sorted[k as usize & 31] as usize % 19];
                    pre[(code.reverse_bits() >> (32 - l)) as usize] = t + (l | l << 8) as u64;
                    code += 1;
                }
            }
        }
        let n = nl + nd;
        let mut lens = [0u8; LENS];
        let mut used = [0u16; LENS];
        let mut count = [0u16; 16];
        let (mut i, mut k, mut prev, mut seen) = (0usize, 0usize, 0u64, 0u64);
        st.refill()?;
        if pre[(st.bb >> 3) as usize & 127] >> 28 & 15 != 0 {
            return None; // nothing to repeat yet
        }
        'all: loop {
            // 3 symbols of at most 14 bits each per fill.
            for _ in 0..3 {
                // SAFETY: the index is below 128; `i` was below 320 at the
                // check and a step adds at most 255, so 8 more elements fit,
                // and `k <= i`.
                unsafe {
                    let e = *pre.as_ptr().byte_add(st.bb as usize & 127 << 3);
                    let rep = (e >> 16 & 255) as usize + (low(st.bb, (e as u32 + 3) & 255) >> (e >> 8 & 63)) as usize;
                    st.bb >>= e & 63;
                    st.bits = st.bits.wrapping_sub(e as u32);
                    seen |= e;
                    prev = (e >> 24 & 15) | (prev & e >> 28 & 15);
                    // Zeros are there already; others repeat at most 6 times.
                    let w = (prev * 0x0101_0101_0101_0101) & *RUN.get_unchecked(rep & 7);
                    let idx: [u16; 8] = std::array::from_fn(|j| (i as u16).wrapping_add(j as u16));
                    (lens.as_mut_ptr().add(i) as *mut u64).write_unaligned(w.to_le());
                    (used.as_mut_ptr().add(k) as *mut [u16; 8]).write_unaligned(idx);
                    *count.get_unchecked_mut(prev as usize & 15) += rep as u16;
                    k += if prev != 0 { rep } else { 0 };
                    i += rep;
                }
                if i >= n {
                    break 'all;
                }
            }
            st.refill()?;
        }
        if i > n || nl > 288 || seen >> 32 != 0 {
            return None;
        }
        // Distances are few: count them and take them from the total.
        let mut split = k;
        let mut dcount = [0u16; 16];
        while split > 0 && used[split - 1] as usize >= nl {
            split -= 1;
            let l = lens[used[split] as usize % LENS] as usize & 15;
            dcount[l] += 1;
            count[l] -= 1;
        }
        let c = &mut self.codes;
        c.count = count;
        c.sort(&lens, &used[..split], 0)?;
        build_lit(c, &mut self.dynamic.lit)?;
        c.count = dcount;
        c.sort(&lens, &used[split..k], nl as u16)?;
        build_dist(c, &mut self.dynamic.dist)?;
        // The code lengths tell how likely a match is.
        let p: u32 = used[..split].iter().rev().take_while(|&&u| u > 256).map(|&u| 32768 >> lens[u as usize]).sum();
        Some(p < 32768 / 3)
    }
}

impl St<'_, '_> {
    /// None if the last block ended beyond the input.
    fn near_check(&mut self) -> Option<()> {
        if self.lim == 0 { self.near_end() } else { Some(()) }
    }

    fn stored(&mut self) -> Option<()> {
        self.take(self.bits.wrapping_sub(3) & 7);
        self.refill()?;
        let n = self.take(16) as usize;
        self.take(16);
        self.near_check()?;
        // Give unread whole bytes back.
        self.p = self.p.wrapping_sub(((self.bits & 63) - 3) as usize / 8);
        (self.bb, self.bits) = (0, 3);
        let left = (self.end as usize).saturating_sub(self.p as usize);
        let (want, n) = (n, n.min(left));
        if self.out.capacity() - self.len() < n + SLACK {
            self.grow(n);
        }
        // SAFETY: `n` bytes are left to read, and there is room for them.
        unsafe {
            std::ptr::copy_nonoverlapping(self.p, self.op, n);
            self.p = self.p.add(n);
            self.op = self.op.add(n);
        }
        // A cut-off block still delivers what is there.
        if n < want { None } else { Some(()) }
    }
}

#[cfg(test)]
mod hostile;

#[cfg(test)]
mod tests {
    use super::*;

    /// Pseudo page content; tools outside the crate compressed the same bytes.
    fn text(n: usize) -> Vec<u8> {
        let (mut x, mut o) = (1u64, Vec::new());
        while o.len() < n {
            x = (x * 1103515245 + 12345) & 0x7fff_ffff;
            let op = ["Td", "Tj", "0 g", "[(ab)-250(c)]TJ"][(x >> 26 & 3) as usize];
            o.extend_from_slice(format!("{}.{} {op}\n", x >> 16 & 511, x >> 8 & 7).as_bytes());
        }
        o.truncate(n);
        o
    }

    /// Made by zlib: (length of the text, stream).
    const STREAMS: [(usize, &str); 6] = [
        // dynamic
        (700, "78da6d523b6e053108ecf7145bbe57c4e26bec2ba4de2e4a91e4499172ff03048cb7d9756504cc308c119552f7e3b521d502fbf1b771d322112058e191612cb6c3febba9a7464d1a392c52a4e8d1c7e3ebfbf9460a8f9fe7e7f1beb180375eb30a54f496c5d60b0d2eb11ef42fd7009ef2809ab8aa2b421aae7858536f1463a38e0523909e64622d2b2ce4ac31910d7222aaafe8af9dab22b0a36f7b699be6f8b09a5c9aa4e206d242548d3e37116b220370ef235e2dda26984ca74c620f8657b54e016edfc222b4b3d1c2f4b1ac4bc09400734b96d5ef89a5718c38a168321d430887ae888e29546c9e13b951968ad17f650881366b709211591c5dfcf3ea3278b00d9dbde580aee7dda1fd03223a94cb"),
        // fixed
        (90, "7801333135d133530849e1323432d3335008c9e232b630d53301310c0dccf58cc122c6867ae60a060ae95ca64021b09c898511501b48c8c8d410c88ad6484cd2d4353235d048d68c0df1e232363100004e1312d3"),
        // stored
        (60, "7801013c00c3ff3435342e362054640a3132362e3020546a0a3338352e3420546a0a3130372e3320546a0a3333312e37203020670a3530372e3420546a0a3438322e367ad10c53"),
        // huffman only
        (300, "780105c1b10d85300c05c0de53bc3229b06cc7fe092b50bb8b28804848ec3fc0bff370fe2117a9fd58901fb511ecc88f543a37e447ad2977085e0ae9ecc88f7c18ff2078c942f98759aebb6e16529e7ae641cd851db35c77dd2ca43cf5cc83428c03b35c77dd2ca43cf5cc8374ec6c10bce47d67472e6a43d8908b6c380b66b9eeba594879ea9907f9500ecc72dd75b390f2d4330fd216dc901f29077291eeca8a5ce43b1b7291f7c1815cd4dc582078a97561472ed2e08e5cd4953b042fa93456cc72dd75b390f2d4f30fb5f74036"),
        // sync flush
        (160, "78da323135d133530849e1323432d3335008c9e232b630d53301310c0dccf58cc122c6867ae60a060ae95ca64021b09c898511501b48c8c8d410c88ad6484cd2d435323500000000ffffd348d68c0df1e2323631002a4417353530d233c51035b4b0d433029b65626e09323e05e80603a01090610400a2842221"),
        // partial flush
        (160, "78da323135d133530849e1323432d3335008c9e232b630d53301310c0dccf58cc122c6867ae60a060ae95ca64021b09c898511501b48c8c8d410c88ad6484cd2d43532350008308d64cdd8102f2e631303a04274515303233d530c51430b4b3d23b05926e69620e353806e30000a01194600a2842221"),
    ];

    fn streams() -> impl Iterator<Item = (Vec<u8>, Vec<u8>)> {
        STREAMS.iter().map(|(n, h)| {
            let b = (0..h.len() / 2).map(|i| u8::from_str_radix(&h[2 * i..2 * i + 2], 16).unwrap());
            (text(*n), b.collect())
        })
    }

    #[test]
    fn whole_streams() {
        let mut z = Inflater::new();
        for (want, s) in streams() {
            let mut out = b"kept".to_vec();
            assert_eq!(z.zlib(&s, &mut out, usize::MAX, None), Some(()));
            assert_eq!((&out[..4], &out[4..]), (&b"kept"[..], &want[..]));
            for max in [0, 1, 50] {
                let mut out = Vec::new();
                assert_eq!(z.zlib(&s, &mut out, max, None), Some(()));
                assert!(out.len() >= max && want.starts_with(&out));
            }
        }
    }

    #[test]
    fn truncated_streams_keep_a_prefix() {
        let mut z = Inflater::new();
        for (want, s) in streams() {
            let mut last = 0;
            // The last 4 bytes are a checksum we do not read.
            for n in 2..s.len() - 4 {
                let mut out = Vec::new();
                assert_eq!(z.zlib(&s[..n], &mut out, usize::MAX, None), None);
                assert!(want.starts_with(&out), "cut at {n}");
                assert!(out.len() + 300 > last);
                last = out.len();
            }
            assert!(last + 300 > want.len());
        }
    }

    #[test]
    fn corrupt_streams_do_not_panic() {
        let mut z = Inflater::new();
        for (_, s) in streams() {
            for bit in 0..s.len() * 8 {
                let mut s = s.clone();
                s[bit / 8] ^= 1 << (bit % 8);
                z.zlib(&s, &mut Vec::new(), 1 << 20, None);
            }
        }
        for s in [&b""[..], b"x", b"\x78\x9c", b"\x07", &[0xff; 40], &[0; 40]] {
            assert_eq!(z.zlib(s, &mut Vec::new(), usize::MAX, None), None);
        }
    }

    #[test]
    fn long_overlapping_matches() {
        // Fixed block: literal 'a', then 258 bytes at distance 1, thrice; end.
        let (mut bits, mut n, mut s) = (0u64, 0, Vec::new());
        let mut put = |v: u64, k: u32| {
            bits |= v << n;
            n += k;
            while n >= 8 {
                s.push(bits as u8);
                bits >>= 8;
                n -= 8;
            }
        };
        put(0b011, 3);
        put(((0x30 + b'a' as u64) as u8).reverse_bits() as u64, 8);
        for _ in 0..3 {
            put(0xc5u8.reverse_bits() as u64, 8); // symbol 285
            put(0, 5);
        }
        put(0, 7 + 7);
        let mut out = Vec::new();
        assert_eq!(Inflater::new().raw(&s, &mut out, usize::MAX, None), Some(()));
        assert_eq!(out, vec![b'a'; 1 + 3 * 258]);
    }
}
