//! Standard security handler, revisions 2-6, for files any viewer opens
//! without asking (the user password is empty). Our own MD5, SHA-2, RC4 and AES.

use crate::lex;

/// floor(2^32 * |sin(i + 1)|)
static K: [u32; 64] = [
    0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501,
    0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821,
    0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8,
    0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed, 0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a,
    0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70,
    0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665,
    0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
    0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb, 0xeb86d391,
];

/// The last one or two blocks of a hashed message: what is left of it, a one
/// bit, zeros, and the length at the very end. Returns how much is in use.
fn tail<const B: usize>(msg: &[u8], len: [u8; 8]) -> ([u8; 256], usize) {
    let rest = &msg[msg.len() / B * B..];
    let mut t = [0; 256];
    t[..rest.len()].copy_from_slice(rest);
    t[rest.len()] = 0x80;
    let n = if rest.len() + 1 + B / 8 <= B { B } else { 2 * B };
    t[n - 8..n].copy_from_slice(&len);
    (t, n)
}

pub fn md5(msg: &[u8]) -> [u8; 16] {
    const S: [[u32; 4]; 4] = [[7, 12, 17, 22], [5, 9, 14, 20], [4, 11, 16, 23], [6, 10, 15, 21]];
    let mut st = [0x67452301u32, 0xefcdab89, 0x98badcfe, 0x10325476];
    let (end, n) = tail::<64>(msg, (msg.len() as u64 * 8).to_le_bytes());
    for blk in msg.chunks_exact(64).chain(end[..n].chunks_exact(64)) {
        let [mut a, mut b, mut c, mut d] = st;
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let w = u32::from_le_bytes(blk[g * 4..g * 4 + 4].try_into().unwrap());
            let t = a.wrapping_add(f).wrapping_add(K[i]).wrapping_add(w);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(t.rotate_left(S[i / 16][i % 4]));
        }
        for (s, v) in st.iter_mut().zip([a, b, c, d]) {
            *s = s.wrapping_add(v);
        }
    }
    let mut o = [0; 16];
    for (i, s) in st.iter().enumerate() {
        o[i * 4..i * 4 + 4].copy_from_slice(&s.to_le_bytes());
    }
    o
}

/// Fractional parts of the cube roots of the first 80 primes. SHA-256 uses the
/// upper halves of the first 64.
static K2: [u64; 80] = [
    0x428a2f98d728ae22, 0x7137449123ef65cd, 0xb5c0fbcfec4d3b2f, 0xe9b5dba58189dbbc,
    0x3956c25bf348b538, 0x59f111f1b605d019, 0x923f82a4af194f9b, 0xab1c5ed5da6d8118,
    0xd807aa98a3030242, 0x12835b0145706fbe, 0x243185be4ee4b28c, 0x550c7dc3d5ffb4e2,
    0x72be5d74f27b896f, 0x80deb1fe3b1696b1, 0x9bdc06a725c71235, 0xc19bf174cf692694,
    0xe49b69c19ef14ad2, 0xefbe4786384f25e3, 0x0fc19dc68b8cd5b5, 0x240ca1cc77ac9c65,
    0x2de92c6f592b0275, 0x4a7484aa6ea6e483, 0x5cb0a9dcbd41fbd4, 0x76f988da831153b5,
    0x983e5152ee66dfab, 0xa831c66d2db43210, 0xb00327c898fb213f, 0xbf597fc7beef0ee4,
    0xc6e00bf33da88fc2, 0xd5a79147930aa725, 0x06ca6351e003826f, 0x142929670a0e6e70,
    0x27b70a8546d22ffc, 0x2e1b21385c26c926, 0x4d2c6dfc5ac42aed, 0x53380d139d95b3df,
    0x650a73548baf63de, 0x766a0abb3c77b2a8, 0x81c2c92e47edaee6, 0x92722c851482353b,
    0xa2bfe8a14cf10364, 0xa81a664bbc423001, 0xc24b8b70d0f89791, 0xc76c51a30654be30,
    0xd192e819d6ef5218, 0xd69906245565a910, 0xf40e35855771202a, 0x106aa07032bbd1b8,
    0x19a4c116b8d2d0c8, 0x1e376c085141ab53, 0x2748774cdf8eeb99, 0x34b0bcb5e19b48a8,
    0x391c0cb3c5c95a63, 0x4ed8aa4ae3418acb, 0x5b9cca4f7763e373, 0x682e6ff3d6b2b8a3,
    0x748f82ee5defb2fc, 0x78a5636f43172f60, 0x84c87814a1f0ab72, 0x8cc702081a6439ec,
    0x90befffa23631e28, 0xa4506cebde82bde9, 0xbef9a3f7b2c67915, 0xc67178f2e372532b,
    0xca273eceea26619c, 0xd186b8c721c0c207, 0xeada7dd6cde0eb1e, 0xf57d4f7fee6ed178,
    0x06f067aa72176fba, 0x0a637dc5a2c898a6, 0x113f9804bef90dae, 0x1b710b35131c471b,
    0x28db77f523047d84, 0x32caab7b40c72493, 0x3c9ebe0a15c9bebc, 0x431d67c49c100d4c,
    0x4cc5d4becb3e42b6, 0x597f299cfc657e2a, 0x5fcb6fab3ad6faec, 0x6c44198c4a475817,
];
/// The same of the square roots of primes 1-8 and 9-16.
static H512: [u64; 8] = [
    0x6a09e667f3bcc908, 0xbb67ae8584caa73b, 0x3c6ef372fe94f82b, 0xa54ff53a5f1d36f1,
    0x510e527fade682d1, 0x9b05688c2b3e6c1f, 0x1f83d9abfb41bd6b, 0x5be0cd19137e2179,
];
static H384: [u64; 8] = [
    0xcbbb9d5dc1059ed8, 0x629a292a367cd507, 0x9159015a3070dd17, 0x152fecd8f70e5939,
    0x67332667ffc00b31, 0x8eb44a8768581511, 0xdb0c2e0d64f98fa7, 0x47b5481dbefa4fa4,
];

