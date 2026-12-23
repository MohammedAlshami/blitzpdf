//! Zero-copy object access. A PDF object is never turned into a tree: it stays
//! a byte slice, and lookups walk the bytes on demand.
//!
//! The walk looks at 32 bytes at a time: a kernel marks the bytes of interest
//! in a bit mask, and tokens end at its lowest set bit instead of in a loop
//! whose exit the CPU cannot predict.

const WS: u8 = 1;
const DELIM: u8 = 2;
static CLASS: [u8; 256] = {
    let mut t = [0; 256];
    let (w, d) = (b"\0\t\n\x0c\r ", b"()<>[]{}/%");
    let mut i = 0;
    while i < w.len() {
        t[w[i] as usize] = WS;
        i += 1;
    }
    i = 0;
    while i < d.len() {
        t[d[i] as usize] = DELIM;
        i += 1;
    }
    t
};

#[inline(always)]
pub fn is_ws(b: u8) -> bool {
    b <= 32 && 0x1_0000_3601u64 >> b & 1 == 1
}
#[inline(always)]
pub fn is_reg(b: u8) -> bool {
    CLASS[b as usize] == 0
}

/// A set of ASCII bytes as two nibble tables: bit h of `lo[l]` <=> 0xhl.
struct Set {
    lo: [u8; 16],
    #[cfg(target_feature = "avx2")]
    hi: [u8; 16],
}
const fn set(s: &[u8]) -> Set {
    let (mut lo, mut hi) = ([0; 16], [0; 16]);
    let mut i = 0;
    while i < s.len() {
        lo[(s[i] & 15) as usize] |= 1 << (s[i] >> 4);
        i += 1;
    }
    i = 0;
    while i < 8 {
        hi[i] = 1 << i;
        i += 1;
    }
    let _ = hi;
    Set {
        lo,
        #[cfg(target_feature = "avx2")]
        hi,
    }
}
/// Everything that ends a name, number or keyword.
static STOP: Set = set(b"\0\t\n\x0c\r ()<>[]{}/%");
/// What matters between brackets.
static NEST: Set = set(b"[]<>(%");
static STRING: Set = set(b"()\\");

/// Bit k: `w[k]` is in the set.
#[inline(always)]
fn mask(w: &[u8; 32], s: &Set) -> u32 {
    #[cfg(target_feature = "avx2")]
    // SAFETY: the three loads read exactly the arrays they are given.
    unsafe {
        use std::arch::x86_64::*;
        let t = |t: &[u8; 16]| _mm256_broadcastsi128_si256(_mm_loadu_si128(t.as_ptr() as *const __m128i));
        let v = _mm256_loadu_si256(w.as_ptr() as *const __m256i);
        // Bytes above 127 select zero in the first shuffle, so never match.
        let l = _mm256_shuffle_epi8(t(&s.lo), v);
        let h = _mm256_and_si256(_mm256_srli_epi16(v, 4), _mm256_set1_epi8(15));
        let h = _mm256_shuffle_epi8(t(&s.hi), h);
        let miss = _mm256_cmpeq_epi8(_mm256_and_si256(l, h), _mm256_setzero_si256());
        !(_mm256_movemask_epi8(miss) as u32)
    }
    #[cfg(not(target_feature = "avx2"))]
    w.iter().enumerate().fold(0, |m, (k, &c)| {
        m | ((c < 128 && s.lo[c as usize & 15] >> (c >> 4) & 1 == 1) as u32) << k
    })
}

/// The mask of the bytes from `i` on, and how many of them it covers (32
/// except at the end of `b`). Bits past those are clear.
#[inline(always)]
fn window(b: &[u8], i: usize, s: &Set) -> (u32, usize) {
    if let Some(w) = b.get(i..).and_then(|b| b.first_chunk()) {
        return (mask(w, s), 32);
    }
    window_end(b, i, s)
}
#[inline(never)]
fn window_end(b: &[u8], i: usize, s: &Set) -> (u32, usize) {
    let left = b.len().saturating_sub(i);
    if left == 0 {
        return (0, 0);
    }
    if let Some(w) = b.last_chunk() {
        return (mask(w, s) >> (32 - left), left);
    }
    let mut w = [b'0'; 32]; // in no set
    w[..left].copy_from_slice(&b[i..]);
    (mask(&w, s), left)
}

