//! The few vector kernels, each next to a plain fallback with equal results.
//! All pointers handed in must have 32 bytes in bounds on the side accessed,
//! and one more: `hits` looks at the byte before, `skim` at the one behind.
use crate::lex;

const INV10: [f32; 20] = [
    1.0, 1e-1, 1e-2, 1e-3, 1e-4, 1e-5, 1e-6, 1e-7, 1e-8, 1e-9, 1e-10, 1e-11, 1e-12, 1e-13, 1e-14,
    1e-15, 1e-16, 1e-17, 1e-18, 1e-19,
];

/// Front padding the content buffer needs so that backward loads stay inside.
pub const FRONT: usize = 32;

/// Which of the 32 bytes at `p` may start something that affects text: an
/// opener `( [ < % ' "`, or the first letter of a text/state operator that
/// follows white space or a delimiter other than `/`.
#[cfg(target_feature = "avx2")]
#[inline(always)]
pub unsafe fn hits(p: *const u8) -> u32 {
    use std::arch::x86_64::*;
    macro_rules! t {
        ($($v:expr),*) => { _mm256_broadcastsi128_si256(_mm_setr_epi8($($v),*)) };
    }
    // One bit per (high nibble, kind): 1 = "%'(   2 = <   4 = B D E
    // 8 = Q T   16 = c   32 = q   64 = [
    let alo = t!(0, 32 + 8, 4 + 1, 16, 8 + 4, 4 + 1, 0, 1, 1, 0, 0, 64, 2, 0, 0, 0);
    let ahi = t!(0, 0, 1, 2, 4, 8 + 64, 16, 32, 0, 0, 0, 0, 0, 0, 0, 0);
    // Previous byte ends a token: 1 = NUL TAB LF FF CR   2 = space % ( )
    // 4 = < >   8 = [ ] { }
    let plo = t!(1 + 2, 0, 0, 0, 0, 2, 0, 0, 2, 1 + 2, 1, 8, 1 + 4, 1 + 8, 4, 0);
    let phi = t!(1, 0, 2, 4, 0, 8, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0);
    let n = _mm256_set1_epi8(15);
    let class = |lo, hi, v| {
        let l = _mm256_shuffle_epi8(lo, _mm256_and_si256(v, n));
        let h = _mm256_shuffle_epi8(hi, _mm256_and_si256(_mm256_srli_epi16(v, 4), n));
        _mm256_and_si256(l, h)
    };
    let a = class(alo, ahi, _mm256_loadu_si256(p as *const __m256i));
    let q = class(plo, phi, _mm256_loadu_si256(p.sub(1) as *const __m256i));
    let z = _mm256_setzero_si256();
    let no_break = _mm256_cmpeq_epi8(q, z);
    // Openers always count, letters only after a break.
    let keep = _mm256_andnot_si256(_mm256_and_si256(no_break, _mm256_set1_epi8(0x3c)), a);
    !(_mm256_movemask_epi8(_mm256_cmpeq_epi8(keep, z)) as u32)
}
#[cfg(not(target_feature = "avx2"))]
#[inline(always)]
pub unsafe fn hits(p: *const u8) -> u32 {
    hits_scalar(p)
}
#[allow(dead_code)]
unsafe fn hits_scalar(p: *const u8) -> u32 {
    (0..32).fold(0, |m, i| {
        let (q, c) = (*p.add(i).sub(1), *p.add(i));
        let open = matches!(c, b'(' | b'[' | b'<' | b'%' | b'\'' | b'"');
        let op = matches!(c, b'B' | b'D' | b'E' | b'Q' | b'T' | b'c' | b'q');
        m | ((open || op && !lex::is_reg(q) && q != b'/') as u32) << i
    })
}