macro_rules! sha2 {
    ($name:ident, $w:ty, $block:literal, $rounds:literal, $k:expr, $a:expr, $b:expr, $c:expr, $d:expr) => {
        /// Hashes `msg`; the result is at the front, zeros behind it.
        fn $name(msg: &[u8], mut h: [$w; 8]) -> [u8; 64] {
            const N: usize = size_of::<$w>();
            let (end, n) = tail::<$block>(msg, (msg.len() as u64 * 8).to_be_bytes());
            let big = |x: $w, r: [u32; 3]| x.rotate_right(r[0]) ^ x.rotate_right(r[1]) ^ x.rotate_right(r[2]);
            let small = |x: $w, r: [u32; 3]| x.rotate_right(r[0]) ^ x.rotate_right(r[1]) ^ (x >> r[2]);
            for blk in msg.chunks_exact($block).chain(end[..n].chunks_exact($block)) {
                // The whole schedule first: both loops then fit in registers.
                let mut w = [0; $rounds];
                for (w, b) in w.iter_mut().zip(blk.chunks_exact(N)) {
                    *w = <$w>::from_be_bytes(b.try_into().unwrap());
                }
                for i in 16..$rounds {
                    w[i] = w[i - 16]
                        .wrapping_add(small(w[i - 15], $c))
                        .wrapping_add(w[i - 7])
                        .wrapping_add(small(w[i - 2], $d));
                }
                for (i, w) in w.iter_mut().enumerate() {
                    *w = w.wrapping_add($k(i));
                }
                let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut x] = h;
                let mut bc = b ^ c; // is a ^ b of the round before
                // The variables stay put and the names go round.
                macro_rules! round {
                    ($p:ident $q:ident $r:ident $s:ident $t:ident $u:ident $v:ident $z:ident $i:expr) => {
                        $z = $z
                            .wrapping_add($i)
                            .wrapping_add(($t & $u).wrapping_add(!$t & $v))
                            .wrapping_add(big($t, $b));
                        $s = $s.wrapping_add($z);
                        let ab = $p ^ $q;
                        $z = $z.wrapping_add(big($p, $a)).wrapping_add($q ^ (bc & ab));
                        bc = ab;
                    };
                }
                for w in w.chunks_exact(8) {
                    let w: &[$w; 8] = w.try_into().unwrap();
                    round!(a b c d e f g x w[0]);
                    round!(x a b c d e f g w[1]);
                    round!(g x a b c d e f w[2]);
                    round!(f g x a b c d e w[3]);
                    round!(e f g x a b c d w[4]);
                    round!(d e f g x a b c w[5]);
                    round!(c d e f g x a b w[6]);
                    round!(b c d e f g x a w[7]);
                }
                let s = [a, b, c, d, e, f, g, x];
                for (h, s) in h.iter_mut().zip(s) {
                    *h = h.wrapping_add(s);
                }
            }
            let mut o = [0; 64];
            for (o, h) in o.chunks_exact_mut(N).zip(h) {
                o.copy_from_slice(&h.to_be_bytes());
            }
            o
        }
    };
}
sha2!(sha2_32, u32, 64, 64, |i: usize| (K2[i] >> 32) as u32, [2, 13, 22], [6, 11, 25], [7, 18, 3], [17, 19, 10]);
sha2!(sha2_64, u64, 128, 80, |i: usize| K2[i], [28, 34, 39], [14, 18, 41], [1, 8, 7], [19, 61, 6]);

fn sha256(msg: &[u8]) -> [u8; 64] {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("sha") && std::arch::is_x86_feature_detected!("sse4.1") {
        // SAFETY: the CPU has the instructions.
        return unsafe { ni::sha256(msg) };
    }
    sha256_plain(msg)
}
fn sha256_plain(msg: &[u8]) -> [u8; 64] {
    sha2_32(msg, H512.map(|h| (h >> 32) as u32))
}
fn sha384(msg: &[u8]) -> [u8; 64] {
    let mut h = sha2_64(msg, H384);
    h[48..].fill(0);
    h
}
fn sha512(msg: &[u8]) -> [u8; 64] {
    sha2_64(msg, H512)
}

/// En- and decryption are the same. Each table entry is fetched before the two
/// stores of the previous step, and the rare case that one of them changed it
/// is a branch: otherwise every step would wait for the stores of the last.
/// The entries are 32 bits wide since merging bytes into registers is slow.
pub fn rc4(key: &[u8], data: &mut [u8]) {
    static START: [u32; 256] = {
        let mut t = [0; 256];
        let mut i = 0;
        while i < 256 {
            t[i] = i as u32;
            i += 1;
        }
        t
    };
    let mut s = START;
    let (mut j, mut k, mut x) = (0u32, 0, 0);
    for i in 0..256 {
        j = (j + x + key[k] as u32) & 255;
        k = if k + 1 == key.len() { 0 } else { k + 1 };
        let n = (i + 1) & 255;
        let (next, y) = (s[n], s[j as usize]);
        let next = if n as u32 == j { x } else { next };
        s[i] = y;
        s[j as usize] = x;
        x = next;
    }
    let (mut i, mut j, mut x) = (1u32, 0u32, s[1]);
    let mut step = || {
        j = (j + x) & 255;
        let n = (i + 1) & 255;
        let (next, y) = (s[n as usize], s[j as usize]);
        let next = if n == j { x } else { next };
        s[i as usize] = y;
        s[j as usize] = x;
        let r = s[((x + y) & 255) as usize];
        (i, x) = (n, next);
        r
    };
    let mut words = data.chunks_exact_mut(8);
    for w in &mut words {
        let mut v = 0u64;
        for n in 0..8 {
            v |= (step() as u64) << (8 * n);
        }
        let x = u64::from_le_bytes((&*w).try_into().unwrap()) ^ v;
        w.copy_from_slice(&x.to_le_bytes());
    }
    for b in words.into_remainder() {
        *b ^= step() as u8;
    }
}