/// End of the run of regular characters that starts at `i`.
#[inline(always)]
pub fn token_end(b: &[u8], mut i: usize) -> usize {
    loop {
        let (m, n) = window(b, i, &STOP);
        if m != 0 {
            return i + m.trailing_zeros() as usize;
        }
        i += n;
        if n < 32 {
            return i;
        }
    }
}

#[inline(always)]
pub fn ws(b: &[u8], i: usize) -> usize {
    // Mostly there is no white space, or just one.
    match b.get(i) {
        Some(&c) if c > 32 && c != b'%' => i,
        None => i,
        _ => match b.get(i + 1) {
            Some(&c) if c > 32 && c != b'%' && is_ws(b[i]) => i + 1,
            _ => ws_run(b, i),
        },
    }
}
#[inline(never)]
fn ws_run(b: &[u8], mut i: usize) -> usize {
    while i < b.len() {
        if is_ws(b[i]) {
            i += 1;
        } else if b[i] == b'%' {
            while i < b.len() && b[i] != 10 && b[i] != 13 {
                i += 1;
            }
        } else {
            break;
        }
    }
    i
}

/// Up to 8 digits at the start of `w`: (value, how many).
#[inline(always)]
fn digits8(w: [u8; 8]) -> (u64, usize) {
    const F: u64 = 0xf0f0_f0f0_f0f0_f0f0;
    let w = u64::from_le_bytes(w);
    // Zero bytes are digits; exact up to and including the first other byte.
    let nd = (w & F | (w.wrapping_add(0x0606_0606_0606_0606) & F) >> 4) ^ 0x3333_3333_3333_3333;
    let n = (nd.trailing_zeros() >> 3) as usize;
    if n == 0 {
        return (0, 0);
    }
    let v = w << (64 - 8 * n) & 0x0f0f_0f0f_0f0f_0f0f;
    let v = v.wrapping_mul(10).wrapping_add(v >> 8) & 0x00ff_00ff_00ff_00ff;
    let v = v.wrapping_mul(100).wrapping_add(v >> 16) & 0x0000_ffff_0000_ffff;
    let v = v.wrapping_mul(10000).wrapping_add(v >> 32) & 0xffff_ffff;
    (v, n)
}

#[inline(always)]
pub fn uint(b: &[u8], mut i: usize) -> Option<(usize, usize)> {
    let (s, mut v) = (i, 0usize);
    if let Some(w) = b.get(i..).and_then(|b| b.first_chunk()) {
        let (x, n) = digits8(*w);
        (v, i) = (x as usize, i + n);
        if n < 8 {
            return (n > 0).then_some((v, i));
        }
    }
    while i < b.len() && b[i].is_ascii_digit() {
        v = v.wrapping_mul(10).wrapping_add((b[i] - b'0') as usize);
        i += 1;
    }
    (i > s).then_some((v, i))
}

/// Plain decimal number at `i`: (value, end). None if it is anything unusual,
/// too long to be exact, or ends in a character `num` would have to look at.
#[inline(always)]
pub fn decimal(b: &[u8], mut i: usize) -> Option<(f32, usize)> {
    let neg = *b.get(i)? == b'-';
    i += neg as usize;
    let (mut v, mut n, mut dot) = (0u32, 0, usize::MAX);
    loop {
        let c = b.get(i).map_or(b' ', |&c| c);
        let d = c.wrapping_sub(b'0');
        if d < 10 {
            v = v.wrapping_mul(10).wrapping_add(d as u32);
            n += 1;
        } else if c == b'.' && dot == usize::MAX {
            dot = n;
        } else if matches!(c, b'.' | b'+' | b'-') || n == 0 || n > 9 || v >= 1 << 24 {
            return None;
        } else {
            break;
        }
        i += 1;
    }
    // Both operands are exact, so the one rounding gives what `parse` gives.
    const P: [f32; 10] = [1.0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9];
    let mut r = v as f32;
    if dot < n {
        r /= P[n - dot];
    }
    Some((if neg { -r } else { r }, i))
}

