//! Made-up DEFLATE streams, right and wrong ones, against a slow decoder that
//! is plainly correct. Run with `--cfg guard` this shows that the assembly
//! stays inside its buffers. ROMAPDF_FUZZ=SECONDS makes it longer, ROMAPDF_SEED
//! says where to start.
use super::*;

/// xorshift64*
struct Rng(u64);
impl Rng {
    fn new(seed: u64) -> Rng {
        Rng((seed + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 33) as usize % n
    }
    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
}

#[derive(Default)]
struct Bits {
    b: Vec<u8>,
    n: usize,
}
impl Bits {
    fn put(&mut self, v: usize, k: usize) {
        for i in 0..k {
            if self.n % 8 == 0 {
                self.b.push(0);
            }
            *self.b.last_mut().unwrap() |= ((v >> i & 1) as u8) << (self.n % 8);
            self.n += 1;
        }
    }
    fn code(&mut self, c: (usize, usize)) {
        (0..c.1).rev().for_each(|i| self.put(c.0 >> i, 1));
    }
}

/// Canonical codes (value, length) of the lengths.
fn codes(lens: &[u8]) -> Vec<(usize, usize)> {
    let (mut code, mut out) = (0, vec![(0, 0); lens.len()]);
    for l in 1..16 {
        for (s, _) in lens.iter().enumerate().filter(|x| *x.1 as usize == l) {
            out[s] = (code, l);
            code += 1;
        }
        code <<= 1;
    }
    out
}

/// Lengths of a complete code over `n` symbols: split leaves until there are
/// enough. `deep` prefers the newest leaf, which gives long codes.
fn lengths(r: &mut Rng, n: usize, deep: bool) -> Vec<u8> {
    let mut l = vec![1u8, 1];
    while l.len() < n {
        let k = if deep && !r.one_in(3) { l.len() - 1 } else { r.below(l.len()) };
        if l[k] < 15 {
            l[k] += 1;
            l.push(l[k]);
        } else {
            let k = (0..l.len()).min_by_key(|&k| l[k]).unwrap();
            l[k] += 1;
            l.push(l[k]);
        }
    }
    l
}

const LEN_BASE: [usize; 29] =
    [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
fn len_extra(k: usize) -> usize {
    if k < 8 || k == 28 { 0 } else { k / 4 - 1 }
}
fn dist_of(k: usize) -> (usize, usize) {
    let e = (k / 2).saturating_sub(1);
    (if k < 4 { k + 1 } else { (2 + (k & 1)) * (1 << e) + 1 }, e)
}

/// A stream, and whether it is a correct one.
fn stream(r: &mut Rng) -> (Vec<u8>, bool) {
    let (mut b, mut made, mut good) = (Bits::default(), 0usize, true);
    let blocks = 1 + r.below(4);
    for k in 0..blocks {
        b.put((k + 1 == blocks) as usize, 1);
        let kind = r.below(8);
        if kind == 0 {
            b.put(0, 2);
            b.put(0, (8 - b.n % 8) % 8);
            let n = [0, 1, 7, 33, 400, 5000][r.below(6)];
            b.put(n, 16);
            b.put(!n & 0xffff, 16);
            (0..n).for_each(|_| b.put(r.below(256), 8));
            made += n;
            continue;
        }
        let (mut ll, mut dl) = (vec![0u8; 286], vec![0u8; 30]);
        if kind == 1 {
            b.put(1, 2);
            ll = (0..288).map(|i| [8, 9, 7, 8][(i > 143) as usize + (i > 255) as usize + (i > 279) as usize]).collect();
            dl = vec![5; 32];
        } else {
            b.put(2, 2);
            // Which symbols: few or many, mostly matches or mostly literals.
            let near = r.one_in(3);
            let n = [2, 3, 10, 60, 286][r.below(5)];
            let l = lengths(r, n, near);
            ll[256] = l[0];
            for &l in &l[1..] {
                let from = if r.one_in(2) { 257 } else { 0 };
                let s = (from + r.below(286 - from)..286).chain(0..286).find(|&s| ll[s] == 0).unwrap();
                ll[s] = l;
            }
            let (n, deep) = (2 + r.below(29), r.one_in(2));
            for l in lengths(r, n, deep) {
                let s = (r.below(30)..30).chain(0..30).find(|&s| dl[s] == 0).unwrap();
                dl[s] = l;
            }
            if r.one_in(9) {
                dl = vec![0; 30]; // one short code alone, or none
                dl[r.below(30)] = r.below(2) as u8;
            }
            if r.one_in(12) {
                (if r.one_in(2) { &mut ll } else { &mut dl })[3] = r.below(16) as u8; // no longer a code
                good = false;
            }
            // Thirteen codes of 4 bits and six of 5 bits are complete.
            let pre: Vec<u8> = (0..19).map(|i| if i < 13 { 4 } else { 5 }).collect();
            let pc = codes(&pre);
            b.put(286 - 257, 5);
            b.put(30 - 1, 5);
            b.put(19 - 4, 4);
            for s in [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15] {
                b.put(pre[s] as usize, 3);
            }
            let all = [&ll[..], &dl[..]].concat();
            let mut i = 0;
            while i < all.len() {
                let run = all[i..].iter().take_while(|&&x| x == all[i]).count();
                if all[i] == 0 && run >= 3 {
                    let n = run.min(138);
                    let (s, k, base) = if n < 11 { (17, 3, 3) } else { (18, 7, 11) };
                    b.code(pc[s]);
                    b.put(n - base, k);
                    i += n;
                } else {
                    b.code(pc[all[i] as usize]);
                    i += 1;
                    let run = all[i..].iter().take_while(|&&x| x == all[i - 1]).count().min(6);
                    if run >= 3 && !r.one_in(4) {
                        b.code(pc[16]);
                        b.put(run - 3, 2);
                        i += run;
                    }
                }
            }
        }
        let (lc, dc) = (codes(&ll), codes(&dl));
        let have: Vec<usize> = (0..286).filter(|&s| ll[s] > 0 && s != 256).collect();
        let far = r.one_in(60); // distances that reach too far
        let turns = [0, 3, 40, 40, 700, 700, 9000][r.below(7)];
        for _ in 0..turns {
            let Some(&s) = have.get(r.below(have.len().max(1))) else { break };
            if s < 256 {
                b.code(lc[s]);
                made += 1;
                continue;
            }
            let ok: Vec<usize> = (0..30).filter(|&d| dl[d] > 0 && (far || dist_of(d).0 <= made)).collect();
            let Some(&d) = ok.get(r.below(ok.len().max(1))) else { continue };
            let (e, (base, de)) = (len_extra(s - 257), dist_of(d));
            let x = r.below(1 << e);
            // Right at the first byte, or anywhere.
            let most = (1usize << de) - 1;
            let y = if far { r.below(most + 1) } else { [most.min(made - base), r.below(most.min(made - base) + 1)][r.below(2)] };
            good &= base + y <= made;
            b.code(lc[s]);
            b.put(x, e);
            b.code(dc[d]);
            b.put(y, de);
            made += LEN_BASE[s - 257] + x;
        }
        b.code(lc[256]);
    }
    (b.b, good)
}

/// The slow decoder: one bit at a time. What it made, and if all was right.
fn slow(src: &[u8]) -> (Vec<u8>, bool) {
    struct In<'a>(&'a [u8], usize);
    impl In<'_> {
        fn bits(&mut self, n: usize) -> Option<usize> {
            let mut v = 0;
            for i in 0..n {
                v |= (*self.0.get(self.1 / 8)? as usize >> (self.1 % 8) & 1) << i;
                self.1 += 1;
            }
            Some(v)
        }
        fn code(&mut self, lens: &[u8]) -> Option<usize> {
            let (mut code, mut first) = (0, 0);
            for l in 1..16 {
                code = code << 1 | self.bits(1)?;
                first <<= 1;
                let n = lens.iter().filter(|&&x| x == l).count();
                if code < first + n {
                    return lens.iter().enumerate().filter(|x| *x.1 == l).nth(code - first).map(|x| x.0);
                }
                first += n;
            }
            None
        }
    }
    fn go(s: &mut In, out: &mut Vec<u8>) -> Option<()> {
        loop {
            let last = s.bits(1)?;
            let (mut ll, mut dl) = (Vec::new(), vec![5; 32]);
            match s.bits(2)? {
                0 => {
                    s.1 = s.1.next_multiple_of(8);
                    let n = s.bits(16)?;
                    s.bits(16)?;
                    for _ in 0..n {
                        out.push(s.bits(8)? as u8);
                    }
                }
                1 => ll = (0..288).map(|i| if i < 144 || i > 279 { 8 } else if i < 256 { 9 } else { 7 }).collect(),
                2 => {
                    let (nl, nd, np) = (s.bits(5)? + 257, s.bits(5)? + 1, s.bits(4)? + 4);
                    let mut pre = [0u8; 19];
                    for k in &[16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15][..np] {
                        pre[*k] = s.bits(3)? as u8;
                    }
                    while ll.len() < nl + nd {
                        let (v, n) = match s.code(&pre)? {
                            16 => (*ll.last()?, 3 + s.bits(2)?),
                            17 => (0, 3 + s.bits(3)?),
                            18 => (0, 11 + s.bits(7)?),
                            v => (v as u8, 1),
                        };
                        ll.resize(ll.len() + n, v);
                    }
                    ll.truncate(nl + nd);
                    dl = ll.split_off(nl);
                }
                _ => return None,
            }
            while !ll.is_empty() {
                match s.code(&ll)? {
                    256 => break,
                    c @ 0..=255 => out.push(c as u8),
                    c => {
                        let n = LEN_BASE.get(c - 257)? + s.bits(len_extra(c - 257))?;
                        let (base, e) = Some(s.code(&dl)?).filter(|&d| d < 30).map(dist_of)?;
                        let from = out.len().checked_sub(base + s.bits(e)?)?;
                        (from..from + n).for_each(|k| out.push(out[k]));
                    }
                }
            }
            if last == 1 {
                return Some(());
            }
        }
    }
    let mut out = Vec::new();
    let ok = go(&mut In(src, 0), &mut out).is_some();
    (out, ok)
}

