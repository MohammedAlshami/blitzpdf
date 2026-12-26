//! A small local page for trying the engine: `cargo run --release --bin serve`.
//! Listens on this machine only; files stay in memory and are never saved.
//!
//! `/extract`: one PDF in, plain text out. `/batch` and `/compare`: many PDFs,
//! as u32 count, count * u64 size, then the files (little endian).

use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const PAGE: &str = include_str!("serve.html");
/// Bytes of PDFs in memory at any time, over all requests.
const MAX: usize = 2 << 30;
static HELD: AtomicUsize = AtomicUsize::new(0);
/// Requests answered at the same time.
const OPEN: usize = 32;
static NOW: AtomicUsize = AtomicUsize::new(0);
/// Files in one request.
const FILES: usize = 100_000;
/// The page needs nothing from elsewhere, may not be framed by another site,
/// and could send nothing out even if something in a PDF got to run in it.
const POLICY: &str = "Content-Security-Policy: default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; \
    connect-src 'self'; img-src data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n\
    X-Frame-Options: DENY\r\nCross-Origin-Resource-Policy: same-origin\r\nReferrer-Policy: no-referrer\r\n";

/// Part of a common limit, given back when dropped.
struct Share(&'static AtomicUsize, usize);
impl Share {
    fn of(all: &'static AtomicUsize, n: usize, most: usize) -> Option<Share> {
        let old = all.fetch_add(n, Relaxed);
        let s = Share(all, n);
        (n <= most && old <= most - n).then_some(s)
    }
}
impl Drop for Share {
    fn drop(&mut self) {
        self.0.fetch_sub(self.1, Relaxed);
    }
}
/// PDFium is not thread-safe; this many processes served it best here.
const PDFIUM: u32 = 8;

type Got = (f64, Result<blitzpdf::Text, &'static str>);

fn extract(pdf: &[u8], threads: usize) -> Got {
    let t = Instant::now();
    let r = std::panic::catch_unwind(|| blitzpdf::extract(pdf, threads));
    (t.elapsed().as_secs_f64() * 1e3, r.unwrap_or(Err("the engine failed on this file: a bug")))
}

/// Extracts all files; returns the wall time in ms and each file's result.
fn batch(files: &[&[u8]], one_core: bool) -> (f64, Vec<Got>) {
    let t = Instant::now();
    let done: Vec<OnceLock<Got>> = files.iter().map(|_| OnceLock::new()).collect();
    let put = |k: usize, threads| {
        let _ = done[k].set(extract(files[k], threads));
    };
    if one_core {
        (0..files.len()).for_each(|k| put(k, 1));
    } else {
        // Files that make up much of the job get all cores, one after the
        // other. The rest: largest first, each on a core of its own.
        let total: usize = files.iter().map(|f| f.len()).sum();
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let (big, mut rest): (Vec<_>, Vec<_>) = (0..files.len()).partition(|&k| files[k].len() > total / (4 * cores));
        big.into_iter().for_each(|k| put(k, 0));
        rest.sort_by_key(|&k| std::cmp::Reverse(files[k].len()));
        let next = AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..cores.min(rest.len()) {
                s.spawn(|| {
                    while let Some(&k) = rest.get(next.fetch_add(1, Relaxed)) {
                        put(k, 1);
                    }
                });
            }
        });
    }
    let ms = t.elapsed().as_secs_f64() * 1e3;
    (ms, done.into_iter().map(|d| d.into_inner().unwrap_or((0.0, Err("not done")))).collect())
}

/// Takes the files of a `/batch` body apart.
fn split(body: &[u8]) -> Option<Vec<&[u8]>> {
    let n = u32::from_le_bytes(body.get(..4)?.try_into().ok()?) as usize;
    if n > FILES {
        return None;
    }
    let sizes = body.get(4..n.checked_mul(8)?.checked_add(4)?)?;
    let mut rest = &body[4 + sizes.len()..];
    let mut files = Vec::with_capacity(n);
    for s in sizes.chunks_exact(8) {
        let s = usize::try_from(u64::from_le_bytes(s.try_into().ok()?)).ok()?;
        files.push(rest.get(..s)?);
        rest = &rest[s..];
    }
    Some(files)
}