pub fn num(b: &[u8]) -> Option<f32> {
    let i = ws(b, 0);
    if let Some((v, _)) = decimal(b, i) {
        return Some(v);
    }
    let mut e = i;
    while e < b.len() && matches!(b[e], b'0'..=b'9' | b'.' | b'+' | b'-') {
        e += 1;
    }
    std::str::from_utf8(&b[i..e]).ok()?.parse().ok()
}

/// `N G R` at `i` gives (object number, index after `R`).
#[inline(always)]
pub fn reference(b: &[u8], i: usize) -> Option<(u32, usize)> {
    if !b.get(i)?.is_ascii_digit() {
        return None;
    }
    if let Some(w) = b.get(i..).and_then(|b| b.first_chunk::<13>()) {
        let (v, n) = digits8(*w.first_chunk().unwrap());
        if n < 8 {
            if w[n..n + 4] == *b" 0 R" && !is_reg(w[n + 4]) {
                return Some((v as u32, i + n + 4));
            }
            // A number followed by something else than another number.
            if w[n] != b'%' && (CLASS[w[n] as usize] != WS || w[n + 1] > b'9') {
                return None;
            }
        }
    }
    reference_any(b, i)
}
#[inline(never)]
fn reference_any(b: &[u8], i: usize) -> Option<(u32, usize)> {
    let (n, i) = uint(b, i)?;
    let j = ws(b, i);
    let (_, k) = uint(b, j)?;
    let m = ws(b, k);
    (j > i && m > k && b.get(m) == Some(&b'R') && b.get(m + 1).map_or(true, |&c| !is_reg(c)))
        .then_some((n as u32, m + 1))
}

/// Index just past the literal string starting at `i`.
pub fn skip_string(b: &[u8], mut i: usize) -> usize {
    let mut d = 0;
    'next: loop {
        let (mut m, n) = window(b, i, &STRING);
        while m != 0 {
            let k = m.trailing_zeros() as usize;
            m &= m - 1;
            match b[i + k] {
                b'(' => d += 1,
                b')' => {
                    d -= 1;
                    if d == 0 {
                        return i + k + 1;
                    }
                }
                _ if k == 31 => {
                    i += 33;
                    continue 'next;
                }
                _ => m &= !(2 << k),
            }
        }
        if n < 32 {
            return b.len();
        }
        i += 32;
    }
}

/// Index just past the value starting at `i`. Never recurses, so deeply nested
/// hostile input cannot overflow the stack.
#[inline(always)]
pub fn skip(b: &[u8], i: usize) -> usize {
    let i = ws(b, i);
    match b.get(i) {
        None => b.len(),
        Some(b'/') => token_end(b, i + 1),
        Some(c) if c.is_ascii_digit() => match reference(b, i) {
            Some((_, e)) => e,
            None => token_end(b, i),
        },
        Some(&c) if is_reg(c) => token_end(b, i),
        Some(_) => skip_nested(b, i),
    }
}
fn skip_nested(b: &[u8], mut i: usize) -> usize {
    match b[i] {
        b'(' => return skip_string(b, i),
        b'[' => {}
        b'<' if b.get(i + 1) == Some(&b'<') => {}
        b'<' => return find(b, b">", i).map_or(b.len(), |e| e + 1),
        b'>' if b.get(i + 1) == Some(&b'>') => return i + 2,
        _ => return i + 1,
    }
    let mut depth = 0usize;
    'next: loop {
        let (mut m, n) = window(b, i, &NEST);
        while m != 0 {
            let k = m.trailing_zeros() as usize;
            m &= m - 1;
            let at = i + k;
            let c = b[at];
            let twin = b.get(at + 1) == Some(&c);
            i = match c {
                b'[' => {
                    depth += 1;
                    continue;
                }
                b']' => {
                    depth -= 1;
                    if depth == 0 {
                        return at + 1;
                    }
                    continue;
                }
                b'<' | b'>' if twin => {
                    if c == b'<' {
                        depth += 1;
                    } else {
                        depth -= 1;
                        if depth == 0 {
                            return at + 2;
                        }
                    }
                    if k < 31 {
                        m &= m - 1; // the twin
                        continue;
                    }
                    at + 2
                }
                b'>' => continue,
                b'<' => find(b, b">", at).map_or(b.len(), |e| e + 1),
                b'(' => skip_string(b, at),
                _ => ws_run(b, at),
            };
            continue 'next;
        }
        if n < 32 {
            return b.len();
        }
        i += 32;
    }
}