fn check(z: &mut Inflater, r: &mut Rng, src: Vec<u8>, good: Option<bool>) {
    let src = src.into_boxed_slice(); // nothing readable behind it
    let mut out = Vec::new();
    let ok = z.raw(&src, &mut out, usize::MAX, None).is_some();
    let (want, right) = if out.len() < 60_000 || r.one_in(8) { slow(&src) } else { (out.clone(), ok) };
    if let Some(good) = good {
        assert!(!good || right && ok, "a correct stream was refused");
    }
    assert!(!ok || !right || out == want, "another text: {} and {} bytes", out.len(), want.len());
    assert!(want.starts_with(&out) || out.starts_with(&want), "another text before the error");
    // (The slow decoder does not mind codes that contradict each other.)
    // Behind other data, with a limit.
    let max = [0, 1, 300, 5000][r.below(4)];
    let mut lim = vec![b'x'; r.below(40)];
    let n = lim.len();
    z.raw(&src, &mut lim, max, None);
    assert!(out.starts_with(&lim[n..]) || lim[n..].starts_with(&out));
    // Through a window.
    let mut gone = Vec::new();
    let mut buf = Vec::new();
    let mut sink = |b: &mut Vec<u8>, base: usize| {
        let cut = b.len().checked_sub(32768).filter(|&n| n > 0)?;
        gone.extend(b.drain(..cut));
        Some(base.saturating_sub(cut))
    };
    let again = z.raw(&src, &mut buf, usize::MAX, Some(&mut sink)).is_some();
    gone.append(&mut buf);
    assert_eq!((again, gone.len()), (ok, out.len()));
    assert!(gone == out);
}

