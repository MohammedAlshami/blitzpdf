//! Strings of composite fonts and strings in hex, straight from the source to
//! the output, and what vertical writing needs beyond a branch or two.

use super::{Interp, Run};
use crate::font::{pack, pack16, Codes, Font, LATE, LONG, TEXT, UNSET};
use crate::{lex, simd};

impl Interp<'_, '_> {
    /// The other writing mode begins: from here on `adv` counts along the
    /// other axis, so what it has gathered goes into the matrix.
    #[cold]
    pub(super) fn turn(&mut self) {
        self.note_end();
        let k = if self.vert { 2 } else { 0 };
        self.tm[4] += self.adv * self.tm[k];
        self.tm[5] += self.adv * self.tm[k + 1];
        self.adv = 0.0;
        self.tail = 0.0;
        self.vert = !self.vert;
        self.moved = true;
    }

    /// Writes the glyphs of the string at `i`, returns the index past it. For
    /// all strings but literal ones in simple fonts.
    #[inline(never)]
    pub(super) fn glyphs_wide(&mut self, f: &Font, b: &[u8], i: usize, end: usize, r: &mut Run) -> usize {
        match (&f.codes, b[i] == b'<') {
            (Some(c), _) => self.glyphs_cmap(f, c, b, i, end, r),
            (_, true) if f.wide => self.glyphs_hex::<4>(f, b, i, end, r),
            (_, true) => self.glyphs_hex::<2>(f, b, i, end, r),
            _ => self.glyphs_pairs(f, b, i, end, r),
        }
    }

    #[inline(always)]
    fn emit_cid(&mut self, f: &Font, h: u8, l: u8, left: usize, r: &mut Run) {
        let mut e = f.two[f.hi[h as usize] as usize][l as usize];
        if e & (0xff << 40 | LATE) == LONG << 40 | LATE {
            e |= (h as u64) << 8 | l as u64;
        }
        self.emit(f, e, left, r);
    }

    /// `<...>` with `D` digits per code. A last code that lacks digits has
    /// zeros there, but if a whole byte is missing it does not count.
    #[inline(always)]
    fn glyphs_hex<const D: usize>(&mut self, f: &Font, b: &[u8], mut i: usize, end: usize, r: &mut Run) -> usize {
        i += 1;
        // `make_room` left 6 bytes per remaining source byte plus 128; a code
        // takes at least 2 source bytes and at most 5 bytes of text.
        while i < end {
            // SAFETY: i < end, and `b` has PAD bytes after `end`. Those are
            // zeros, so no digit is found there.
            let (v, n) = unsafe { simd::hex32(b.as_ptr().add(i)) };
            let (left, n) = (end - i, n / D);
            for c in v.chunks_exact(D / 2).take(n) {
                match *c {
                    [h, l] => self.emit_cid(f, h, l, left, r),
                    [c] => {
                        self.emit(f, f.one[c as usize], left, r);
                        r.sp += (c == 32) as i32;
                    }
                    _ => {}
                }
            }
            i += n * D;
            if n * D == 32 {
                continue;
            }
            // The end, or something other than digits inside a code.
            let (mut code, mut k) = (0u32, 0);
            while k < D && i < end && b[i] != b'>' {
                if let Some(d) = (b[i] as char).to_digit(16) {
                    code = code << 4 | d;
                    k += 1;
                }
                i += 1;
            }
            if k == D || k == D - 1 {
                code <<= 4 * (D - k);
                if D == 4 {
                    self.emit_cid(f, (code >> 8) as u8, code as u8, left, r);
                } else {
                    self.emit(f, f.one[code as usize & 255], left, r);
                    r.sp += (code == 32) as i32;
                }
            }
            if k < D {
                return (i + 1).min(end);
            }
        }
        end
    }

    /// `(...)` with two bytes per code.
    fn glyphs_pairs(&mut self, f: &Font, b: &[u8], mut i: usize, end: usize, r: &mut Run) -> usize {
        i += 1;
        let mut depth = 0;
        while i < end {
            // SAFETY: i < end, and `b` has PAD bytes after `end`.
            let n = unsafe { simd::literal(b.as_ptr().add(i)) }.min(end - i) / 2;
            let left = end - i;
            for c in b[i..i + 2 * n].chunks_exact(2) {
                self.emit_cid(f, c[0], c[1], left, r);
            }
            i += 2 * n;
            if n == 16 {
                continue;
            }
            // A pair with something special in it.
            let (mut pair, mut k) = ([0; 2], 0);
            while k < 2 {
                if i >= end {
                    return end;
                }
                let mut c = b[i];
                i += 1;
                match c {
                    b')' if depth == 0 => return i,
                    b')' => depth -= 1,
                    b'(' => depth += 1,
                    b'\\' => {
                        let (v, j) = lex::escape(&b[..end], i);
                        i = j;
                        match v {
                            Some(v) => c = v,
                            None => continue,
                        }
                    }
                    _ => {}
                }
                pair[k] = c;
                k += 1;
            }
            self.emit_cid(f, pair[0], pair[1], left, r);
        }
        end
    }

    /// Any string of a font whose codes go through a CMap.
    fn glyphs_cmap(&mut self, f: &Font, m: &Codes, b: &[u8], mut i: usize, end: usize, r: &mut Run) -> usize {
        let mut s = std::mem::take(&mut self.sc.bytes);
        s.clear();
        if b[i] == b'<' {
            let e = lex::skip(&b[..end], i).max(i + 1);
            lex::hex(&b[i + 1..e], &mut s);
            i = e;
        } else {
            i = lex::unescape(&b[..end], i, &mut s);
        }
        if m.cmap.cost() > 0 && !self.doc.spend(m.cmap.cost() * s.len()) {
            s.clear();
        }
        let left = end - i.min(end) + s.len();
        self.sync(r);
        self.make_room(left);
        r.op = self.begin().op;
        let mut t = &s[..];
        while !t.is_empty() {
            let (n, code) = m.cmap.next(t);
            t = &t[n..];
            r.sp += (n == 1 && code == 32) as i32;
            let cid = m.cmap.cid(n, code);
            let mut e = f.two[f.hi[cid as usize >> 8] as usize][cid as usize & 255];
            let mut text = m.text(code);
            if text == UNSET && m.cmap.form != 0 {
                text = match m.cmap.char(n, code) {
                    0..=31 => 0,
                    u @ 32..=0xffff => pack16(u as u16),
                    u => pack(char::from_u32(u).unwrap_or('\u{fffd}').encode_utf8(&mut [0; 4]).as_bytes()),
                };
            } else if text == UNSET && cid == 0 {
                // Control characters are no text, anything else is unknown.
                text = if n == 1 && code < 32 { 0 } else { pack16(0xfffd) };
            }
            if text != UNSET {
                e = e & !TEXT | text;
            } else if e & (0xff << 40 | LATE) == LONG << 40 | LATE {
                e |= cid as u64;
            }
            self.emit(f, e, left, r);
        }
        self.sc.bytes = s;
        i
    }
}
