//! Pictures out of a PDF. What is already a file format of its own (JPEG,
//! JPEG 2000) is handed over untouched; raw samples become a PNG.

use crate::doc::Doc;
use crate::lex;

pub struct Image {
    /// "jpg", "jp2", "png", "tif" (fax) or "jb2" (bare JBIG2 data).
    pub ext: &'static str,
    pub data: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Larger pictures than this many samples are refused.
const MOST: usize = 1 << 28;

/// The picture in object `num` (`layout::Picture::object`).
pub fn image(doc: &Doc, num: u32) -> Option<Image> {
    let (dict, data, codec) = doc.picture(num)?;
    let int = |k: &[u8]| doc.get(dict, k).and_then(lex::num).unwrap_or(0.0).max(0.0) as usize;
    let (w, h) = (int(b"Width"), int(b"Height"));
    let done = |ext, data| Some(Image { ext, data, width: w as u32, height: h as u32 });
    if let Some((name, parms)) = codec {
        return match &name[..] {
            b"DCTDecode" | b"DCT" => {
                let flip = doc.get(dict, b"Decode").and_then(|a| lex::array(a).next().and_then(lex::num)).is_some_and(|v| v >= 1.0);
                done("jpg", if flip { data } else { plain_cmyk(data) })
            }
            b"JPXDecode" => done("jp2", data),
            b"JBIG2Decode" => done("jb2", data),
            b"CCITTFaxDecode" | b"CCF" => done("tif", fax(doc, &data, &parms, w, h)),
            _ => None,
        };
    }
    if w == 0 || h == 0 || w.checked_mul(h)? > MOST / 4 {
        return None;
    }
    let mask = doc.get(dict, b"ImageMask").is_some_and(|v| v.starts_with(b"true"));
    let bits = if mask { 1 } else { int(b"BitsPerComponent") };
    if !matches!(bits, 1 | 2 | 4 | 8 | 16) {
        return None;
    }
    let space = if mask { Space::Gray } else { Space::read(doc, doc.get(dict, b"ColorSpace").unwrap_or(b"/DeviceGray"), 0) };
    let n = space.parts();
    let row = (w * n * bits).div_ceil(8);
    // Samples that are not in the file cost as much as others, and a hundred
    // bytes can claim millions of them.
    if !doc.spend(16 * (row * h).saturating_sub(data.len())) {
        return None;
    }
    // Decode arrays only ever turn a picture into its negative in practice.
    let flip = doc.get(dict, b"Decode").and_then(|a| lex::array(a).next().and_then(lex::num)).is_some_and(|v| v >= 1.0);
    let gray = matches!(space, Space::Gray | Space::Ink);
    let parts = if gray { 1 } else { 3 };
    let alpha = doc.get(dict, b"SMask").is_some().then(|| lex::get(dict, b"SMask")).flatten().and_then(|m| soft_mask(doc, m, w, h));
    let out_parts = parts + alpha.is_some() as usize;
    let mut out = Vec::with_capacity(w * h * out_parts);
    let mut s = vec![0f32; n];
    let top = ((1u32 << bits.min(16)) - 1) as f32;
    let indexed = matches!(space, Space::Table(..));
    for y in 0..h {
        let line = data.get(y * row..).unwrap_or(b"");
        for x in 0..w {
            for (k, s) in s.iter_mut().enumerate() {
                let i = x * n + k;
                let v = match bits {
                    8 => line.get(i).copied().unwrap_or(0) as u32,
                    16 => (line.get(2 * i).copied().unwrap_or(0) as u32) << 8 | line.get(2 * i + 1).copied().unwrap_or(0) as u32,
                    b => line.get(i * b / 8).copied().unwrap_or(0) as u32 >> (8 - b - i * b % 8) & ((1 << b) - 1),
                };
                *s = if indexed { v as f32 } else if flip { 1.0 - v as f32 / top } else { v as f32 / top };
            }
            let c = space.rgb(&s);
            out.extend_from_slice(&c[..parts]);
            if let Some(a) = &alpha {
                out.push(a[y * w + x]);
            }
        }
    }
    done("png", png(&out, w, h, out_parts))
}

/// Viewers take the inks of a CMYK JPEG with Adobe's mark as inverted; a PDF
/// says itself whether they are. Without the mark they are taken as they are.
fn plain_cmyk(mut b: Vec<u8>) -> Vec<u8> {
    let (mut i, mut mark, mut inks) = (2, None, 0);
    while i + 9 < b.len() && b[i] == 0xff {
        let n = 2 + u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
        match b[i + 1] {
            // The last byte tells how the colours are coded; 0: not at all.
            0xee if b[i + 4..].starts_with(b"Adobe") && b.get(i + 15) == Some(&0) => mark = Some(i..i + n),
            0xc0..=0xc2 => inks = b[i + 9],
            0xda => break,
            _ => {}
        }
        i += n;
    }
    if let Some(r) = mark.filter(|r| inks == 4 && r.end < b.len()) {
        b.drain(r);
    }
    b
}

/// The transparency of a picture, if it has the same size and is simple.
fn soft_mask(doc: &Doc, m: &[u8], w: usize, h: usize) -> Option<Vec<u8>> {
    let (d, data, codec) = doc.picture(lex::reference(m, 0)?.0)?;
    let int = |k: &[u8]| doc.get(d, k).and_then(lex::num).unwrap_or(0.0) as usize;
    (codec.is_none() && int(b"Width") == w && int(b"Height") == h && int(b"BitsPerComponent") == 8 && data.len() >= w * h).then_some(data)
}

enum Space {
    Gray,
    Rgb,
    Cmyk,
    /// One ink on white paper: 1 is full ink.
    Ink,
    /// Several inks, or anything else with that many parts.
    Inks(usize),
    Table(Vec<[u8; 3]>),
}

impl Space {
    fn read(doc: &Doc, v: &[u8], depth: usize) -> Space {
        let v = doc.resolve(v);
        if let Some(n) = lex::name(v) {
            return match n {
                b"DeviceRGB" | b"RGB" | b"CalRGB" => Space::Rgb,
                b"DeviceCMYK" | b"CMYK" => Space::Cmyk,
                _ => Space::Gray,
            };
        }
        let mut it = lex::array(v);
        let kind = it.next().map(|k| doc.resolve(k)).and_then(lex::name).unwrap_or(b"");
        match kind {
            b"ICCBased" => {
                let d = it.next().map_or(&b""[..], |s| doc.resolve(s));
                match doc.get(d, b"N").and_then(lex::num).map(|n| n as u32) {
                    Some(3) => Space::Rgb,
                    Some(4) => Space::Cmyk,
                    _ => Space::Gray,
                }
            }
            b"CalRGB" | b"Lab" | b"DeviceRGB" => Space::Rgb,
            b"DeviceCMYK" => Space::Cmyk,
            b"Separation" => Space::Ink,
            b"DeviceN" => match it.next().map_or(1, |a| lex::array(doc.resolve(a)).count()) {
                0 | 1 => Space::Ink,
                n => Space::Inks(n.min(32)),
            },
            b"Indexed" | b"I" if depth == 0 => {
                let base = it.next().map_or(Space::Rgb, |b| Space::read(doc, b, 1));
                let _ = it.next();
                let t = it.next().unwrap_or(b"");
                let mut bytes = Vec::new();
                match lex::reference(t, 0) {
                    Some((n, _)) if doc.stream(n, &mut bytes, 1 << 16).is_some() => {}
                    _ => {
                        let t = doc.resolve(t);
                        match t.first() {
                            Some(b'(') => {
                                lex::unescape(t, 0, &mut bytes);
                            }
                            Some(b'<') => lex::hex(&t[1..], &mut bytes),
                            _ => {}
                        }
                    }
                }
                let part = |c: &[u8]| base.rgb(&c.iter().map(|&b| b as f32 / 255.0).collect::<Vec<_>>());
                Space::Table(bytes.chunks_exact(base.parts()).map(part).collect())
            }
            _ => Space::Gray,
        }
    }