/// Outside text objects only the graphics state matters. Splits 32 bytes into
/// (stop, save, restore, concat) masks: `q`, `Q` and `cm` operators, and
/// everything else that could lead to text or needs care.
#[inline(always)]
pub unsafe fn skim(p: *const u8) -> (u32, u32, u32, u32) {
    let h = hits(p);
    #[cfg(target_feature = "avx2")]
    let (q, r, c) = {
        use std::arch::x86_64::*;
        let v = _mm256_loadu_si256(p as *const __m256i);
        let n = _mm256_loadu_si256(p.add(1) as *const __m256i);
        let eq = |v, c: u8| _mm256_movemask_epi8(_mm256_cmpeq_epi8(v, _mm256_set1_epi8(c as i8))) as u32;
        let (q, r, c) = (eq(v, b'q') & h, eq(v, b'Q') & h, eq(v, b'c') & h);
        (q, r, (c, c & eq(n, b'm')))
    };
    #[cfg(not(target_feature = "avx2"))]
    let (q, r, c) = {
        let eq = |d: usize, c: u8| (0..32).fold(0u32, |m, i| m | ((*p.add(i + d) == c) as u32) << i);
        let c = eq(0, b'c') & h;
        (eq(0, b'q') & h, eq(0, b'Q') & h, (c, c & eq(1, b'm')))
    };
    (h & !(q | r | c.0), q, r, c.1)
}

/// Set of ASCII codes as a nibble-indexed bitmap: bit h of `t[l]` <=> 0xhl.
pub fn class_table(f: impl Fn(u8) -> bool) -> [u8; 16] {
    let mut t = [0; 16];
    for c in (0..128u8).filter(|&c| f(c)) {
        t[c as usize & 15] |= 1 << (c >> 4);
    }
    t
}

/// Copies 32 bytes from `src` to `dst`; returns (how many leading bytes are in
/// the class, how many of those are spaces).
#[inline(always)]
pub unsafe fn copy_class(src: *const u8, dst: *mut u8, table: &[u8; 16]) -> (usize, i32) {
    #[cfg(target_feature = "avx2")]
    {
        use std::arch::x86_64::*;
        let v = _mm256_loadu_si256(src as *const __m256i);
        _mm256_storeu_si256(dst as *mut __m256i, v);
        let t = _mm256_broadcastsi128_si256(_mm_loadu_si128(table.as_ptr() as *const __m128i));
        let bits = _mm256_broadcastsi128_si256(_mm_setr_epi8(
            1, 2, 4, 8, 16, 32, 64, -128, 0, 0, 0, 0, 0, 0, 0, 0,
        ));
        let n = _mm256_set1_epi8(15);
        let l = _mm256_shuffle_epi8(t, _mm256_and_si256(v, n));
        let h = _mm256_shuffle_epi8(bits, _mm256_and_si256(_mm256_srli_epi16(v, 4), n));
        let bad = _mm256_cmpeq_epi8(_mm256_and_si256(l, h), _mm256_setzero_si256());
        let k = (_mm256_movemask_epi8(bad) as u32).trailing_zeros();
        let sp = _mm256_movemask_epi8(_mm256_cmpeq_epi8(v, _mm256_set1_epi8(32))) as u32;
        (k as usize, (sp as u64 & ((1u64 << k) - 1)).count_ones() as i32)
    }
    #[cfg(not(target_feature = "avx2"))]
    {
        let mut sp = 0;
        for i in 0..32 {
            let c = *src.add(i);
            if c > 127 || table[c as usize & 15] >> (c >> 4) & 1 == 0 {
                return (i, sp);
            }
            *dst.add(i) = c;
            sp += (c == 32) as i32;
        }
        (32, sp)
    }
}

/// Decodes 32 hex digits: (the 16 bytes, how many characters in front are
/// digits). Bytes past those are junk.
#[inline(always)]
pub unsafe fn hex32(p: *const u8) -> ([u8; 16], usize) {
    #[cfg(target_feature = "avx2")]
    {
        use std::arch::x86_64::*;
        let v = _mm256_loadu_si256(p as *const __m256i);
        let at_most = |v, n| _mm256_cmpeq_epi8(_mm256_min_epu8(v, _mm256_set1_epi8(n)), v);
        let digit = at_most(_mm256_sub_epi8(v, _mm256_set1_epi8(b'0' as i8)), 9);
        let lower = _mm256_or_si256(v, _mm256_set1_epi8(32));
        let alpha = at_most(_mm256_sub_epi8(lower, _mm256_set1_epi8(b'a' as i8)), 5);
        let n = !(_mm256_movemask_epi8(_mm256_or_si256(digit, alpha)) as u32);
        let low = _mm256_and_si256(v, _mm256_set1_epi8(15));
        let x = _mm256_add_epi8(low, _mm256_and_si256(alpha, _mm256_set1_epi8(9)));
        let x = _mm256_maddubs_epi16(x, _mm256_set1_epi16(0x0110));
        let x = _mm256_permute4x64_epi64(_mm256_packus_epi16(x, x), 0b1000);
        let mut r = [0; 16];
        _mm_storeu_si128(r.as_mut_ptr() as *mut __m128i, _mm256_castsi256_si128(x));
        (r, n.trailing_zeros() as usize)
    }
    #[cfg(not(target_feature = "avx2"))]
    hex32_scalar(p)
}
#[allow(dead_code)]
unsafe fn hex32_scalar(p: *const u8) -> ([u8; 16], usize) {
    let mut r = [0; 16];
    for i in 0..32 {
        let Some(d) = (*p.add(i) as char).to_digit(16) else { return (r, i) };
        r[i / 2] |= (d as u8) << (4 * (1 - i % 2));
    }
    (r, 32)
}