/// Iterates `(key, value bytes)` over a dictionary slice starting at `<<`.
pub struct DictIter<'a> {
    b: &'a [u8],
    i: usize,
}
#[inline]
pub fn dict(b: &[u8]) -> DictIter<'_> {
    let i = ws(b, 0);
    let ok = b[i.min(b.len())..].starts_with(b"<<");
    DictIter { b, i: if ok { i + 2 } else { b.len() } }
}
impl<'a> Iterator for DictIter<'a> {
    type Item = (&'a [u8], &'a [u8]);
    #[inline(always)]
    fn next(&mut self) -> Option<Self::Item> {
        let b = self.b;
        let i = ws(b, self.i);
        if b.get(i) != Some(&b'/') {
            (self.b, self.i) = (&b[..i], i); // stays at its end, for `at`
            return None;
        }
        let e = token_end(b, i + 1);
        let v = ws(b, e);
        self.i = skip(b, v);
        Some((&b[i + 1..e], &b[v.min(self.i)..self.i]))
    }
}
impl DictIter<'_> {
    /// How far the walk has come.
    pub fn at(&self) -> usize {
        self.i
    }
}
pub fn get<'a>(d: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    look_up(d, key).0
}
/// `get`, and how many bytes it walked over.
#[inline]
pub fn look_up<'a>(d: &'a [u8], key: &[u8]) -> (Option<&'a [u8]>, usize) {
    let mut it = dict(d);
    let v = it.find(|(k, _)| *k == key).map(|(_, v)| v);
    (v, it.i)
}

/// Iterates value slices of an array starting at `[`.
pub struct ArrIter<'a> {
    b: &'a [u8],
    i: usize,
}
pub fn array(b: &[u8]) -> ArrIter<'_> {
    let i = ws(b, 0);
    ArrIter { b, i: if b.get(i) == Some(&b'[') { i + 1 } else { b.len() } }
}
impl<'a> Iterator for ArrIter<'a> {
    type Item = &'a [u8];
    fn next(&mut self) -> Option<&'a [u8]> {
        let i = ws(self.b, self.i);
        if i >= self.b.len() || self.b[i] == b']' {
            self.i = self.b.len();
            return None;
        }
        self.i = skip(self.b, i).max(i + 1);
        Some(&self.b[i..self.i])
    }
}

