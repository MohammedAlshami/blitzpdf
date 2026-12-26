//! The C interface behind the Python and npm packages.
//!
//! A call gives a `Reply`, which is asked with `romapdf_*` and given back with
//! `romapdf_free`. Nothing here panics into the caller.

use std::panic::{catch_unwind, AssertUnwindSafe};

/// What came of a call: a text (or JSON), or the reason why there is none.
pub struct Reply {
    data: String,
    pages: usize,
    ok: bool,
}

/// Plain text; pages are separated by form feeds.
const TEXT: u32 = 0;
/// The tables of all pages as JSON.
const TABLES: u32 = 1;

fn read(data: &[u8], what: u32, threads: usize) -> Reply {
    let fail = |e: String| Reply { data: e, pages: 0, ok: false };
    let work = || match what {
        TEXT => romapdf::extract(data, threads).map(|t| Reply { data: t.text, pages: t.pages, ok: true }),
        TABLES => romapdf::layout::layout(data, threads).map(|l| Reply { data: tables(&l.pages), pages: l.pages.len(), ok: true }),
        _ => Err("unknown request"),
    };
    match catch_unwind(AssertUnwindSafe(work)) {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => fail(e.to_string()),
        Err(_) => fail("internal error".to_string()),
    }
}

fn quote(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 32 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn tables(pages: &[romapdf::layout::Page]) -> String {
    let mut o = String::from("[");
    let number = |v: f32| if v.is_finite() { v } else { 0.0 };
    for (n, t) in romapdf::table::all(pages).iter().enumerate().flat_map(|(n, p)| p.iter().map(move |t| (n, t))) {
        if o.len() > 1 {
            o.push(',');
        }
        o.push_str(&format!("{{\"page\":{},\"label\":", n + 1));
        quote(&mut o, &t.label);
        o.push_str(",\"caption\":");
        quote(&mut o, &t.caption);
        let b = t.bbox.map(number);
        o.push_str(&format!(",\"bbox\":[{},{},{},{}],\"header\":{},\"rows\":[", b[0], b[1], b[2], b[3], t.header));
        for (i, row) in t.grid().iter().enumerate() {
            o.push_str(if i > 0 { ",[" } else { "[" });
            for (k, c) in row.iter().enumerate() {
                if k > 0 {
                    o.push(',');
                }
                quote(&mut o, c);
            }
            o.push(']');
        }
        o.push_str("]}");
    }
    o.push(']');
    o
}

/// SAFETY: `data` must point to `len` readable bytes (or `len` is 0) that do
/// not change during the call.
#[no_mangle]
pub unsafe extern "C" fn romapdf_read(data: *const u8, len: usize, what: u32, threads: usize) -> *mut Reply {
    let data = if len == 0 || data.is_null() { &[] } else { std::slice::from_raw_parts(data, len) };
    Box::into_raw(Box::new(read(data, what, threads)))
}

/// SAFETY, here and below: `r` came from `romapdf_read` or is the one lent to the
/// callback of `romapdf_many`, and was not given back yet.
#[no_mangle]
pub unsafe extern "C" fn romapdf_ok(r: *const Reply) -> u32 {
    (&*r).ok as u32
}
#[no_mangle]
pub unsafe extern "C" fn romapdf_data(r: *const Reply) -> *const u8 {
    (&*r).data.as_ptr()
}
#[no_mangle]
pub unsafe extern "C" fn romapdf_len(r: *const Reply) -> usize {
    (&*r).data.len()
}
#[no_mangle]
pub unsafe extern "C" fn romapdf_pages(r: *const Reply) -> usize {
    (&*r).pages
}
#[no_mangle]
pub unsafe extern "C" fn romapdf_free(r: *mut Reply) {
    if !r.is_null() {
        drop(Box::from_raw(r));
    }
}

/// Reads many files with one pool of threads. `paths` holds the UTF-8 paths,
/// each ended by a zero byte. `done(k, reply)` is called once for each, from any
/// thread; the reply is only lent.
/// SAFETY: `paths` must point to `len` readable bytes.
#[cfg(not(target_family = "wasm"))]
#[no_mangle]
pub unsafe extern "C" fn romapdf_many(paths: *const u8, len: usize, threads: usize, done: extern "C" fn(usize, *const Reply)) {
    let paths = if len == 0 { &[] } else { std::slice::from_raw_parts(paths, len) };
    let paths: Vec<&str> = paths.split(|&b| b == 0).map(|p| std::str::from_utf8(p).unwrap_or("")).collect();
    let paths = &paths[..paths.len() - 1]; // behind the last zero
    let sizes: Vec<u64> = paths.iter().map(|p| std::fs::metadata(p).map_or(0, |m| m.len())).collect();
    let _ = catch_unwind(AssertUnwindSafe(|| {
        romapdf::extract_many(
            &sizes,
            threads,
            |k| std::fs::read(paths[k]),
            |k, r| {
                let r = r.and_then(|t| {
                    let mut b = Vec::new();
                    t.write_to(&mut b).map_err(|e| e.to_string())?;
                    let data = String::from_utf8(b).map_err(|e| e.to_string())?;
                    Ok(Reply { data, pages: t.pages(), ok: true })
                });
                done(k, &r.unwrap_or_else(|e| Reply { data: e, pages: 0, ok: false }));
            },
        )
    }));
}

/// Can this processor run the fast build (x86-64-v3)?
#[no_mangle]
pub extern "C" fn romapdf_fast() -> u32 {
    #[cfg(target_arch = "x86_64")]
    {
        (is_x86_feature_detected!("avx2")
            && is_x86_feature_detected!("bmi1")
            && is_x86_feature_detected!("bmi2")
            && is_x86_feature_detected!("fma")
            && is_x86_feature_detected!("f16c")
            && is_x86_feature_detected!("lzcnt")
            && is_x86_feature_detected!("movbe")) as u32
    }
    #[cfg(not(target_arch = "x86_64"))]
    0
}

/// Memory for the caller to put a file in (WebAssembly).
#[no_mangle]
pub extern "C" fn romapdf_alloc(len: usize) -> *mut u8 {
    let mut v: Vec<u8> = Vec::new();
    if v.try_reserve_exact(len.max(1)).is_err() {
        return std::ptr::null_mut();
    }
    std::mem::ManuallyDrop::new(v).as_mut_ptr()
}
/// SAFETY: `p` came from `romapdf_alloc(len)`.
#[no_mangle]
pub unsafe extern "C" fn romapdf_release(p: *mut u8, len: usize) {
    drop(Vec::from_raw_parts(p, 0, len.max(1)));
}
