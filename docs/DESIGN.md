# How it works

One idea runs through everything: **do only what the text needs, and do it while the bytes are still in the cache.**

| File | Job | Tricks |
|---|---|---|
| `lex.rs` | Looks up PDF objects directly in the bytes; never builds a tree | 32-byte SIMD classes, `N 0 R` matched directly |
| `doc.rs` | Cross-reference index, object streams, filters, page list, repair | index entries read on demand; workers open page objects themselves |
| `crypt.rs` | RC4 and AES-128 with an empty password | word-sized RC4 state; only the needed prefix is decrypted |
| `inflate.rs` | DEFLATE | one table entry = up to 2 literals + a match length; hand-written `asm!` loop; `Sink` hands out full windows |
| `font.rs`, `tables.rs` | "Compiles" a font to `code -> UTF-8 + width` in one `u64` | perfect hash for glyph names; font programs read only if a glyph needs them |
| `interp.rs` | Page content -> text | see below |
| `simd.rs` | The vector kernels, each with a plain fallback and tests | |
| `lib.rs` | Threads, joining, public API (`extract`, `extract_to`) | heavy pages first; thread count from estimated work |
| `layout.rs` | Every character with place, size, font, colour; lines, boxes, pictures | a second, plain interpreter: no unsafe, no windows; the text path stays untouched |
| `nav.rs` | Bookmarks, links, hidden layers, structure tags | |
| `outline.rs`, `shape.rs` | What a glyph looks like, and so what it is | reads TrueType, CFF and Type 1 outlines; a 127,000-weight network (`data/shape.bin`) names glyphs the file does not name, or names wrongly |
| `table.rs` | Tables from captions, ruling lines and white strips | |
| `image.rs` | Pictures as files | own PNG writer |
| `main.rs` | Command line, memory map | writes the threads' buffers without joining them |
| `prof.rs` | Timers and a sampling profiler (`--cfg prof`) | needed because `perf` is locked on this machine |

## The interpreter
1. **Leap, do not tokenize.** `simd::hits` finds the next byte that can start something relevant (string, array, text or state
   operator). Colours, paths and names are never looked at.
2. **Read operands backwards.** In PDF they come before the operator, so numbers are parsed only if the operator matters.
3. **Bet and roll back.** A string is written to the output at once, betting that `Tj`/`TJ` follows. If not, it is undone.
4. **Lazy `cm`.** Matrices are noted and multiplied only if text appears before the `Q` that discards them.
5. **Skip groups.** `q ... Q` without text is jumped over (`skip_groups`).
6. **Plain bytes by the 32.** Each font has a bitmap of codes that are their own UTF-8; runs of those are copied in one go.

## Windows (easy to break)
Long streams are decoded into a buffer of ~192 KB; when it is full, `Interp::slide` interprets it, keeps the undecided tail and
32 KB of history, and drops the rest. So:
- Any offset into the content that is kept across tokens becomes wrong after a slide (see `pending` / `mats`).
- A token that touches the window's end must be undone and retried (`checkpoint`, `rollback`; new state must go into `Undo`).
- `--cfg tiny` builds with minimal windows; `race/windows.py` compares it with the normal build. Always run it.

## Unsafe code relies on
- `PAD` readable bytes after the content and `FRONT` spaces before it.
- `make_room`: 6 output bytes per remaining source byte + 128, set again after anything long is written.
- `*const Font` pointing into `Scratch::fonts`, which only grows while a page is interpreted.
- Every piece of output being valid UTF-8; `Worker::pages` checks it before `from_utf8_unchecked`.