const fn xtime(a: u8) -> u8 {
    (a << 1) ^ if a & 0x80 != 0 { 0x1b } else { 0 }
}
const fn sboxes() -> ([u8; 256], [u8; 256]) {
    let (mut s, mut inv) = ([0u8; 256], [0u8; 256]);
    let (mut p, mut q) = (1u8, 1u8);
    loop {
        p ^= xtime(p);
        q ^= q << 1;
        q ^= q << 2;
        q ^= q << 4;
        if q & 0x80 != 0 {
            q ^= 9;
        }
        s[p as usize] = q ^ q.rotate_left(1) ^ q.rotate_left(2) ^ q.rotate_left(3) ^ q.rotate_left(4) ^ 0x63;
        if p == 1 {
            break;
        }
    }
    s[0] = 0x63;
    let mut i = 0;
    while i < 256 {
        inv[s[i] as usize] = i as u8;
        i += 1;
    }
    (s, inv)
}
static SBOX: [u8; 256] = sboxes().0;
static INV: [u8; 256] = sboxes().1;
/// A column with one byte that went through the S-box, mixed; the other three
/// rows are rotations of it.
static ENC: [u32; 256] = {
    let (s, mut t) = (sboxes().0, [0; 256]);
    let mut i = 0;
    while i < 256 {
        let (a, b) = (s[i], xtime(s[i]));
        t[i] = u32::from_le_bytes([b, a, a, a ^ b]);
        i += 1;
    }
    t
};
static DEC: [u32; 256] = {
    let (s, mut t) = (sboxes().1, [0; 256]);
    let mut i = 0;
    while i < 256 {
        let a = s[i];
        let (b, c, d) = (xtime(a), xtime(xtime(a)), xtime(xtime(xtime(a))));
        t[i] = u32::from_le_bytes([b ^ c ^ d, a ^ d, a ^ c ^ d, a ^ b ^ d]);
        i += 1;
    }
    t
};

type Block = [u8; 16];

/// Round keys of AES-128 or AES-256 for one direction. Those for decryption
/// are in the form of FIPS-197 5.3.5, which is also what `aesdec` expects.
struct Aes {
    rk: [Block; 15],
    rounds: usize,
}

fn columns(b: &Block) -> [u32; 4] {
    std::array::from_fn(|i| u32::from_le_bytes(b[4 * i..4 * i + 4].try_into().unwrap()))
}

impl Aes {
    fn encryptor(key: &[u8]) -> Aes {
        let nk = key.len() / 4;
        assert!(key.len() == 16 || key.len() == 32);
        let mut w = [[0u8; 4]; 60];
        for (w, k) in w.iter_mut().zip(key.chunks_exact(4)) {
            w.copy_from_slice(k);
        }
        let mut rc = 1;
        for i in nk..4 * (nk + 7) {
            let mut t = w[i - 1];
            if i % nk == 0 {
                t = [t[1], t[2], t[3], t[0]].map(|b| SBOX[b as usize]);
                t[0] ^= rc;
                rc = xtime(rc);
            } else if nk == 8 && i % 8 == 4 {
                t = t.map(|b| SBOX[b as usize]);
            }
            for k in 0..4 {
                w[i][k] = w[i - nk][k] ^ t[k];
            }
        }
        Aes { rk: std::array::from_fn(|r| std::array::from_fn(|k| w[4 * r + k / 4][k % 4])), rounds: nk + 6 }
    }

    fn decryptor(key: &[u8]) -> Aes {
        let mut a = Aes::encryptor(key);
        a.rk[..=a.rounds].reverse();
        for k in &mut a.rk[1..a.rounds] {
            for c in k.chunks_exact_mut(4) {
                let m = (0..4).fold(0, |m, i| m ^ DEC[SBOX[c[i] as usize] as usize].rotate_left(8 * i as u32));
                c.copy_from_slice(&m.to_le_bytes());
            }
        }
        a
    }

    /// One block in plain code. `DIR` is 1 to encrypt and 3 to decrypt: from
    /// how many columns on the byte of each further row comes.
    #[inline(always)]
    fn block<const DIR: usize>(&self, b: &Block, mix: &[u32; 256], sub: &[u8; 256]) -> Block {
        let mut s = columns(b);
        let mut k = columns(&self.rk[0]);
        for r in 1..=self.rounds {
            let x: [u32; 4] = std::array::from_fn(|i| s[i] ^ k[i]);
            let from = |i: usize, row: usize| (x[(i + DIR * row) & 3] >> (8 * row) & 255) as usize;
            s = if r < self.rounds {
                std::array::from_fn(|i| {
                    mix[from(i, 0)]
                        ^ mix[from(i, 1)].rotate_left(8)
                        ^ mix[from(i, 2)].rotate_left(16)
                        ^ mix[from(i, 3)].rotate_left(24)
                })
            } else {
                std::array::from_fn(|i| u32::from_le_bytes(std::array::from_fn(|row| sub[from(i, row)])))
            };
            k = columns(&self.rk[r]);
        }
        std::array::from_fn(|i| (s[i / 4] ^ k[i / 4]).to_le_bytes()[i % 4])
    }

    /// CBC over whole blocks; `dst` is as long as `src`.
    fn cbc_decrypt(&self, iv: &Block, src: &[u8], dst: &mut [u8]) {
        assert!(src.len() == dst.len() && src.len() % 16 == 0);
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("aes") {
            // SAFETY: the CPU has the instructions, and the lengths fit.
            return unsafe { ni::cbc_decrypt(self, iv, src, dst) };
        }
        self.cbc_decrypt_plain(iv, src, dst)
    }
    fn cbc_decrypt_plain(&self, iv: &Block, src: &[u8], dst: &mut [u8]) {
        let mut prev = iv;
        for (s, d) in src.chunks_exact(16).zip(dst.chunks_exact_mut(16)) {
            let s: &Block = s.try_into().unwrap();
            let p = self.block::<3>(s, &DEC, &INV);
            d.copy_from_slice(&(u128::from_ne_bytes(p) ^ u128::from_ne_bytes(*prev)).to_ne_bytes());
            prev = s;
        }
    }