/// A name with its `#xx` escapes resolved.
pub fn plain_name(n: &[u8]) -> Vec<u8> {
    let (mut out, mut i) = (Vec::with_capacity(n.len()), 0);
    while i < n.len() {
        let hex = |k: usize| n.get(k).and_then(|&c| (c as char).to_digit(16));
        match (n[i], hex(i + 1), hex(i + 2)) {
            (b'#', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}
/// Are these two spellings of one name?
#[inline]
pub fn same_name(a: &[u8], b: &[u8]) -> bool {
    a == b || (a.contains(&b'#') || b.contains(&b'#')) && plain_name(a) == plain_name(b)
}

/// Name without its slash.
pub fn name(b: &[u8]) -> Option<&[u8]> {
    let i = ws(b, 0);
    (b.get(i) == Some(&b'/')).then(|| &b[i + 1..token_end(b, i + 1)])
}

/// First `n` in `h` at or after `from`: compares the first and the last byte
/// of `n` at 32 places at once.
pub fn find(h: &[u8], n: &[u8], from: usize) -> Option<usize> {
    let mut i = from;
    #[cfg(target_feature = "avx2")]
    let z = n.len() - 1;
    #[cfg(target_feature = "avx2")]
    while i + z + 32 <= h.len() {
        use std::arch::x86_64::*;
        // SAFETY: both loads end at most at i + z + 32 <= h.len().
        let mut m = unsafe {
            let p = h.as_ptr().add(i);
            let eq = |p: *const u8, c: u8| {
                _mm256_cmpeq_epi8(_mm256_loadu_si256(p as *const __m256i), _mm256_set1_epi8(c as i8))
            };
            _mm256_movemask_epi8(_mm256_and_si256(eq(p, n[0]), eq(p.add(z), n[z]))) as u32
        };
        while m != 0 {
            let p = i + m.trailing_zeros() as usize;
            if h[p..].starts_with(n) {
                return Some(p);
            }
            m &= m - 1;
        }
        i += 32;
    }
    while let Some(p) = h.get(i..)?.iter().position(|&c| c == n[0]) {
        if h[i + p..].starts_with(n) {
            return Some(i + p);
        }
        i += p + 1;
    }
    None
}
pub fn rfind(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).rposition(|w| w == n)
}

/// Decodes the hex digits of `<...>` (or a bare run) into `out`.
pub fn hex(b: &[u8], out: &mut Vec<u8>) {
    let (mut hi, mut half) = (0u8, false);
    for &c in b {
        let v = match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            b'A'..=b'F' => c - b'A' + 10,
            b'>' => break,
            _ => continue,
        };
        if half {
            out.push(hi << 4 | v);
        } else {
            hi = v;
        }
        half = !half;
    }
    if half {
        out.push(hi << 4);
    }
}

/// Unescapes the literal string starting at `(`; returns the index past it.
pub fn unescape(b: &[u8], mut i: usize, out: &mut Vec<u8>) -> usize {
    i += 1;
    let mut d = 1;
    while i < b.len() {
        let c = b[i];
        i += 1;
        match c {
            b'(' => d += 1,
            b')' => {
                d -= 1;
                if d == 0 {
                    return i;
                }
            }
            b'\\' => {
                let (v, n) = escape(b, i);
                i = n;
                if let Some(v) = v {
                    out.push(v);
                }
                continue;
            }
            _ => {}
        }
        out.push(c);
    }
    i
}

/// Decodes one escape; `i` is just past the backslash.
#[inline]
pub fn escape(b: &[u8], i: usize) -> (Option<u8>, usize) {
    let Some(&c) = b.get(i) else { return (None, i) };
    let v = match c {
        b'n' => 10,
        b'r' => 13,
        b't' => 9,
        b'b' => 8,
        b'f' => 12,
        10 => return (None, i + 1),
        13 => return (None, i + 1 + (b.get(i + 1) == Some(&10)) as usize),
        b'0'..=b'7' => {
            let (mut v, mut j) = (0u32, i);
            while j < i + 3 && j < b.len() && (b'0'..=b'7').contains(&b[j]) {
                v = v * 8 + (b[j] - b'0') as u32;
                j += 1;
            }
            return (Some(v as u8), j);
        }
        c => c,
    };
    (Some(v), i + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `skip` spelled out byte by byte: the definition the fast one must match.
    fn skip_plain(b: &[u8], i: usize) -> usize {
        let mut i = ws_run(b, i);
        let mut depth = 0usize;
        while i < b.len() {
            let pair = b.get(i + 1) == Some(&b[i]);
            match b[i] {
                b'[' => (depth, i) = (depth + 1, i + 1),
                b']' => (depth, i) = (depth.saturating_sub(1), i + 1),
                b'<' if pair => (depth, i) = (depth + 1, i + 2),
                b'>' if pair => (depth, i) = (depth.saturating_sub(1), i + 2),
                b'<' => i += b[i..].iter().take_while(|&&c| c != b'>').count() + 1,
                b'(' => i = string_plain(b, i),
                c if is_reg(c) || c == b'/' => match reference_any(b, i) {
                    Some((_, e)) => i = e,
                    None => i += 1 + b[i + 1..].iter().take_while(|&&c| is_reg(c)).count(),
                },
                _ => i += 1,
            }
            if depth == 0 {
                return i.min(b.len());
            }
            i = ws_run(b, i);
        }
        b.len()
    }
    fn string_plain(b: &[u8], mut i: usize) -> usize {
        let mut d = 0;
        while i < b.len() {
            match b[i] {
                b'\\' => i += 1,
                b'(' => d += 1,
                b')' if d == 1 => return i + 1,
                b')' => d -= 1,
                _ => {}
            }
            i += 1;
        }
        b.len()
    }

    #[test]
    fn walks_like_the_plain_version() {
        const T: [&[u8]; 30] = [
            b"[", b"]", b"<<", b">>", b"<", b">", b"(", b")", b"\\", b"%", b"\n", b" ", b"  ", b"/Name",
            b"/LongerNameThatRunsOnPastAWholeWindow", b"12", b"1234567890123", b"0", b" 0 R", b" 0 R ",
            b"7 0 R/", b"R", b"-3.5", b"true", b"\r\n", b"{", b"\0", b"\xff\x80", b"/", b" 1\t65535 R",
        ];
        let mut s = 5u64;
        let mut rng = move |n: usize| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 11) as usize % n
        };
        for k in 0..300_000 {
            let mut b = if k % 2 == 0 { b"<<".to_vec() } else { Vec::new() };
            (0..rng(40)).for_each(|_| b.extend_from_slice(T[rng(30)]));
            for i in [0, rng(b.len() + 1)] {
                let t = format!("{:?}", String::from_utf8_lossy(&b[i..]));
                assert_eq!(skip(&b, i), skip_plain(&b, i), "skip {i} {t}");
                assert_eq!(skip_string(&b, i), string_plain(&b, i), "string {i} {t}");
                assert_eq!(reference(&b, i), reference_any(&b, i), "reference {i} {t}");
                assert_eq!(ws(&b, i), ws_run(&b, i), "ws {i} {t}");
                let n = b[i..].iter().take_while(|&&c| is_reg(c)).count();
                assert_eq!(token_end(&b, i), i + n, "token {i} {t}");
                for n in [&b">"[..], b"0 R", b"/Name"] {
                    let p = b[i..].windows(n.len()).position(|w| w == n);
                    assert_eq!(find(&b, n, i), p.map(|p| p + i), "find {i} {t}");
                }
            }
        }
    }

    #[test]
    fn numbers_equal_parse() {
        for t in ["0", "-0", "7", "+7", "-.5", "5.", ".", "", "-", "--5", "1.2.3", "5-3", "277.8", "16777215",
            "16777217", "123456789012", "0.333333", "1000.0001", "99999.99", "00012.50", "1e5", "0.0000000001"] {
            let run = t.bytes().take_while(|c| !c.is_ascii_alphabetic()).count();
            for tail in ["", " ", "]", "/X"] {
                let b = format!(" {t}{tail}");
                let want = t[..run].parse::<f32>().ok();
                assert_eq!(num(b.as_bytes()).map(f32::to_bits), want.map(f32::to_bits), "{b}");
            }
            let n = t.bytes().take_while(u8::is_ascii_digit).count();
            let want = t[..n].parse::<usize>().ok().map(|v| (v, n));
            assert_eq!(uint(t.as_bytes(), 0), want);
            assert_eq!(uint(format!("{t}         ").as_bytes(), 0), want);
        }
    }
}