/// How many of the 32 bytes at `p` come before the first of `( ) \\`.
#[inline(always)]
pub unsafe fn literal(p: *const u8) -> usize {
    #[cfg(target_feature = "avx2")]
    {
        use std::arch::x86_64::*;
        let v = _mm256_loadu_si256(p as *const __m256i);
        let paren = _mm256_cmpeq_epi8(_mm256_or_si256(v, _mm256_set1_epi8(1)), _mm256_set1_epi8(b')' as i8));
        let back = _mm256_cmpeq_epi8(v, _mm256_set1_epi8(b'\\' as i8));
        (_mm256_movemask_epi8(_mm256_or_si256(paren, back)) as u32).trailing_zeros() as usize
    }
    #[cfg(not(target_feature = "avx2"))]
    (0..32).position(|i| matches!(*p.add(i), b'(' | b')' | b'\\')).unwrap_or(32)
}

/// Reads the number that ends just before `*i` (white space allowed) and moves
/// `*i` to its first byte. `*i >= FRONT` and `b[..FRONT]` must be spaces.
#[inline(always)]
pub fn num_back(b: &[u8], i: &mut usize) -> f32 {
    let mut p = *i;
    while p > FRONT && b[p - 1] <= 32 {
        p -= 1;
    }
    #[cfg(target_feature = "avx2")]
    if p >= FRONT && p <= b.len() {
        use std::arch::x86_64::*;
        // Row k: drop byte k (the dot) and close the gap; row 16: keep all.
        static SHUF: [[u8; 16]; 17] = {
            let mut t = [[0; 16]; 17];
            let mut k = 0;
            while k < 17 {
                let mut j = 0;
                while j < 16 {
                    t[k][j] = if k < 16 && j <= k { (j as u8).wrapping_sub(1) } else { j as u8 };
                    j += 1;
                }
                k += 1;
            }
            t
        };
        static KEEP: [u8; 32] = {
            let mut t = [0; 32];
            let mut k = 16;
            while k < 32 {
                t[k] = 255;
                k += 1;
            }
            t
        };
        static SCALE: [f32; 17] = {
            let mut t = [1.0; 17];
            let mut k = 0;
            while k < 16 {
                t[k] = INV10[15 - k];
                k += 1;
            }
            t
        };
        // SAFETY: p - 16 >= 0 and p <= len; KEEP is read at 0..=16 plus 16.
        unsafe {
            let v = _mm_loadu_si128(b.as_ptr().add(p - 16) as *const __m128i);
            let d = _mm_sub_epi8(v, _mm_set1_epi8(b'0' as i8));
            let dig = _mm_cmpeq_epi8(_mm_min_epu8(d, _mm_set1_epi8(9)), d);
            let dot = _mm_cmpeq_epi8(v, _mm_set1_epi8(b'.' as i8));
            let ok = _mm_movemask_epi8(_mm_or_si128(dig, dot)) as u32;
            let len = (!(ok << 16)).leading_zeros() as usize; // <= 16
            let dots = (_mm_movemask_epi8(dot) as u32) >> (16 - len) << (16 - len);
            if len < 16 && dots & dots.wrapping_sub(1) == 0 {
                let k = (dots | 1 << 16).trailing_zeros() as usize;
                let keep = _mm_loadu_si128(KEEP.as_ptr().add(len) as *const __m128i);
                let d = _mm_and_si128(d, keep);
                let d = _mm_shuffle_epi8(d, _mm_loadu_si128(SHUF[k].as_ptr() as *const __m128i));
                let d = _mm_maddubs_epi16(d, _mm_set1_epi16(0x010a));
                let d = _mm_madd_epi16(d, _mm_set1_epi32(0x0001_0064));
                let d = _mm_madd_epi16(_mm_packus_epi32(d, d), _mm_set1_epi32(0x0001_2710));
                let x = _mm_cvtsi128_si64(d) as u64;
                let v = (x & 0xffff_ffff) * 100_000_000 + (x >> 32);
                let r = v as i64 as f32 * SCALE[k];
                let q = p - len;
                let c = b[q - 1];
                *i = q - (c == b'-' || c == b'+') as usize;
                return f32::from_bits(r.to_bits() ^ ((c == b'-') as u32) << 31);
            }
        }
    }
    *i = p;
    num_back_scalar(b, i)
}