    /// CBC over whole blocks, in place.
    fn cbc_encrypt(&self, iv: &Block, data: &mut [u8]) {
        assert!(data.len() % 16 == 0);
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("aes") {
            // SAFETY: the CPU has the instructions, and the length fits.
            return unsafe { ni::cbc_encrypt(self, iv, data) };
        }
        self.cbc_encrypt_plain(iv, data)
    }
    fn cbc_encrypt_plain(&self, iv: &Block, data: &mut [u8]) {
        let mut prev = *iv;
        for d in data.chunks_exact_mut(16) {
            let x = u128::from_ne_bytes((&*d).try_into().unwrap()) ^ u128::from_ne_bytes(prev);
            prev = self.block::<1>(&x.to_ne_bytes(), &ENC, &SBOX);
            d.copy_from_slice(&prev);
        }
    }
}

/// The same with the instructions made for it.
#[cfg(target_arch = "x86_64")]
mod ni {
    use super::{tail, Aes, Block, H512, K2};
    use std::arch::x86_64::*;

    #[inline(always)]
    unsafe fn load(p: *const u8) -> __m128i {
        // SAFETY: the caller vouches for 16 readable bytes.
        unsafe { _mm_loadu_si128(p as *const __m128i) }
    }

    /// # Safety
    /// Needs the `sha` and `sse4.1` features.
    #[target_feature(enable = "sha,sse4.1")]
    pub unsafe fn sha256(msg: &[u8]) -> [u8; 64] {
        let word = |v: u64| (v >> 32) as i32;
        // The state is kept as A B E F and C D G H, first letter on top.
        let of = |i: [usize; 4]| _mm_set_epi32(word(H512[i[0]]), word(H512[i[1]]), word(H512[i[2]]), word(H512[i[3]]));
        let (mut s0, mut s1) = (of([0, 1, 4, 5]), of([2, 3, 6, 7]));
        let k: [__m128i; 16] = std::array::from_fn(|r| {
            let k = &K2[4 * r..4 * r + 4];
            _mm_set_epi32(word(k[3]), word(k[2]), word(k[1]), word(k[0]))
        });
        let swap = _mm_set_epi64x(0x0c0d0e0f_08090a0b, 0x04050607_00010203);
        let (end, n) = tail::<64>(msg, (msg.len() as u64 * 8).to_be_bytes());
        for blk in msg.chunks_exact(64).chain(end[..n].chunks_exact(64)) {
            // SAFETY: four times 16 bytes of the 64 in `blk`.
            let mut w: [__m128i; 4] = std::array::from_fn(|i| unsafe { load(blk.as_ptr().add(16 * i)) });
            w = w.map(|w| _mm_shuffle_epi8(w, swap));
            let old = (s0, s1);
            for r in 0..16 {
                let i = r & 3;
                if r >= 4 {
                    let (x, y, z) = (w[(i + 1) & 3], w[(i + 2) & 3], w[(i + 3) & 3]);
                    let t = _mm_add_epi32(_mm_sha256msg1_epu32(w[i], x), _mm_alignr_epi8(z, y, 4));
                    w[i] = _mm_sha256msg2_epu32(t, z);
                }
                let t = _mm_add_epi32(w[i], k[r]);
                s1 = _mm_sha256rnds2_epu32(s1, s0, t);
                s0 = _mm_sha256rnds2_epu32(s0, s1, _mm_shuffle_epi32(t, 0x0e));
            }
            (s0, s1) = (_mm_add_epi32(s0, old.0), _mm_add_epi32(s1, old.1));
        }
        let mut o = [0; 64];
        let words = [
            _mm_extract_epi32(s0, 3), _mm_extract_epi32(s0, 2), _mm_extract_epi32(s1, 3), _mm_extract_epi32(s1, 2),
            _mm_extract_epi32(s0, 1), _mm_extract_epi32(s0, 0), _mm_extract_epi32(s1, 1), _mm_extract_epi32(s1, 0),
        ];
        for (o, w) in o.chunks_exact_mut(4).zip(words) {
            o.copy_from_slice(&w.to_be_bytes());
        }
        o
    }

    /// # Safety
    /// Needs the `aes` feature; `src` and `dst` have the same length, a
    /// multiple of 16.
    #[target_feature(enable = "aes")]
    pub unsafe fn cbc_decrypt(a: &Aes, iv: &Block, src: &[u8], dst: &mut [u8]) {
        // SAFETY: a `Block` is 16 bytes. Every `s + 16 * k` and `d + 16 * k`
        // is a whole block below `n` in both slices.
        unsafe {
            let rk = a.rk.map(|k| load(k.as_ptr()));
            let (mut prev, n, mut i) = (load(iv.as_ptr()), src.len(), 0);
            // One instruction takes 4 cycles but two can start in each.
            while i + 128 <= n {
                let (s, d) = (src.as_ptr().add(i), dst.as_mut_ptr().add(i));
                let c: [__m128i; 8] = std::array::from_fn(|k| load(s.add(16 * k)));
                let mut x = c.map(|c| _mm_xor_si128(c, rk[0]));
                for k in &rk[1..a.rounds] {
                    for x in &mut x {
                        *x = _mm_aesdec_si128(*x, *k);
                    }
                }
                for k in 0..8 {
                    let p = _mm_aesdeclast_si128(x[k], _mm_xor_si128(rk[a.rounds], prev));
                    _mm_storeu_si128(d.add(16 * k) as *mut __m128i, p);
                    prev = c[k];
                }
                i += 128;
            }
            while i + 16 <= n {
                let c = load(src.as_ptr().add(i));
                let mut x = _mm_xor_si128(c, rk[0]);
                for k in &rk[1..a.rounds] {
                    x = _mm_aesdec_si128(x, *k);
                }
                x = _mm_aesdeclast_si128(x, _mm_xor_si128(rk[a.rounds], prev));
                _mm_storeu_si128(dst.as_mut_ptr().add(i) as *mut __m128i, x);
                prev = c;
                i += 16;
            }
        }
    }

