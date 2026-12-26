//! Tells from its shape what a glyph is: a very small network (127,000
//! weights, 8 bits each) trained by tools/glyphs on fonts that say what their
//! glyphs mean. Used where a file does not say it, or says something else than
//! it draws.

use crate::doc::Doc;
use crate::layout::{Char, FontInfo, Page};
use crate::outline::{picture, Program, EXTRA, SIDE};
use std::collections::HashMap;
use std::sync::OnceLock;

struct Net {
    classes: Vec<char>,
    /// Weights and biases of three convolutions and two full layers.
    w: Vec<Vec<f32>>,
}

const CHANNELS: [usize; 4] = [1, 16, 32, 48];
const HIDDEN: usize = 160;

fn net() -> &'static Net {
    static NET: OnceLock<Net> = OnceLock::new();
    NET.get_or_init(|| {
        let b = include_bytes!("../data/shape.bin");
        let u32_at = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        let n = u16::from_le_bytes([b[0], b[1]]) as usize;
        let classes = (0..n).map(|k| char::from_u32(u32_at(2 + 4 * k)).unwrap_or('\u{fffd}')).collect();
        let (mut i, mut w) = (2 + 4 * n, Vec::new());
        while i < b.len() {
            let (scale, len) = (f32::from_bits(u32_at(i)), u32_at(i + 4) as usize);
            w.push(b[i + 8..i + 8 + len].iter().map(|&v| v as i8 as f32 * scale).collect());
            i += 8 + len;
        }
        Net { classes, w }
    })
}

/// A 3x3 convolution with step 2 and one cell of margin, then max(0, x).
fn conv(x: &[f32], side: usize, from: usize, to: usize, w: &[f32], bias: &[f32]) -> Vec<f32> {
    let half = side / 2;
    let mut out = vec![0f32; to * half * half];
    for t in 0..to {
        let plane = &mut out[t * half * half..(t + 1) * half * half];
        plane.fill(bias[t]);
        for f in 0..from {
            let k = &w[(t * from + f) * 9..][..9];
            let src = &x[f * side * side..][..side * side];
            for (oy, row) in plane.chunks_exact_mut(half).enumerate() {
                for (ky, k) in k.chunks_exact(3).enumerate() {
                    let y = 2 * oy + ky;
                    if y == 0 || y > side {
                        continue;
                    }
                    let line = &src[(y - 1) * side..][..side];
                    row[0] += k[1] * line[0] + k[2] * line[1];
                    for (ox, o) in row.iter_mut().enumerate().skip(1) {
                        let l = &line[2 * ox - 1..2 * ox + 2];
                        *o += k[0] * l[0] + k[1] * l[1] + k[2] * l[2];
                    }
                }
            }
        }
        plane.iter_mut().for_each(|v| *v = v.max(0.0));
    }
    out
}

fn full(x: &[f32], w: &[f32], bias: &[f32]) -> Vec<f32> {
    bias.iter().zip(w.chunks_exact(x.len())).map(|(b, w)| b + w.iter().zip(x).map(|(w, x)| w * x).sum::<f32>()).collect()
}

/// Probability of every class for a `picture`.
fn guess(p: &[f32]) -> Vec<f32> {
    let n = net();
    let mut x = p[..SIDE * SIDE].to_vec();
    let mut side = SIDE;
    for l in 0..3 {
        x = conv(&x, side, CHANNELS[l], CHANNELS[l + 1], &n.w[2 * l], &n.w[2 * l + 1]);
        side /= 2;
    }
    x.extend(p[SIDE * SIDE..][..EXTRA].iter().map(|v| v.clamp(-2.0, 2.0) * 4.0));
    let mut h = full(&x, &n.w[6], &n.w[7]);
    debug_assert_eq!(h.len(), HIDDEN);
    h.iter_mut().for_each(|v| *v = v.max(0.0));
    let mut o = full(&h, &n.w[8], &n.w[9]);
    let top = o.iter().copied().fold(f32::MIN, f32::max);
    o.iter_mut().for_each(|v| *v = (*v - top).exp());
    let sum: f32 = o.iter().sum();
    o.iter_mut().for_each(|v| *v /= sum);
    o
}

/// Characters that look the same in many fonts: no reason to doubt the file.
fn alike(a: char, b: char) -> bool {
    const SETS: [&str; 11] = ["Il1|/i!ıf", "O0oΟοQ°◦", "-–—−_¯‑", "'’′`‘´,", "\"”“″", ".·•∙:", "xX×χ", "([{<⟨〈", ")]}>⟩〉", "βß", "∼˜~"];
    let low = |c: char| c.to_lowercase().next().unwrap_or(c);
    low(a) == low(b) || SETS.iter().any(|s| s.contains(a) && s.contains(b))
}

fn unknown(c: char) -> bool {
    c == '\u{fffd}' || c.is_control() || ('\u{e000}'..='\u{f8ff}').contains(&c)
}

type Glyph = (u16, char, f32);
type Fix = ((u16, u16), char);

fn match_all(glyphs: &[Glyph], one: &dyn Fn(&Glyph) -> Option<Fix>) -> Vec<Fix> {
    if glyphs.len() > 24 {
        let mut letters: Vec<&Glyph> = glyphs.iter().filter(|g| g.1.is_ascii_graphic()).collect();
        letters.sort_by_key(|g| g.0);
        let sample: Vec<&Glyph> = letters.iter().step_by((letters.len() / 8).max(1)).take(8).copied().collect();
        let wrong = sample.iter().filter(|g| one(g).is_some()).count();
        if wrong * 2 < sample.len().max(4) {
            return glyphs.iter().filter(|g| unknown(g.1)).filter_map(one).collect();
        }
    }
    glyphs.iter().filter_map(one).collect()
}