    fn parts(&self) -> usize {
        match self {
            Space::Rgb => 3,
            Space::Cmyk => 4,
            Space::Inks(n) => *n,
            _ => 1,
        }
    }

    fn rgb(&self, s: &[f32]) -> [u8; 3] {
        let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        match self {
            Space::Gray => [b(s[0]); 3],
            Space::Ink => [b(1.0 - s[0]); 3],
            Space::Rgb => [b(s[0]), b(s[1]), b(s[2])],
            Space::Cmyk => [0, 1, 2].map(|i| b((1.0 - s[i]) * (1.0 - s[3]))),
            Space::Inks(_) => [b(1.0 - s.iter().sum::<f32>().min(1.0)); 3],
            Space::Table(t) => t.get(s[0] as usize).copied().unwrap_or([0; 3]),
        }
    }
}

/// Fax data in the smallest TIFF file that holds it.
fn fax(doc: &Doc, data: &[u8], parms: &[u8], w: usize, h: usize) -> Vec<u8> {
    let int = |k: &[u8], d: i32| doc.get(parms, k).and_then(lex::num).map_or(d, |v| v as i32);
    let k = int(b"K", 0);
    let black1 = doc.get(parms, b"BlackIs1").is_some_and(|v| v.starts_with(b"true"));
    let w = int(b"Columns", if w > 0 { w as i32 } else { 1728 }) as u32;
    let entries: [(u16, u16, u32); 9] = [
        (256, 4, w),
        (257, 4, h as u32),
        (258, 3, 1),
        (259, 3, if k < 0 { 4 } else { 3 }),
        (262, 3, black1 as u32),
        (273, 4, 8 + 2 + 9 * 12 + 4),
        (278, 4, h as u32),
        (279, 4, data.len() as u32),
        (292, 4, (k > 0) as u32),
    ];
    let mut o = b"II*\0\x08\0\0\0".to_vec();
    o.extend((entries.len() as u16).to_le_bytes());
    for (tag, kind, v) in entries {
        o.extend(tag.to_le_bytes());
        o.extend(kind.to_le_bytes());
        o.extend(1u32.to_le_bytes());
        o.extend(v.to_le_bytes());
    }
    o.extend([0; 4]);
    o.extend(data);
    o
}

/// 8-bit samples as a PNG file; `n`: 1 grey, 2 grey + alpha, 3 RGB, 4 RGBA.
pub fn png(px: &[u8], w: usize, h: usize, n: usize) -> Vec<u8> {
    let row = w * n;
    let mut raw = Vec::with_capacity((row + 1) * h);
    let zero = vec![0u8; row];
    for y in 0..h {
        let cur = &px[y * row..(y + 1) * row];
        let up = if y > 0 { &px[(y - 1) * row..y * row] } else { &zero[..] };
        let left = |i: usize| if i >= n { cur[i - n] } else { 0 };
        // The filter whose result is closest to zero compresses best.
        let cost = |f: &dyn Fn(usize) -> u8| (0..row).map(|i| (f(i) as i8).unsigned_abs() as usize).sum::<usize>();
        let (none, sub, above) = (|i: usize| cur[i], |i: usize| cur[i].wrapping_sub(left(i)), |i: usize| cur[i].wrapping_sub(up[i]));
        let (a, b, c) = (cost(&none), cost(&sub), cost(&above));
        if a <= b && a <= c {
            raw.push(0);
            raw.extend_from_slice(cur);
        } else if b <= c {
            raw.push(1);
            raw.extend((0..row).map(sub));
        } else {
            raw.push(2);
            raw.extend((0..row).map(above));
        }
    }
    let mut o = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8; 4], body: &[u8]| {
        o.extend((body.len() as u32).to_be_bytes());
        let from = o.len();
        o.extend(kind);
        o.extend(body);
        let c = crc(&o[from..]);
        o.extend(c.to_be_bytes());
    };
    let mut head = Vec::new();
    head.extend((w as u32).to_be_bytes());
    head.extend((h as u32).to_be_bytes());
    head.extend([8, [0, 0, 4, 2, 6][n], 0, 0, 0]);
    chunk(b"IHDR", &head);
    chunk(b"IDAT", &zlib(&raw));
    chunk(b"IEND", b"");
    o
}

