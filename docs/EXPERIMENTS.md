# What was tried and did not win

Speeds are factors against the build before, 1 thread, unless noted.

| Idea | Result | Why / lesson |
|---|---|---|
| Handling a whole `TJ` array in 64 bit lanes at once | 0.98 to 1.00 | Most arrays hold a single short string. Gains 1.5-4% on pdfspec, loses 3% on source2e, even when switched on by a predictor. |
| Not adding up glyph widths when the next text starts a new line | 0.94 | 97% of source2e's width sums are never needed, yet skipping them gained 1%: the CPU does them alongside other work. Same-line text pays twice |
| The same with a per-line predictor | 0.94 | Also changed the text of geotopo; cause not investigated. |
| Stopping at the last `BT`/`Do` in the buffer | slower, lost text | Early shortcut, removed |
| Reusing parses through DEFLATE matches | no gain | 86-99% of bytes come from matches, but these average only 8-24 bytes |
| Remembering whole TJ arrays | 0.98 to 1.00 | up to 74% hits, still not faster |
| Token classes carried through the Huffman table | not built | the scan it replaces is ~2% of the time |
| JIT for line shapes | not built | 20 shapes cover ~90% of lines, but the next one is predictable only 38-78% of the time |
| Two DEFLATE streams interleaved on one core | ~1.02 overall | inflate itself 1.04-1.10 |
| Caching or patching Huffman tables | dropped | 0 of ~3300 tables equal the one before |
| Stopping object streams early | dropped | needs a resumable decoder; few papers have any |
| 10- and 12-bit literal tables, rotated asm loop | slower | 11 bits is best on 32 KB of L1 |
| Bump allocator, huge pages, `MAP_POPULATE`, `read` instead of `mmap` | no gain or slower | |
| Thread pinning, preloading the input file | no gain or slower | the kernel places threads well |

**Lesson:** the sampling profiler shows where time is *spent*, not what is *holding things up*. Skipping work the CPU overlaps with other
work gains nothing. Look for mispredicted branches and dependency chains, and believe only `race/ab.py`.

## Ideas still open
- One giant page: split its stream over threads. Hard, helps few files.
- Assembly for the literal-heavy inflate loop: perhaps 0.5% (estimate).
- `gid000NN` glyph names through the font's own names (17 of 400 papers).
- OCR for scans is a different project.