/// Names the glyphs nobody named, and corrects those that are drawn as
/// something else than they claim to be.
pub(crate) fn repair(doc: &Doc, pages: &mut [Page], fonts: &[FontInfo]) {
    // (font, code) -> what it claims, its width in ems, where it is used
    let mut used: HashMap<(u16, u16), (char, f32)> = HashMap::new();
    let mut last = None;
    for c in pages.iter().flat_map(|p| &p.chars) {
        if last != Some((c.font, c.code)) {
            last = Some((c.font, c.code));
            used.entry((c.font, c.code)).or_insert((c.ch, (c.x1 - c.x0) / c.size.max(0.01)));
        }
    }
    let mut by_font: HashMap<u16, Vec<(u16, char, f32)>> = HashMap::new();
    for ((f, code), (ch, w)) in used {
        by_font.entry(f).or_default().push((code, ch, w));
    }
    // Small fonts with a few signs are where files go wrong: those are checked
    // as a whole. Of a text font a sample does, unless that is wrong too: then
    // the whole font is in cipher.
    let jobs: Vec<(u16, Vec<(u16, char, f32)>)> = by_font
        .into_iter()
        .filter(|(f, _)| fonts[*f as usize].object != 0 && !fonts[*f as usize].type3)
        .collect();
    let look = |(f, glyphs): &(u16, Vec<(u16, char, f32)>)| -> Vec<((u16, u16), char)> {
        let Some(p) = Program::load(doc, doc.obj(fonts[*f as usize].object)) else { return Vec::new() };
        let one = |&(code, claims, w): &(u16, char, f32)| {
            // About 0.1 ms, and a file may have thousands of fonts that all
            // show thousands of codes.
            doc.spend(1 << 14).then_some(())?;
            let drawn = p.glyph(code)?;
            doc.spend(16 * drawn.iter().map(Vec::len).sum::<usize>());
            let px = picture(&drawn, w)?;
            let g = guess(&px);
            let (k, &sure) = g.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))?;
            let seen = net().classes[k];
            // Sure of a dash, if not of which: that counts together.
            let kin: f32 = net().classes.iter().zip(&g).filter(|(c, _)| **c == seen || alike(**c, seen)).map(|x| x.1).sum();
            if std::env::var_os("ROMAPDF_SHAPES").is_some() {
                eprintln!("{} {code:x} claims {claims:?} looks {seen:?} {sure:.3} kin {kin:.3} said {:?}", fonts[*f as usize].name, net().classes.iter().position(|&c| c == claims).map(|k| g[k]));
            }
            let new = if unknown(claims) {
                sure > 0.5
            } else {
                let said = net().classes.iter().position(|&c| c == claims);
                match said {
                    Some(k) => kin > 0.9 && sure > 0.4 && g[k] < 0.003 && !alike(claims, seen),
                    // A sign it never learned: only the Latin ones, which are
                    // what a wrong encoding makes of others.
                    None => sure > 0.95 && ('\u{a1}'..='\u{ff}').contains(&claims) && !alike(claims, seen) && !claims.is_alphabetic(),
                }
            };
            new.then_some(((*f, code), seen))
        };
        let mut out = match_all(glyphs, &one);
        // Many fonts keep their glyphs in the order of ASCII. Where most do,
        // that tells 1 from l and O from 0, which the shape does not.
        let shift = |((_, code), ch): &((u16, u16), char)| *ch as i32 - *code as i32;
        let mut n: HashMap<i32, usize> = HashMap::new();
        out.iter().filter(|x| x.1.is_ascii_graphic()).for_each(|x| *n.entry(shift(x)).or_insert(0) += 1);
        if let Some((&d, _)) = n.iter().max_by_key(|x| x.1).filter(|x| *x.1 >= 3 && *x.1 * 2 > out.len()) {
            for ((_, code), ch) in &mut out {
                if let Some(c) = u8::try_from(*code as i32 + d).ok().map(|c| c as char).filter(|c| c.is_ascii_graphic() && alike(*ch, *c)) {
                    *ch = c;
                }
            }
        }
        out
    };
    let cores = if cfg!(target_family = "wasm") { 1 } else { std::thread::available_parallelism().map_or(1, |n| n.get()).min(8) };
    let total: usize = jobs.iter().map(|j| j.1.len()).sum();
    let found: HashMap<(u16, u16), char> = if cores == 1 || total < 24 {
        jobs.iter().flat_map(look).collect()
    } else {
        let next = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|s| {
            let work = || {
                let mut out = Vec::new();
                while let Some(j) = jobs.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    out.extend(look(j));
                }
                out
            };
            let t: Vec<_> = (0..cores.min(jobs.len())).map(|_| s.spawn(work)).collect();
            t.into_iter().flat_map(|t| t.join().unwrap_or_default()).collect()
        })
    };
    if found.is_empty() {
        return;
    }
    let fix = |c: &mut Char| {
        if let Some(&ch) = found.get(&(c.font, c.code)) {
            c.ch = ch;
            c.guessed = true;
        }
    };
    pages.iter_mut().flat_map(|p| &mut p.chars).for_each(fix);
}
