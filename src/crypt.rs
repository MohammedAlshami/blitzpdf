//! Standard security handler, revisions 2-4 with an empty user password (files
//! any viewer opens without asking). Our own MD5, RC4 and AES-128.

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

pub fn md5(msg: &[u8]) -> [u8; 16] {
    const S: [[u32; 4]; 4] = [[7, 12, 17, 22], [5, 9, 14, 20], [4, 11, 16, 23], [6, 10, 15, 21]];
    let mut st = [0x67452301u32, 0xefcdab89, 0x98badcfe, 0x10325476];
    let mut m = msg.to_vec();
    m.push(0x80);
    while m.len() % 64 != 56 {
        m.push(0);
    }
    m.extend_from_slice(&((msg.len() as u64) * 8).to_le_bytes());
    for blk in m.chunks_exact(64) {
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

/// The state is kept in 32-bit words: byte-sized loads and stores into one
/// array make every step wait for the previous one's merge. The keystream is
/// applied 8 bytes at a time.
pub fn rc4(key: &[u8], data: &mut [u8]) {
    let mut s: [u32; 256] = std::array::from_fn(|i| i as u32);
    let (mut j, mut k) = (0u32, 0);
    for i in 0..256 {
        let x = s[i];
        j = (j + x + key[k] as u32) & 255;
        k = if k + 1 == key.len() { 0 } else { k + 1 };
        s[i] = s[j as usize];
        s[j as usize] = x;
    }
    let (mut i, mut j) = (0u32, 0u32);
    let mut step = || {
        i = (i + 1) & 255;
        let x = s[i as usize];
        j = (j + x) & 255;
        let y = s[j as usize];
        s[i as usize] = y;
        s[j as usize] = x;
        s[((x + y) & 255) as usize]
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

fn xtime(a: u8) -> u8 {
    (a << 1) ^ if a & 0x80 != 0 { 0x1b } else { 0 }
}
fn gmul(mut a: u8, mut b: u8) -> u8 {
    let mut r = 0;
    while b != 0 {
        if b & 1 != 0 {
            r ^= a;
        }
        a = xtime(a);
        b >>= 1;
    }
    r
}
fn sbox() -> ([u8; 256], [u8; 256]) {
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
    for i in 0..256 {
        inv[s[i] as usize] = i as u8;
    }
    (s, inv)
}

/// AES-128-CBC; the first block of `data` is the IV. Strips the padding.
pub fn aes_cbc(key: &[u8; 16], data: &[u8]) -> Vec<u8> {
    if data.len() < 32 {
        return Vec::new();
    }
    let (s, inv) = sbox();
    let mut w = [[0u8; 4]; 44];
    for i in 0..4 {
        w[i].copy_from_slice(&key[i * 4..i * 4 + 4]);
    }
    let mut rc = 1;
    for i in 4..44 {
        let mut t = w[i - 1];
        if i % 4 == 0 {
            t = [s[t[1] as usize] ^ rc, s[t[2] as usize], s[t[3] as usize], s[t[0] as usize]];
            rc = xtime(rc);
        }
        for k in 0..4 {
            w[i][k] = w[i - 4][k] ^ t[k];
        }
    }
    let mut out = Vec::with_capacity(data.len());
    let mut mul = [[0u8; 256]; 4];
    for (t, f) in mul.iter_mut().zip([14, 11, 13, 9]) {
        for (i, v) in t.iter_mut().enumerate() {
            *v = gmul(i as u8, f);
        }
    }
    let blocks = data.len() / 16;
    for n in 1..blocks {
        let mut b: [u8; 16] = data[n * 16..n * 16 + 16].try_into().unwrap();
        let ark = |b: &mut [u8; 16], r: usize| {
            for i in 0..16 {
                b[i] ^= w[r * 4 + i / 4][i % 4];
            }
        };
        ark(&mut b, 10);
        for r in (0..10).rev() {
            let mut t = [0u8; 16];
            for c in 0..4 {
                for row in 0..4 {
                    t[((c + row) % 4) * 4 + row] = inv[b[c * 4 + row] as usize];
                }
            }
            b = t;
            ark(&mut b, r);
            if r > 0 {
                for c in b.chunks_exact_mut(4) {
                    let a = [c[0], c[1], c[2], c[3]];
                    for i in 0..4 {
                        c[i] = (0..4).fold(0, |x, k| x ^ mul[k][a[(i + k) % 4] as usize]);
                    }
                }
            }
        }
        for i in 0..16 {
            b[i] ^= data[(n - 1) * 16 + i];
        }
        out.extend_from_slice(&b);
    }
    let pad = *out.last().unwrap() as usize;
    if (1..=16).contains(&pad) {
        out.truncate(out.len() - pad);
    }
    out
}

pub struct Crypt {
    key: Vec<u8>,
    aes: bool,
    identity: bool,
}

fn string(b: &[u8]) -> Vec<u8> {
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

impl Crypt {
    pub fn new(enc: &[u8], id: &[u8]) -> Result<Crypt, &'static str> {
        let int = |d: &[u8], k: &[u8]| lex::get(d, k).and_then(lex::num);
        let v = int(enc, b"V").unwrap_or(0.0) as u32;
        let r = int(enc, b"R").unwrap_or(2.0) as u32;
        if lex::get(enc, b"Filter").and_then(lex::name) != Some(b"Standard") || v > 4 || r > 4 {
            return Err("unsupported encryption (only standard RC4/AES-128 so far)");
        }
        let (mut aes, mut identity, mut n) = (false, false, 5);
        if v >= 2 {
            n = (int(enc, b"Length").unwrap_or(40.0) as usize / 8).clamp(5, 16);
        }
        if v == 4 {
            n = 16;
            let f = lex::get(enc, b"StmF").and_then(lex::name).unwrap_or(b"Identity");
            let cf = lex::get(enc, b"CF").and_then(|c| lex::get(c, f));
            match cf.and_then(|c| lex::get(c, b"CFM")).and_then(lex::name) {
                Some(b"AESV2") => aes = true,
                Some(b"V2") => {}
                _ => identity = true,
            }
        }
        const PAD: [u8; 32] = [
            0x28, 0xBF, 0x4E, 0x5E, 0x4E, 0x75, 0x8A, 0x41, 0x64, 0x00, 0x4E, 0x56, 0xFF, 0xFA,
            0x01, 0x08, 0x2E, 0x2E, 0x00, 0xB6, 0xD0, 0x68, 0x3E, 0x80, 0x2F, 0x0C, 0xA9, 0xFE,
            0x64, 0x53, 0x69, 0x7A,
        ];
        let p = lex::get(enc, b"P")
            .and_then(|b| std::str::from_utf8(b).ok()?.trim().parse::<i64>().ok())
            .unwrap_or(0) as u32;
        let id0 = lex::array(id).next().map(string).unwrap_or_default();
        let mut m = PAD.to_vec();
        let o = lex::get(enc, b"O").map(string).unwrap_or_default();
        m.extend_from_slice(&o[..o.len().min(32)]);
        m.extend_from_slice(&p.to_le_bytes());
        m.extend_from_slice(&id0);
        if r >= 4 && lex::get(enc, b"EncryptMetadata").is_some_and(|b| b.starts_with(b"false")) {
            m.extend_from_slice(&[255; 4]);
        }
        let mut h = md5(&m);
        if r >= 3 {
            for _ in 0..50 {
                h = md5(&h[..n]);
            }
        }
        let key = h[..n].to_vec();
        // Check against /U so a real password gives an error, not garbage.
        let u = lex::get(enc, b"U").map(string).unwrap_or_default();
        let good = if r == 2 {
            let mut t = PAD;
            rc4(&key, &mut t);
            u.len() >= 32 && t[..] == u[..32]
        } else {
            let mut t = md5(&[&PAD[..], &id0].concat());
            for i in 0..20u8 {
                let k: Vec<u8> = key.iter().map(|b| b ^ i).collect();
                rc4(&k, &mut t);
            }
            u.len() >= 16 && t[..] == u[..16]
        };
        if !good {
            return Err("this PDF needs a password");
        }
        Ok(Crypt { key, aes, identity })
    }

    pub fn decrypt(&self, num: u32, gen: u32, data: &[u8]) -> Vec<u8> {
        if self.identity {
            return data.to_vec();
        }
        let mut k = self.key.clone();
        k.extend_from_slice(&num.to_le_bytes()[..3]);
        k.extend_from_slice(&gen.to_le_bytes()[..2]);
        if self.aes {
            k.extend_from_slice(b"sAlT");
        }
        let h = md5(&k);
        if self.aes {
            return aes_cbc(&h, data);
        }
        let mut o = data.to_vec();
        rc4(&h[..(self.key.len() + 5).min(16)], &mut o);
        o
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vectors() {
        assert_eq!(md5(b"abc")[..4], [0x90, 0x01, 0x50, 0x98]);
        let mut d = *b"Plaintext";
        rc4(b"Key", &mut d);
        assert_eq!(d, [0xBB, 0xF3, 0x16, 0xE8, 0xD9, 0x40, 0xAF, 0x0A, 0xD3]);
        // FIPS-197 C.1 block behind a zero IV; second block only gives length.
        let key: [u8; 16] = std::array::from_fn(|i| i as u8);
        let ct = [
            0x69, 0xc4, 0xe0, 0xd8, 0x6a, 0x7b, 0x04, 0x30, 0xd8, 0xcd, 0xb7, 0x80, 0x70, 0xb4,
            0xc5, 0x5a,
        ];
        let out = aes_cbc(&key, &[[0u8; 16], ct].concat());
        let want: Vec<u8> = (0..16).map(|i| i * 0x11).collect();
        assert_eq!(out, want);
    }
}
