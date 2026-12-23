# Results

Machine: AMD Ryzen 7 4800H (Zen 2, 8 cores / 16 threads), 15 GB RAM, Linux 6.8, governor `powersave`. rustc 1.98.1.
**The machine was never quiet** (other jobs ran beside it), so treat differences under 3% as noise.

## Speed against PDFium 5.15.2 (ms, build `v12`)
| PDF | pages | PDFium | ours, 1 thread | | ours, auto threads | |
|---|--:|--:|--:|--:|--:|--:|
| source2e | 1617 | 2120 | 51.4 | 41x | 8.2 | 259x |
| pdfspec (RC4 encrypted) | 756 | 1089 | 42.6 | 26x | 5.6 | 196x |
| 2201.00214 (drawings) | 22 | 355 | 9.3 | 38x | 3.7 | 97x |
| geotopo | 117 | 172 | 9.3 | 18x | 3.3 | 52x |
| 1601.03642 | 8 | 14.8 | 0.46 | 33x | 0.26 | 56x |

- PDFium: called from Python through raw C calls, one bulk copy per page, best of 3. Ours: in process, best of many.
- **The 1-thread column is the engine comparison.** PDFium cannot use threads on one document.
- In-process times leave out process start. A cold run of the 8-page paper takes ~1.9 ms, or ~1.45 with the start-up patches.
- `src/` today = `v12` + the lost-page fix. The fix was not timed separately; it only changes a rare path.

## Against pdfboss 2.17 (calls itself the fastest measured)
Older build `v6`, same compiler flags, in process: **10.5x** faster on 1 core, **7.2x** on all cores (geometric mean of 9 files).
pdfboss also does layout work, so it is not a pure engine comparison. Not yet repeated with the current build.

## Accuracy (9 race files)
char% = same characters in the same order, ignoring white space. word% = same words per page, so it shows spacing quality.
- char% against PDFium: 99.3 to 100. word%: 87.0 (geotopo) to 99.7.
- MuPDF and PDFium do not agree with each other fully either: word% 82 to 99.6 on the same files.
- With accuracy patches that are not merged yet, on 400 papers: word% against PDFium 97.24 -> 97.76, against MuPDF 98.35 -> 98.89.

## Memory (peak RSS, build `v12`, a first rough reading)
| PDF | ours, auto threads | PDFium minus ~49 MB of Python |
|---|--:|--:|
| source2e | 24.6 MB | ~54 MB |
| pdfspec | 13.4 MB | ~26 MB |
| 2201.00214 | < 10 MB | ~48 MB |

The script could not read below ~10 MB. With a better tool, our own memory without the mapped
file, 1 thread (prototype, not merged):

| PDF | today | freeing object streams | and `--stream` |
|---|--:|--:|--:|
| source2e | 15.8 MB | 7.3 MB | 3.4 MB |
| pdfspec | 2.8 MB | 2.8 MB | 0.8 MB |

With 16 threads there is little or no gain.

## Batch: 50 PDFs, 3,422 pages (prototype, not merged)
Warm disk cache, median, output not written unless stated. 

| | ours | PDFium | |
|---|--:|--:|--:|
| one pinned core | 265 ms | 6,911 ms | 26x |
| all cores, best setup of each (8 threads / 8 processes, 32-page chunks) | 36.8 ms | 1,712 ms | 47x |
| whole program, output written, 8 threads / processes | 65.9 ms | 3,313 ms | 50x |
| peak memory at 16 threads / processes | 117 MB | 686 MB | |

- Text against PDFium: 97.3% of words, 99.2% of characters, no file failed on either side.
- These ratios need the fix for one page with 19,788 objects (a prototype). **Today's `src/` takes ~3 s on that page**,
  and there PDFium on 8 or more processes wins the batch.
- Still lost: primes and some math symbols in TeX files; wrong case of small-caps headings in one file.

## The lost-page bug (fixed 2026-12-23)
With several threads, a content-heavy page in a document of more than 64 pages could be **silently missing**. It came with the
new threading code. Seen in 2 of 1500 default runs on geotopo on a busy machine, 26 of 1500 with 40 threads.
Cause: a page met before it had been weighed was left to the weigher, which then skipped it as "taken". Regression test:
`race/lost.py`, part of `race/check.sh`. It failed 1 of 600 runs before the fix and 0 of 600 after; a second, separate test
gave 0 of 3000 after.

## How the speed came about (geometric mean over 9 files, 1 thread, each against the build before)
| Step | gain |
|---|--:|
| first interpreter rework, lazy positions, `Tf` cache | x1.08 |
| skip `q..Q` groups without text (2201.00214 only: x1.09) | x1.00 |
| fused decompress + parse window (2201.00214: x1.43) | x1.03 |
| font compiler and lexer rewrite | x1.28 |
| lazy font programs | x1.02 |
| new inflate with assembly loop | x1.24 |
| RC4/MD5 rewrite (pdfspec only: x1.11) | |
| new open phase and threads (auto threads: x1.45) | x1.02 |

## Layout, tables, pictures, glyph shapes (2026-12-23)
Measured on research papers from PubMed Central; "unseen" papers were never used to tune anything here.

| What | Against | Result |
|---|---|--:|
| Characters found, 300 papers, 11.8 M characters | PDFium | 99.2% before the fixes below, same size 100.000%, same order 99.97% |
| Tables found, 860 tables in 390 unseen papers | the article's XML | 97.9% (PyMuPDF `find_tables`: 23.5%) |
| Table cells, F1 | same | 82.5 (PyMuPDF: 15.6) |
| Cell neighbours right and below, F1 | same | 78.4 (PyMuPDF: 13.9) |
| Pictures, 80 papers | MuPDF | 65% the same pixels, 31% close (colour conversion), 3.5% different (CMYK JPEG of one file) |
| Glyph recogniser, fonts it never saw | the fonts' own names | 98.3% right; 99.7% where it is at least 90% sure |
| Survival, 10,742 papers | | no crash, no time-out |

On 700 papers the recogniser named 7,174 characters without a meaning and corrected 9,345 with a wrong one ("p 5 0.05" for
"p = 0.05"), in 42% of the papers.

Repeat: `race/chars.py`, `race/tables.py`, `race/images.py`, `race/survive.py`; the network: `tools/glyphs/`.