fn crc(b: &[u8]) -> u32 {
    static T: [u32; 256] = {
        let (mut t, mut i) = ([0; 256], 0);
        while i < 256 {
            let (mut c, mut k) = (i as u32, 0);
            while k < 8 {
                c = if c & 1 == 1 { 0xedb8_8320 ^ c >> 1 } else { c >> 1 };
                k += 1;
            }
            t[i] = c;
            i += 1;
        }
        t
    };
    !b.iter().fold(!0, |c, &x| T[((c ^ x as u32) & 255) as usize] ^ c >> 8)
}

/// Plain DEFLATE with the fixed code: small and quick rather than tight.
fn zlib(b: &[u8]) -> Vec<u8> {
    let mut o = vec![0x78, 0x01];
    let (mut acc, mut n) = (0u64, 0u32);
    let mut put = |o: &mut Vec<u8>, v: u32, bits: u32| {
        acc |= (v as u64) << n;
        n += bits;
        while n >= 8 {
            o.push(acc as u8);
            acc >>= 8;
            n -= 8;
        }
    };
    // Huffman codes go in with their first bit first.
    let rev = |v: u32, bits: u32| v.reverse_bits() >> (32 - bits);
    let sym = |s: u32| match s {
        0..=143 => (rev(0x30 + s, 8), 8),
        144..=255 => (rev(0x190 + s - 144, 9), 9),
        256..=279 => (rev(s - 256, 7), 7),
        _ => (rev(0xc0 + s - 280, 8), 8),
    };
    put(&mut o, 0b011, 3);
    let mut head = vec![u32::MAX; 1 << 15];
    let mut prev = vec![u32::MAX; b.len()];
    let hash = |i: usize| (u32::from_le_bytes([b[i], b[i + 1], b[i + 2], 0]).wrapping_mul(0x9e37_79b1) >> 17) as usize;
    let mut i = 0;
    while i < b.len() {
        let (mut best, mut dist) = (0, 0);
        if i + 3 <= b.len() {
            let h = hash(i);
            let mut c = head[h];
            let most = (b.len() - i).min(258);
            for _ in 0..16 {
                if c == u32::MAX || i - c as usize > 32768 {
                    break;
                }
                let p = c as usize;
                if best == 0 || b.get(p + best) == b.get(i + best) {
                    let l = (0..most).take_while(|&k| b[p + k] == b[i + k]).count();
                    if l > best {
                        (best, dist) = (l, i - p);
                        if l == most {
                            break;
                        }
                    }
                }
                c = prev[p];
            }
            prev[i] = head[h];
            head[h] = i as u32;
        }
        if best < 3 {
            let (v, n) = sym(b[i] as u32);
            put(&mut o, v, n);
            i += 1;
            continue;
        }
        // Length code, then distance code, each with its extra bits.
        let (code, extra, bits) = if best == 258 {
            (285, 0, 0)
        } else {
            let l = best as u32 - 3;
            if l < 8 { (257 + l, 0, 0) } else {
                let e = 29 - l.leading_zeros();
                (257 + (e << 2) + (l >> e), l & ((1 << e) - 1), e)
            }
        };
        let (v, n) = sym(code);
        put(&mut o, v, n);
        put(&mut o, extra, bits);
        let d = dist as u32 - 1;
        let (code, extra, bits) = if d < 4 { (d, 0, 0) } else {
            let e = 30 - d.leading_zeros();
            ((e << 1) + (d >> e), d & ((1 << e) - 1), e)
        };
        put(&mut o, rev(code, 5), 5);
        put(&mut o, extra, bits);
        for k in i + 1..(i + best).min(b.len().saturating_sub(2)) {
            let h = hash(k);
            prev[k] = head[h];
            head[h] = k as u32;
        }
        i += best;
    }
    let (v, n) = sym(256);
    put(&mut o, v, n);
    put(&mut o, 0, 7);
    let (mut x, mut y) = (1u32, 0u32);
    for c in b.chunks(5552) {
        for &c in c {
            x += c as u32;
            y += x;
        }
        x %= 65521;
        y %= 65521;
    }
    o.extend((y << 16 | x).to_be_bytes());
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_and_unpacks() {
        let mut s = 7u32;
        let mut noise = |n: usize, m: u32| -> Vec<u8> {
            (0..n)
                .map(|_| {
                    s = s.wrapping_mul(1_103_515_245).wrapping_add(12345);
                    (s >> 16) as u8 % m as u8
                })
                .collect()
        };
        for b in [vec![], vec![1], vec![0; 100_000], noise(70_000, 3), noise(70_000, 255), (0..=255).cycle().take(90_000).collect()] {
            let mut out = Vec::new();
            crate::inflate::Inflater::new().zlib(&zlib(&b), &mut out, usize::MAX, None).unwrap();
            assert!(out == b, "{} bytes", b.len());
        }
    }
}