#[test]
fn hostile_streams() {
    let var = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<u64>().ok());
    let (seconds, first) = (var("ROMAPDF_FUZZ"), var("ROMAPDF_SEED").unwrap_or(0));
    let (start, mut z, mut runs) = (std::time::Instant::now(), Inflater::new(), 0u64);
    let few = if cfg!(miri) { 8 } else { 400 };
    for seed in first.. {
        if seconds.map_or(seed - first >= few, |s| start.elapsed().as_secs() >= s) {
            break;
        }
        let mut r = Rng::new(seed);
        let (s, good) = stream(&mut r);
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            check(&mut z, &mut r, s.clone(), Some(good));
            runs += 1;
            for _ in 0..6 {
                let mut s = s.clone();
                for _ in 0..[0, 1, 1, 3][r.below(4)] {
                    // The header is where most can go wrong.
                    let k = if r.one_in(2) { r.below(s.len()) } else { r.below(s.len().min(80)) };
                    s[k] ^= 1 << r.below(8);
                }
                if r.one_in(3) {
                    s.truncate(1 + r.below(s.len()));
                }
                check(&mut z, &mut r, s, None);
                runs += 1;
            }
        }));
        assert!(done.is_ok(), "ROMAPDF_SEED={seed}");
    }
    println!("{runs} streams, each in three ways");
}