fn num_back_scalar(b: &[u8], i: &mut usize) -> f32 {
    let mut p = *i;
    let (mut v, mut mult, mut digits, mut frac) = (0u64, 1u64, 0usize, 0usize);
    while p > 0 {
        let d = b[p - 1].wrapping_sub(b'0');
        if d < 10 {
            v = v.wrapping_add((d as u64).wrapping_mul(mult));
            mult = mult.wrapping_mul(10);
            digits += 1;
        } else if b[p - 1] == b'.' {
            frac = digits;
        } else {
            break;
        }
        p -= 1;
    }
    let mut r = v as f32 * INV10[frac.min(19)];
    if p > 0 && matches!(b[p - 1], b'-' | b'+') {
        if b[p - 1] == b'-' {
            r = -r;
        }
        p -= 1;
    }
    *i = p;
    if digits > 18 {
        // More than `v` holds: some producers write 20 and more.
        return long_number(b, p);
    }
    r
}

/// The number at `i`, which has more digits than fit into 64 bits.
#[cold]
#[inline(never)]
fn long_number(b: &[u8], i: usize) -> f32 {
    let mut dot = false;
    let body = i + matches!(b[i], b'-' | b'+') as usize;
    let n = b[body..].iter().take_while(|&&c| c.is_ascii_digit() || c == b'.' && !std::mem::replace(&mut dot, true)).count();
    let r = std::str::from_utf8(&b[body..body + n]).ok().and_then(|s| s.parse().ok()).unwrap_or(0.0);
    if b[i] == b'-' { -r } else { r }
}

/// Reads a number starting at `*i`. Up to 7 digits without a dot (nearly every
/// kern) take a loop-free path. Needs 16 readable bytes at `*i`.
#[inline(always)]
pub fn num_fwd(b: &[u8], i: &mut usize) -> f32 {
    let neg = b[*i] == b'-';
    let p = *i + (neg || b[*i] == b'+') as usize;
    let w = u64::from_le_bytes(b[p..p + 8].try_into().unwrap());
    const F: u64 = 0xf0f0_f0f0_f0f0_f0f0;
    let nd = ((w & F) | (w.wrapping_add(0x0606_0606_0606_0606) & F) >> 4) ^ 0x3333_3333_3333_3333;
    let len = (nd.trailing_zeros() >> 3) as usize;
    if nd != 0 && len > 0 && b[p + len] != b'.' {
        let v = (w << (64 - 8 * len)) & 0x0f0f_0f0f_0f0f_0f0f;
        let v = v.wrapping_mul(10).wrapping_add(v >> 8) & 0x00ff_00ff_00ff_00ff;
        let v = v.wrapping_mul(100).wrapping_add(v >> 16) & 0x0000_ffff_0000_ffff;
        let v = v.wrapping_mul(10000).wrapping_add(v >> 32) as u32;
        *i = p + len;
        return f32::from_bits((v as i32 as f32).to_bits() ^ (neg as u32) << 31);
    }
    let (first, start) = (*i, p);
    let (mut p, mut v, mut frac, mut dot) = (p, 0u64, 0usize, false);
    loop {
        let d = b[p].wrapping_sub(b'0');
        if d < 10 {
            v = v.wrapping_mul(10).wrapping_add(d as u64);
            frac += dot as usize;
        } else if b[p] == b'.' && !dot {
            dot = true;
        } else {
            break;
        }
        p += 1;
    }
    *i = p.max(*i + 1);
    if p - start > 19 {
        return long_number(b, first);
    }
    let r = v as f32 * INV10[frac.min(19)];
    if neg { -r } else { r }
}