    /// # Safety
    /// Needs the `aes` feature.
    #[target_feature(enable = "aes")]
    pub unsafe fn cbc_encrypt(a: &Aes, iv: &Block, data: &mut [u8]) {
        // SAFETY: a `Block` and each chunk are 16 bytes.
        unsafe {
            let rk = a.rk.map(|k| load(k.as_ptr()));
            let mut x = load(iv.as_ptr());
            for d in data.chunks_exact_mut(16) {
                x = _mm_xor_si128(_mm_xor_si128(x, load(d.as_ptr())), rk[0]);
                for k in &rk[1..a.rounds] {
                    x = _mm_aesenc_si128(x, *k);
                }
                x = _mm_aesenclast_si128(x, rk[a.rounds]);
                _mm_storeu_si128(d.as_mut_ptr() as *mut __m128i, x);
            }
        }
    }
}

/// The hash of revisions 5 and 6 (ISO 32000-2, algorithm 2.B) for an empty
/// user password.
// The loop ends by `break`.
#[allow(clippy::while_immutable_condition)]
fn hash(r6: bool, salt: &[u8]) -> [u8; 32] {
    let mut k = sha256(salt);
    let (mut n, mut round, mut e) = (32, 0, Vec::with_capacity(64 * 64));
    while r6 {
        e.clear();
        for _ in 0..64 {
            e.extend_from_slice(&k[..n]);
        }
        Aes::encryptor(&k[..16]).cbc_encrypt(k[16..32].try_into().unwrap(), &mut e);
        (k, n) = match e[..16].iter().map(|&b| b as u32).sum::<u32>() % 3 {
            0 => (sha256(&e), 32),
            1 => (sha384(&e), 48),
            _ => (sha512(&e), 64),
        };
        round += 1;
        // The last byte is at most 255, so this ends before round 288.
        if round >= 64 && e[e.len() - 1] as usize + 32 <= round {
            break;
        }
    }
    k[..32].try_into().unwrap()
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Method {
    Identity,
    Rc4,
    /// AES-128, with a key for each object.
    Aes,
    /// AES-256, with one key for everything.
    Aes256,
}

pub struct Crypt {
    key: Vec<u8>,
    /// Set up for `Method::Aes256`.
    aes: Aes,
    streams: Method,
    strings: Method,
    /// The crypt filters by name.
    filters: Vec<(Vec<u8>, Method)>,
    metadata: bool,
}

/// How to treat a stream.
pub struct Plan {
    pub method: Method,
    /// Nothing but one Flate filter: some output needs about as much input.
    pub flate: bool,
}

/// The bytes of a literal or hex string.
pub fn string(b: &[u8]) -> Vec<u8> {
    let mut o = Vec::new();
    match b.first() {
        Some(b'(') => {
            lex::unescape(b, 0, &mut o);
        }
        Some(b'<') => lex::hex(&b[1..], &mut o),
        _ => {}
    }
    o
}

const PAD: [u8; 32] = [
    0x28, 0xBF, 0x4E, 0x5E, 0x4E, 0x75, 0x8A, 0x41, 0x64, 0x00, 0x4E, 0x56, 0xFF, 0xFA, 0x01, 0x08,
    0x2E, 0x2E, 0x00, 0xB6, 0xD0, 0x68, 0x3E, 0x80, 0x2F, 0x0C, 0xA9, 0xFE, 0x64, 0x53, 0x69, 0x7A,
];
const LOCKED: &str = "this PDF needs a password";
/// The dictionary is not there or makes no sense; a wrong index may be why.
pub const DAMAGED: &str = "damaged encryption dictionary";

/// Everything the key is made from.
struct Entries {
    r: u32,
    p: u32,
    metadata: bool,
    id: Vec<u8>,
    /// /O, /U, /UE, /Perms
    s: [Vec<u8>; 4],
}

impl Entries {
    /// Revisions 2-4: the key of `n` bytes, if it is right.
    fn key(&self, n: usize) -> Option<Vec<u8>> {
        let [o, u, ..] = &self.s;
        let mut m = [&PAD[..], &o[..o.len().min(32)], &self.p.to_le_bytes(), &self.id].concat();
        if self.r >= 4 && !self.metadata {
            m.extend_from_slice(&[255; 4]);
        }
        let mut h = md5(&m);
        if self.r == 2 {
            let mut t = PAD;
            rc4(&h[..n], &mut t);
            return (u.get(..32)? == t).then(|| h[..n].to_vec());
        }
        for _ in 0..50 {
            h = md5(&h[..n]);
        }
        let mut t = md5(&[&PAD[..], &self.id].concat());
        for i in 0..20 {
            rc4(&h.map(|b| b ^ i)[..n], &mut t);
        }
        (u.get(..16)? == t).then(|| h[..n].to_vec())
    }

    /// Revisions 5 and 6.
    fn key256(&self) -> Option<Vec<u8>> {
        let [_, u, ue, perms] = &self.s;
        let (r6, u, wrapped) = (self.r == 6, u.get(..48)?, ue.get(..32)?);
        let mut key = [0; 32];
        Aes::decryptor(&hash(r6, &u[40..])).cbc_decrypt(&[0; 16], wrapped, &mut key);
        // /Perms tells whether the key is right without a second hash, and
        // hashing is most of the work with a small file.
        let mut t = [0; 16];
        if let Some(p) = perms.get(..16) {
            Aes::decryptor(&key).cbc_decrypt(&[0; 16], p, &mut t);
        }
        let good = t[9..12] == *b"adb" && t[..4] == self.p.to_le_bytes();
        (good || hash(r6, &u[32..40]) == u[..32]).then(|| key.to_vec())
    }
}

impl Crypt {
    /// `resolve` follows references. `enc` and `id` are the trailer's entries.
    pub fn new<'s>(enc: &'s [u8], id: &'s [u8], resolve: &dyn Fn(&'s [u8]) -> &'s [u8]) -> Result<Crypt, &'static str> {
        let whole = |b: &'s [u8]| {
            let b = resolve(b);
            &b[..lex::skip(b, 0)]
        };
        let enc = whole(enc);
        let get = |d: &'s [u8], k: &[u8]| lex::get(d, k).map(whole);
        let int = |d: &'s [u8], k: &[u8]| get(d, k).and_then(lex::num).map(|x| x as u32);
        let name = |d: &'s [u8], k: &[u8]| get(d, k).and_then(lex::name);
        let text = |k: &[u8]| get(enc, k).map(string).unwrap_or_default();
        match name(enc, b"Filter") {
            None => return Err(DAMAGED),
            Some(b"Standard") => {}
            Some(_) => return Err("unsupported encryption: not by password"),
        }
        let v = int(enc, b"V").unwrap_or(0);
        let r = int(enc, b"R").unwrap_or(if v == 5 { 6 } else { v.clamp(2, 4) });
        if !matches!((v, r), (1 | 2 | 4, 2..=4) | (5, 5 | 6)) {
            return Err("unsupported encryption: unknown version");
        }
        let metadata = !get(enc, b"EncryptMetadata").is_some_and(|b| b.starts_with(b"false"));
        let (mut streams, mut strings, mut filters) = (Method::Rc4, Method::Rc4, Vec::new());
        if v >= 4 {
            let mut unknown = false;
            for (k, f) in lex::dict(get(enc, b"CF").unwrap_or(b"")) {
                let m = match name(whole(f), b"CFM") {
                    Some(b"V2") => Method::Rc4,
                    Some(b"AESV2") => Method::Aes,
                    Some(b"AESV3") if v == 5 => Method::Aes256,
                    None | Some(b"None") => Method::Identity,
                    Some(_) => {
                        unknown = true;
                        continue;
                    }
                };
                filters.push((k.to_vec(), m));
            }
            let find = |k: &[u8]| match name(enc, k) {
                None | Some(b"Identity") => Ok(Method::Identity),
                Some(n) => match filters.iter().find(|f| f.0 == n) {
                    Some(f) => Ok(f.1),
                    None if unknown => Err("unsupported encryption: unknown method"),
                    None => Err(DAMAGED),
                },
            };
            (streams, strings) = (find(b"StmF")?, find(b"StrF")?);
        }
        let e = Entries {
            r,
            // Written as a signed or an unsigned number.
            p: get(enc, b"P")
                .and_then(|b| std::str::from_utf8(b).ok()?.trim().parse::<i64>().ok())
                .unwrap_or(0) as u32,
            metadata,
            id: lex::array(whole(id)).next().map(|b| string(whole(b))).unwrap_or_default(),
            s: [&b"O"[..], b"U", b"UE", b"Perms"].map(text),
        };
        let key = if v == 5 {
            e.key256()
        } else {
            // In bits, though some write bytes. As /U tells whether the key is
            // right, other lengths can be tried when it is not.
            let n = match int(enc, b"Length").unwrap_or(if v == 4 { 128 } else { 40 }) {
                n @ 5..=16 => n as usize,
                n => (n as usize / 8).clamp(5, 16),
            };
            let n = if v == 1 { 5 } else if v == 4 { 16 } else { n };
            let mut sizes = vec![n];
            sizes.extend([5, 16].into_iter().filter(|&k| k != n));
            sizes.iter().find_map(|&n| e.key(n))
        };
        let key = key.ok_or(LOCKED)?;
        let aes = Aes::decryptor(if v == 5 { &key } else { &[0; 16] });
        Ok(Crypt { key, aes, streams, strings, filters, metadata })
    }

    /// What applies to the stream with dictionary `dict`.
    pub fn plan<'s>(&self, dict: &'s [u8], resolve: &dyn Fn(&'s [u8]) -> &'s [u8]) -> Plan {
        let (mut ty, mut filter, mut parms) = (None, None, None);
        for (k, v) in lex::dict(dict) {
            match k {
                b"Type" => ty = lex::name(resolve(v)),
                b"Filter" => filter = Some(resolve(v)),
                b"F" => filter = filter.or(Some(resolve(v))),
                b"DecodeParms" => parms = Some(resolve(v)),
                b"DP" => parms = parms.or(Some(resolve(v))),
                _ => {}
            }
        }
        let filter = filter.unwrap_or(b"");
        // An index stream is needed before there is a key.
        if ty == Some(b"XRef") || ty == Some(b"Metadata") && !self.metadata {
            return Plan { method: Method::Identity, flate: false };
        }
        let list = filter.starts_with(b"[");
        let at = if list {
            lex::array(filter).position(|f| lex::name(resolve(f)) == Some(b"Crypt"))
        } else {
            (lex::name(filter) == Some(b"Crypt")).then_some(0)
        };
        let Some(at) = at else {
            let flate = parms.is_none() && lex::name(filter) == Some(b"FlateDecode");
            return Plan { method: self.streams, flate };
        };
        let parms = parms.and_then(|p| if p.starts_with(b"[") { lex::array(p).nth(at).map(resolve) } else { Some(p) });
        let name = parms.and_then(|p| lex::get(p, b"Name")).and_then(|n| lex::name(resolve(n)));
        let method = self.filters.iter().find(|f| Some(&f.0[..]) == name).map_or(Method::Identity, |f| f.1);
        Plan { method, flate: false }
    }

    /// Decrypts a string that belongs to object `num` (and does not come out of
    /// an object stream, where nothing is encrypted by itself).
    pub fn string(&self, num: u32, gen: u32, data: &[u8]) -> Vec<u8> {
        let mut buf = Vec::new();
        self.decrypt(self.strings, num, gen, data, true, &mut buf).to_vec()
    }

    /// `whole`: `data` is not just the start of it. The result is in `buf`, or
    /// is `data` itself.
    pub fn decrypt<'b>(
        &self,
        method: Method,
        num: u32,
        gen: u32,
        data: &'b [u8],
        whole: bool,
        buf: &'b mut Vec<u8>,
    ) -> &'b [u8] {
        if method == Method::Identity {
            return data;
        }
        let one;
        let mut aes = &self.aes;
        if method != Method::Aes256 {
            let (mut k, n) = ([0; 41], self.key.len());
            k[..n].copy_from_slice(&self.key);
            k[n..n + 3].copy_from_slice(&num.to_le_bytes()[..3]);
            k[n + 3..n + 5].copy_from_slice(&gen.to_le_bytes()[..2]);
            k[n + 5..n + 9].copy_from_slice(b"sAlT");
            if method == Method::Rc4 {
                buf.clear();
                buf.extend_from_slice(data);
                rc4(&md5(&k[..n + 5])[..(n + 5).min(16)], buf);
                return buf;
            }
            one = Aes::decryptor(&md5(&k[..n + 9]));
            aes = &one;
        }
        // The first block is the initial vector. Half a block is no use.
        let Some((iv, body)) = data.split_first_chunk() else { return &[] };
        let n = body.len() / 16 * 16;
        if buf.len() < n {
            buf.resize(n, 0);
        }
        aes.cbc_decrypt(iv, &body[..n], &mut buf[..n]);
        let pad = match buf[..n].last() {
            Some(&p @ 1..=16) if whole && n == body.len() => p as usize,
            _ => 0,
        };
        &buf[..n - pad]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        let mut o = Vec::new();
        lex::hex(s.as_bytes(), &mut o);
        o
    }

    /// RFC 1321 A.5
    #[test]
    fn md5_vectors() {
        for (m, h) in [
            ("", "d41d8cd98f00b204e9800998ecf8427e"),
            ("abc", "900150983cd24fb0d6963f7d28e17f72"),
            ("message digest", "f96b697d7cb7938d525a2f31aaf161d0"),
            ("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789", "d174ab98d277d9f5a5611c2c9f419d9f"),
            (&"1234567890".repeat(8), "57edf4a22be3c955ac49da2e2107b67a"),
        ] {
            assert_eq!(md5(m.as_bytes())[..], hex(h), "{m}");
        }
    }

    /// FIPS 180-2 appendices B, C and D, and the empty message
    #[test]
    fn sha2_vectors() {
        let two = "abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
        let long = "abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu";
        let mega = "a".repeat(1_000_000);
        for (m, h) in [
            ("", "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"),
            ("abc", "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
            (two, "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"),
            (&mega, "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"),
        ] {
            assert_eq!(sha256(m.as_bytes())[..32], hex(h));
            assert_eq!(sha256_plain(m.as_bytes())[..32], hex(h));
        }
        for (m, h) in [
            ("abc", "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7"),
            (long, "09330c33f71147e83d192fc782cd1b4753111b173b3b05d22fa08086e3b0f712fcc7c71a557e2db966c3e9fa91746039"),
            (&mega, "9d0e1809716474cb086e834e310a4a1ced149e9c00f248527972cec5704c2a5b07b8b3dc38ecc4ebae97ddd87f3d8985"),
        ] {
            assert_eq!(sha384(m.as_bytes())[..48], hex(h));
        }
        for (m, h) in [
            ("abc", "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"),
            (long, "8e959b75dae313da8cf4f72814fc143f8f7779c6eb9f7fa17299aeadb6889018501d289e4900f7e4331b99dec4b5433ac7d329eeb6dd26545e96e55b874be909"),
            (&mega, "e718483d0ce769644e2e42c7bc15b4638e1f98b13b2044285632a803afa973ebde0ff244877ea60a4cb0432ce577c31beb009c5c2c49aa2e4eadb217ad8cc09b"),
        ] {
            assert_eq!(sha512(m.as_bytes())[..], hex(h));
        }
    }

    /// RFC 6229: keystream at offsets 0, 16, 240, 256 and 4096.
    #[test]
    fn rc4_vectors() {
        for (k, want) in [
            ("0102030405", ["b2396305f03dc027ccc3524a0a1118a8", "6982944f18fc82d589c403a47a0d0919", "28cb1132c96ce286421dcaadb8b69eae", "1cfcf62b03eddb641d77dfcf7f8d8c93", "ff25b58995996707e51fbdf08b34d875"]),
            ("0102030405060708090a", ["ede3b04643e586cc907dc21851709902", "03516ba78f413beb223aa5d4d2df6711", "3cfd6cb58ee0fdde640176ad0000044d", "48532b21fb6079c9114c0ffd9c04a1ad", "08b6be45124a43e2eb77953f84dc8553"]),
            ("0102030405060708090a0b0c0d0e0f10", ["9ac7cc9a609d1ef7b2932899cde41b97", "5248c4959014126a6e8a84f11d1a9e1c", "065902e4b620f6cc36c8589f66432f2b", "d39d566bc6bce3010768151549f3873f", "a36a4c301ae8ac13610ccbc12256cacc"]),
        ] {
            let mut d = vec![0; 4112];
            rc4(&hex(k), &mut d);
            for (at, w) in [0, 16, 240, 256, 4096].into_iter().zip(want) {
                assert_eq!(d[at..at + 16], hex(w), "{k} at {at}");
            }
            for n in 0..40 {
                let mut e = vec![0; n];
                rc4(&hex(k), &mut e);
                assert_eq!(e, d[..n]);
            }
        }
    }

    /// FIPS-197 C.1 and C.3, then SP 800-38A F.2 (CBC), both ways with and
    /// without the AES instructions.
    #[test]
    fn aes_vectors() {
        let all = |key: &str, iv: &str, plain: &str, cipher: &str| {
            let (key, iv, plain, cipher) = (hex(key), hex(iv).try_into().unwrap(), hex(plain), hex(cipher));
            let (e, d) = (Aes::encryptor(&key), Aes::decryptor(&key));
            for f in [Aes::cbc_encrypt, Aes::cbc_encrypt_plain] {
                let mut x = plain.clone();
                f(&e, &iv, &mut x);
                assert_eq!(x, cipher);
            }
            for f in [Aes::cbc_decrypt, Aes::cbc_decrypt_plain] {
                let mut x = vec![0; cipher.len()];
                f(&d, &iv, &cipher, &mut x);
                assert_eq!(x, plain);
            }
        };
        let (k16, k32) = ("000102030405060708090a0b0c0d0e0f", "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f");
        let (zero, text) = ("00000000000000000000000000000000", "00112233445566778899aabbccddeeff");
        all(k16, zero, text, "69c4e0d86a7b0430d8cdb78070b4c55a");
        all(k32, zero, text, "8ea2b7ca516745bfeafc49904b496089");
        let text = "6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e5130c81c46a35ce411e5fbc1191a0a52eff69f2445df4f9b17ad2b417be66c3710";
        all("2b7e151628aed2a6abf7158809cf4f3c", k16, text, "7649abac8119b246cee98e9b12e9197d5086cb9b507219ee95db113a917678b273bed6b8e3c1743b7116e69e222295163ff1caa1681fac09120eca307586e1a7");
        all("603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff4", k16, text, "f58c4c04d6e5f1ba779eabfb5f7bfbd69cfc4e967edb808d679f777bc6702c7d39f23369a9d9bacfa530e26304231461b2eb05e2c39be9fcda6c19078c6a9d1b");
    }

    /// Both ways of decrypting, over all lengths around the 8 block steps.
    #[test]
    fn aes_lengths() {
        for key in [&[7u8; 16][..], &[9; 32]] {
            let (e, d) = (Aes::encryptor(key), Aes::decryptor(key));
            for n in 0..40 {
                let plain: Vec<u8> = (0..16 * n).map(|i| (i * i >> 3) as u8).collect();
                let (mut c, mut a, mut b) = (plain.clone(), plain.clone(), plain.clone());
                e.cbc_encrypt(&[3; 16], &mut c);
                d.cbc_decrypt(&[3; 16], &c, &mut a);
                d.cbc_decrypt_plain(&[3; 16], &c, &mut b);
                assert!(a == plain && b == plain, "{n} blocks");
            }
        }
    }

    /// A bookmark of the PDF specification.
    #[test]
    fn strings() {
        let enc = b"<</Filter/Standard/V 1/R 3/Length 40/P -28\
            /O<63981688733872DEC7983D3C6EB1F412CC535EA2DAA2AB171E2BBC4E36B21887>\
            /U<D64AB15C7434FFE1732E6388274F64C428BF4E5E4E758A4164004E56FFFA0108>>>";
        let id = b"[<9597C618BC90AFA4A078CA72B2DD061C>]";
        let c = Crypt::new(enc, id, &|b| b).unwrap();
        let title = "1A148A3DCC6ED30185ECC7E0E905F3985634B58BD692AC557695FA7FD59E79C1F64B37F677B75674C447E2E5C63143A996C4FD5E1FD42B0304D2D5CCE940EC82FA464FEC3A23";
        let t: Vec<u16> = c.string(126987, 0, &hex(title)).chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        assert_eq!(String::from_utf16_lossy(&t), "\u{feff}12.5.6.12 Rubber Stamp Annotations");
        assert!(Crypt::new(enc, b"[<00>]", &|b| b).is_err_and(|e| e == LOCKED));
    }

    /// Not a test: cargo test --release speed -- --ignored --nocapture
    #[test]
    #[ignore]
    fn speed() {
        use std::hint::black_box;
        let time = |name: &str, bytes: usize, f: &mut dyn FnMut()| {
            let best = (0..500).map(|_| (std::time::Instant::now(), f()).0.elapsed().as_secs_f64()).fold(1e9, f64::min);
            println!("{name:22} {:9.2} us {:8.0} MB/s", best * 1e6, bytes as f64 / best / 1e6);
        };
        let (src, mut dst) = (vec![7; 1 << 16], vec![0; 1 << 16]);
        time("rc4", 1 << 16, &mut || rc4(&[1; 16], &mut dst));
        time("rc4 key schedule", 0, &mut || rc4(black_box(&[1; 16]), &mut []));
        time("aes decryptor", 0, &mut || { black_box(Aes::decryptor(black_box(&[1; 16]))); });
        for n in [16, 32] {
            let a = Aes::decryptor(&vec![1; n]);
            time(&format!("aes-{} decrypt", n * 8), 1 << 16, &mut || a.cbc_decrypt(&[0; 16], &src, &mut dst));
            time(&format!("aes-{} decrypt plain", n * 8), 1 << 16, &mut || a.cbc_decrypt_plain(&[0; 16], &src, &mut dst));
        }
        let a = Aes::encryptor(&[1; 16]);
        time("aes-128 encrypt", 1 << 16, &mut || a.cbc_encrypt(&[0; 16], &mut dst));
        time("sha-256", 1 << 16, &mut || { black_box(sha256(&src)); });
        time("sha-256 plain", 1 << 16, &mut || { black_box(sha256_plain(&src)); });
        time("sha-512", 1 << 16, &mut || { black_box(sha512(&src)); });
        time("md5", 1 << 16, &mut || { black_box(md5(&src)); });
        time("md5 of 21 bytes", 0, &mut || { black_box(md5(&src[..21])); });
        time("revision 6 hash", 0, &mut || { black_box(hash(true, &src[..8])); });
    }
}
