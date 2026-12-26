<h1 align="center">blitzpdf</h1>

<p align="center"><b>A very fast PDF text extractor, written from scratch in Rust with zero dependencies.</b></p>

<p align="center">
  <a href="https://github.com/MohammedAlshami/blitzpdf/actions/workflows/ci.yml"><img src="https://github.com/MohammedAlshami/blitzpdf/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-black" alt="MIT license"></a>
  <img src="https://img.shields.io/badge/dependencies-0-black" alt="Zero dependencies">
</p>

<p align="center">
  <a href="#quick-start">Quick start</a> ·
  <a href="#benchmarks">Benchmarks</a> ·
  <a href="#how-it-works">How it works</a> ·
  <a href="#limits">Limits</a> ·
  <a href="CONTRIBUTING.md">Contributing</a>
</p>

---

A 1,617-page PDF in **8 ms** on all cores, or 51 ms on one. No PDFium, no MuPDF, no C libraries and no crates: the
decompressor, decryption, font decoder and page reader are all in this repository.

> [!WARNING]
> **Early software.** Do not use it on PDFs from people you do not trust yet: specially made files can still crash or hang it.

## Quick start

### Python

```bash
pip install blitzpdf --find-links https://github.com/MohammedAlshami/blitzpdf/releases/expanded_assets/v0.3.0
```

```python
import blitzpdf
doc = blitzpdf.extract("paper.pdf")          # a path, bytes, or an open file
print(doc.page_count, doc.text)
results = blitzpdf.extract_many(["a.pdf", "b.pdf"])   # many files, all cores
```

Ready for Linux (x86-64 and ARM), macOS and Windows, Python 3.9 or newer. More in [bindings/python](bindings/python/README.md).

### Node.js, Next.js and the browser

```bash
npm install https://github.com/MohammedAlshami/blitzpdf/releases/download/v0.3.0/blitzpdf-0.3.0.tgz
```

```js
import { extract } from "blitzpdf";
const { text, pages } = await extract(await readFile("paper.pdf"));   // or a File from a form
```

It is WebAssembly: nothing to compile, and it runs in route handlers and in client components. More, with a complete Next.js example,
in [bindings/npm](bindings/npm/README.md).

### The program

You need [Rust](https://rustup.rs) and an x86-64 CPU with AVX2 (most since 2013). For other processors see below.

```bash
git clone https://github.com/MohammedAlshami/blitzpdf
cd blitzpdf
cargo build --release

target/release/blitzpdf file.pdf > file.txt     # pages are separated by form feeds
target/release/blitzpdf file.pdf -t 1           # use one thread
target/release/blitzpdf file.pdf --bench 20     # best and median time in ms
target/release/blitzpdf file.pdf --tables       # tables, tab-separated, with their captions
target/release/blitzpdf file.pdf --images out/  # pictures as JPEG, JPEG 2000, PNG or TIFF files
target/release/blitzpdf --batch out/ *.pdf       # many files at once, one .txt each
```

On an older x86-64 CPU, build with `RUSTFLAGS="-C target-cpu=x86-64" cargo build --release`; on ARM, with `RUSTFLAGS= cargo build
--release`. It works, but takes about 2 to 3 times as long.

### As a Rust library

```toml
[dependencies]
blitzpdf = { git = "https://github.com/MohammedAlshami/blitzpdf" }
```

```rust
let pdf = std::fs::read("file.pdf")?;
let doc = blitzpdf::extract(&pdf, 0)?;      // 0 = pick the number of threads
for page in doc.text.split('\x0c') {
    println!("{page}");
}
```

For more than the text, `blitzpdf::layout::layout` gives every character with its place, size, font and colour, and the lines,
boxes, pictures, links, bookmarks and structure tags of each page. `blitzpdf::table::all` turns that into tables with rows and cells.

Your own project must switch on the fast code, or it runs 2 to 3 times slower: put this into its `.cargo/config.toml`.

```toml
[build]
rustflags = ["-C", "target-cpu=x86-64-v3"]
```

### In the browser

```bash
cargo run --release --bin serve             # then open http://localhost:4100
```

Drop in one PDF or a whole folder, read the text, and compare speed and text with PDFium. It only listens on your own computer.

<img src="docs/images/test-page.png" alt="The test page: two PDFs read in 2 ms, 27 times faster than PDFium, with 99.98% matching characters" width="720">

## Benchmarks

AMD Ryzen 7 4800H (8 cores), Linux, against PDFium 5.15.2. Times in ms, lower is better.

| PDF | Pages | PDFium | blitzpdf, 1 core | | blitzpdf, all cores | |
|---|--:|--:|--:|--:|--:|--:|
| LaTeX source book | 1,617 | 2,120 | **51.4** | 41× | **8.2** | 259× |
| PDF specification (encrypted) | 756 | 1,089 | **42.6** | 26× | **5.6** | 196× |
| Paper with heavy drawings | 22 | 355 | **9.3** | 38× | **3.7** | 97× |
| German maths book | 117 | 172 | **9.3** | 18× | **3.3** | 52× |
| Short paper | 8 | 14.8 | **0.46** | 33× | **0.26** | 56× |

**Is the text right?** On 100 PDFs (mostly research papers), 99.85% of the characters match PDFium, in the same order.

Please read these numbers fairly:
- **One core is the engine comparison.** PDFium cannot use several threads on one document.
- PDFium was called from Python through its C functions. Times are taken inside a running process, so they leave out program start.
- The computer was running other work. Differences of a few percent mean nothing.
- Most test files are research papers and manuals. Other kinds of PDF may behave differently.

Method, memory use and more: [docs/RESULTS.md](docs/RESULTS.md). To repeat it: [CONTRIBUTING.md](CONTRIBUTING.md#measuring).

## How it works

Most PDF engines are built to *draw* pages. This one only wants the text, so it does as little as possible:

- **Jump, do not read.** SIMD code leaps to the next command that can affect text. Colours and shapes are never looked at.
- **Read backwards.** In a PDF the numbers come before the command, so they are read only once the command turns out to matter.
- **Bet first.** Text is written out before the command that shows it has been seen, and taken back if the bet was wrong.
- **Decompress and read together.** Data is used while it is still in the CPU's cache.
- **Compile fonts.** Each font becomes one flat table from character code to text and width.

The full tour is in [docs/DESIGN.md](docs/DESIGN.md). Ideas that failed, with numbers, are in [docs/EXPERIMENTS.md](docs/EXPERIMENTS.md).

## Limits

| | |
|---|---|
| Scanned PDFs | No text comes out. That needs OCR, which is not planned |
| Files that need a password | Not supported: they give a clear error |
| Arabic and Hebrew | Put in reading order. Right in most files we know the text of, but vowel marks and Nastaliq script (Urdu) still have errors. Arabic stored as ready-shaped letters keeps those letter forms |
| Tables | Only those with a caption ("Table 3 ..."), in English |
| Headings, Markdown | Not produced |
| ARM, macOS, Windows | Tested on every change, but not as fast on ARM, which has no hand-written vector code yet |

See [ROADMAP.md](ROADMAP.md) for what comes next.

## Contributing

Bug reports, odd PDFs and pull requests are welcome. Start with [CONTRIBUTING.md](CONTRIBUTING.md). Report crashes that could be a
security problem [in private](SECURITY.md).

## License

[MIT](LICENSE). Encoding tables come from Adobe and Unicode data: see [THIRD_PARTY.md](THIRD_PARTY.md).