/// Sum of `w[c]` over the first `n` bytes at `p`; `w[0]` must be 0. Works in
/// fixed steps of 8 so the length causes no unpredictable branches.
#[inline(always)]
pub unsafe fn width_sum(p: *const u8, n: usize, w: &[i16; 256]) -> i32 {
    let (mut s, mut k) = (0, 0);
    while k < n {
        let mut x = u64::from_le((p.add(k) as *const u64).read_unaligned());
        if n - k < 8 {
            x &= (1 << (8 * (n - k))) - 1;
        }
        for _ in 0..8 {
            s += w[(x & 255) as usize] as i32;
            x >>= 8;
        }
        k += 8;
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rng(s: &mut u64) -> u64 {
        *s ^= *s << 13;
        *s ^= *s >> 7;
        *s ^= *s << 17;
        *s
    }

    #[test]
    fn hits_match_scalar() {
        let mut s = 7;
        for _ in 0..20000 {
            let b: Vec<u8> = (0..40).map(|_| (rng(&mut s) >> 20) as u8).collect();
            unsafe {
                let p = b.as_ptr().add(1);
                assert_eq!(hits(p), hits_scalar(p), "{b:?}");
            }
        }
    }

    #[test]
    fn long_numbers() {
        for t in ["558.31159999999999854", "-311.89999999999997726", "172.91329999999999245", "0.00000000000000000000005", "-99999999999999999999999", "7.00000000000000000000001"] {
            let want: f32 = t.parse().unwrap();
            let b = [&[b' '; FRONT][..], t.as_bytes(), &[b' '; 64]].concat();
            let (mut i, mut j) = (FRONT, FRONT + t.len());
            for got in [num_fwd(&b, &mut i), num_back(&b, &mut j)] {
                assert!((got - want).abs() <= want.abs() * 1e-6, "{t}: {got}");
            }
            assert_eq!((i, j), (FRONT + t.len(), FRONT), "{t}");
        }
    }

    #[test]
    fn hex_digits() {
        let mut s = 5;
        for k in 0..100000 {
            let at = k % 33;
            let b: Vec<u8> = (0..32)
                .map(|i| {
                    let r = rng(&mut s) >> 20;
                    if i < at { b"0123456789abcdefABCDEF"[r as usize % 22] } else { r as u8 }
                })
                .collect();
            unsafe {
                let (a, b) = (hex32(b.as_ptr()), hex32_scalar(b.as_ptr()));
                assert!(a.1 == b.1 && a.1 >= at && a.0[..a.1 / 2] == b.0[..a.1 / 2]);
            }
        }
    }

    #[test]
    fn numbers() {
        let mut s = 99;
        for k in 0..200000 {
            let v = (rng(&mut s) % 10u64.pow(1 + k % 8)) as f64 / 10f64.powi((k / 8 % 6) as i32);
            let v = if k % 3 == 0 { -v } else { v };
            for t in [format!("{v}"), format!("{v:.3}"), format!("{}", v as i64)] {
                let want: f32 = t.parse().unwrap();
                let near = |g: f32| (g - want).abs() <= want.abs() * 3e-7;
                let mut b = vec![b' '; FRONT];
                b.extend_from_slice(b"7 ");
                b.extend_from_slice(t.as_bytes());
                let at = b.len();
                b.extend_from_slice(b"\n(                               ");
                let mut i = at + 1;
                let g = num_back(&b, &mut i);
                assert!(near(g) && i == FRONT + 2, "back {t} {g} {i}");
                assert_eq!(num_back(&b, &mut i), 7.0);
                let mut i = FRONT + 2;
                let g = num_fwd(&b, &mut i);
                assert!(near(g) && i == at, "fwd {t} {g} {i}");
            }
        }
    }
}