/// One line of JSON, then all texts end to end.
fn batch_reply(ms: f64, got: &[Got]) -> Vec<u8> {
    let mut j = format!("{{\"wall\":{ms:.3},\"files\":[");
    for (k, (ms, r)) in got.iter().enumerate() {
        let comma = if k > 0 { "," } else { "" };
        let _ = match r {
            Ok(t) => write!(j, "{comma}{{\"ms\":{ms:.3},\"pages\":{},\"bytes\":{}}}", t.pages, t.text.len()),
            // Our own messages: no quotes or backslashes in them.
            Err(e) => write!(j, "{comma}{{\"ms\":{ms:.3},\"pages\":0,\"bytes\":0,\"error\":\"{e}\"}}"),
        };
    }
    j.push_str("]}\n");
    let mut out = j.into_bytes();
    got.iter().filter_map(|g| g.1.as_ref().ok()).for_each(|t| out.extend_from_slice(t.text.as_bytes()));
    out
}

/// Runs PDFium (through Python) on the same files and scores the agreement.
fn compare(files: &[&[u8]], one_core: bool) -> std::io::Result<Vec<u8>> {
    let (_, got) = batch(files, false);
    let text = |k: usize| got[k].1.as_ref().map_or("", |t| &t.text[..]);
    let mut p = Command::new("python3")
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/race/pdfium_batch.py"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut w = p.stdin.take().unwrap();
    let mut head = Vec::new();
    head.extend_from_slice(&(if one_core { 1 } else { PDFIUM }).to_le_bytes());
    head.extend_from_slice(&(files.len() as u32).to_le_bytes());
    for (k, f) in files.iter().enumerate() {
        head.extend_from_slice(&(f.len() as u64).to_le_bytes());
        head.extend_from_slice(&(text(k).len() as u64).to_le_bytes());
    }
    // The script reads everything before it writes anything.
    let sent = (|| {
        w.write_all(&head)?;
        files.iter().try_for_each(|f| w.write_all(f))?;
        (0..files.len()).try_for_each(|k| w.write_all(text(k).as_bytes()))
    })();
    drop(w);
    let out = p.wait_with_output()?;
    sent?;
    if out.status.success() { Ok(out.stdout) } else { Err(std::io::Error::other("the script failed")) }
}

fn reply(s: &mut TcpStream, status: &str, kind: &str, extra: &str, body: &[u8]) -> std::io::Result<()> {
    write!(
        s,
        "HTTP/1.1 {status}\r\nContent-Type: {kind}; charset=utf-8\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n{POLICY}{extra}Connection: close\r\n\r\n",
        body.len()
    )?;
    s.write_all(body)
}

fn handle(mut s: TcpStream) -> std::io::Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(30)))?;
    s.set_write_timeout(Some(Duration::from_secs(30)))?;
    let busy = b"Too much to do at once. Try again in a moment.";
    let Some(_one) = Share::of(&NOW, 1, OPEN) else {
        return reply(&mut s, "503 Service Unavailable", "text/plain", "", busy);
    };
    let mut r = BufReader::new(s.try_clone()?);
    let mut head = Vec::new();
    // Request line and headers, 32 KB at most.
    let mut limited = (&mut r).take(32 << 10);
    while limited.read_until(b'\n', &mut head)? > 2 {}
    let head = String::from_utf8_lossy(&head).into_owned();
    let mut first = head.lines().next().unwrap_or("").split(' ');
    let (method, path) = (first.next().unwrap_or(""), first.next().unwrap_or(""));
    let header = |name: &str| {
        let l = head.lines().skip(1).find(|l| l.split(':').next().is_some_and(|k| k.eq_ignore_ascii_case(name)))?;
        Some(l.split_once(':')?.1.trim().to_owned())
    };
    let text = "text/plain";
    // Other web sites open in the same browser have no business here.
    let host = header("host").unwrap_or_default();
    let local = matches!(host.split(':').next(), Some("localhost" | "127.0.0.1"));
    if !local || header("origin").is_some_and(|o| o != format!("http://{host}")) {
        return reply(&mut s, "403 Forbidden", text, "", b"Only for this computer.");
    }
    let (route, query) = path.split_once('?').unwrap_or((path, ""));
    if (method, route) == ("GET", "/") {
        return reply(&mut s, "200 OK", "text/html", "", PAGE.as_bytes());
    }
    if method != "POST" || !matches!(route, "/extract" | "/batch" | "/compare") {
        return reply(&mut s, "404 Not Found", text, "", b"Not found");
    }
    let n = header("content-length").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
    if n == 0 || n > MAX {
        return reply(&mut s, "400 Bad Request", text, "", b"Send PDFs of up to 2 GB in total.");
    }
    let Some(_room) = Share::of(&HELD, n, MAX) else {
        return reply(&mut s, "503 Service Unavailable", text, "", busy);
    };
    if header("expect").is_some() {
        s.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
    }
    let mut body = Vec::new();
    r.take(n as u64).read_to_end(&mut body)?;
    let one_core = query == "threads=1";
    if route == "/extract" {
        let (ms, r) = extract(&body, one_core as usize);
        return match r {
            Ok(x) => {
                let extra = format!("X-Ms: {ms:.3}\r\nX-Pages: {}\r\n", x.pages);
                reply(&mut s, "200 OK", text, &extra, x.text.as_bytes())
            }
            Err(e) => reply(&mut s, "422 Unprocessable Content", text, "", e.as_bytes()),
        };
    }
    let Some(files) = split(&body).filter(|f| !f.is_empty()) else {
        return reply(&mut s, "400 Bad Request", text, "", b"The upload was cut short.");
    };
    if route == "/batch" {
        let (ms, got) = batch(&files, one_core);
        return reply(&mut s, "200 OK", "application/octet-stream", "", &batch_reply(ms, &got));
    }
    match compare(&files, one_core) {
        Ok(j) => reply(&mut s, "200 OK", "application/json", "", &j),
        Err(_) => {
            let why = b"PDFium could not run. It needs: pip install pypdfium2 pymupdf rapidfuzz";
            reply(&mut s, "500 Internal Server Error", text, "", why)
        }
    }
}

fn main() {
    let port = std::env::args().nth(1).and_then(|p| p.parse::<u16>().ok()).unwrap_or(4100);
    let l = match TcpListener::bind(("127.0.0.1", port)) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("Cannot use port {port}: {e}. Try another one: serve 4200");
            std::process::exit(1);
        }
    };
    println!("Open http://localhost:{port}");
    for s in l.incoming().flatten() {
        std::thread::spawn(move || {
            let _ = handle(s);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The answer to a request, as text.
    fn ask(request: &[u8]) -> String {
        let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let mut c = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        c.write_all(request).unwrap();
        c.shutdown(std::net::Shutdown::Write).unwrap();
        handle(l.accept().unwrap().0).unwrap();
        let mut b = Vec::new();
        c.read_to_end(&mut b).unwrap();
        String::from_utf8_lossy(&b).into_owned()
    }

    #[test]
    fn only_this_computer() {
        for (head, ok) in [
            ("Host: localhost:4100", true),
            ("Host: 127.0.0.1:4100\r\nOrigin: http://127.0.0.1:4100", true),
            // Another name that leads here (DNS rebinding), and none at all.
            ("Host: evil.example:4100", false),
            ("Host: localhost.evil.example", false),
            ("X: y", false),
            // Another site, or another server on this computer.
            ("Host: localhost:4100\r\nOrigin: http://evil.example", false),
            ("Host: localhost:4100\r\nOrigin: http://localhost:3000", false),
            ("Host: localhost:4100\r\nOrigin: null", false),
        ] {
            let a = ask(format!("GET / HTTP/1.1\r\n{head}\r\n\r\n").as_bytes());
            assert_eq!(a.starts_with("HTTP/1.1 200"), ok, "{head}");
            assert!(ok || a.starts_with("HTTP/1.1 403"), "{head}");
            assert!(a.contains("frame-ancestors 'none'") && a.contains("nosniff"));
        }
    }

    #[test]
    fn limits() {
        let post = |n: &str, body: &[u8]| ask(&[format!("POST /batch HTTP/1.1\r\nHost: localhost\r\nContent-Length: {n}\r\n\r\n").as_bytes(), body].concat());
        for n in ["0", "-1", "x", "99999999999999999999", "3000000000"] {
            assert!(post(n, b"").starts_with("HTTP/1.1 400"), "{n}");
        }
        // Fewer files than promised, sizes beyond the end, too many files.
        for body in [&b"\x01"[..], b"\x02\0\0\0\x01\0\0\0\0\0\0\0a", b"\x01\0\0\0\xff\xff\xff\xff\xff\xff\xff\xffa", b"\xff\xff\xff\xffa"] {
            assert!(post(&body.len().to_string(), body).starts_with("HTTP/1.1 400"));
        }
        assert!(split(&[&(FILES as u32 + 1).to_le_bytes()[..], &vec![0; 8 * FILES + 8]].concat()).is_none());
        let full = Share::of(&HELD, MAX - 5, MAX).unwrap();
        assert!(post("9", b"").starts_with("HTTP/1.1 503"));
        drop(full);
        assert!(post("9", b"").starts_with("HTTP/1.1 400"));
        assert_eq!(HELD.load(Relaxed), 0);
    }
}
