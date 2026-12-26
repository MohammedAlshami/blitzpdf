# Changelog

What changes for people who use romapdf. The newest is on top; [semver](https://semver.org) applies.

## 0.3.0 - 2026-12-27

### New name
- The project is now called romapdf. It was blitzpdf until 0.2.0, a name that several other programs have. Old: `import blitzpdf`,
  `require("blitzpdf")`, `blitzpdf::extract`. New: the same with `romapdf`. Nothing else about them has changed.

### Better text
- Arabic, Hebrew, Persian and Urdu: lines are put together from the place of every letter. Vowel marks stay on their letters, words are
  no longer split at a zero width non-joiner, and brackets, numbers, percent signs and e-mail addresses inside such lines are in the right
  order. Reading such a page takes about four times as long as before.
- Web addresses in files made with InDesign no longer come out letter by letter ("h t t p s").
- Headings set with room between all letters come out as words ("ANNUAL REPORT", not "A N N U A L  R E P O R T").
- No false blanks inside Hindi, Bengali and Tamil words, or after an index printed under another.

### Fixed
- Text could depend on the number of threads: a blank too many at the start of a page whose first glyphs have no meaning.
- The Python package for Macs with an Apple processor was marked as one for all Macs.

## 0.2.0 - 2026-12-26

### Security
- Small files made for it could keep a core busy for minutes or hours, or fill the memory. The work and the memory for a document now
  have a limit everywhere, also for layout, tables and pictures. See [SECURITY.md](SECURITY.md).
- A damaged Type 1 font could make `layout` panic.
- Output files are written under another name first and then moved. A link in the output folder is replaced, no longer followed.
- A form feed inside the text of a PDF comes out as a blank, so that a file cannot invent page breaks.
- The test page limits how much it does at once, and sends a content security policy.

### Added
- A Python package and an npm package (WebAssembly), see [bindings](bindings).
- It builds and is tested on Windows, macOS and ARM.
- Predefined Chinese, Japanese and Korean encodings, vertical text, Arabic and Hebrew in reading order.

## 0.1.0

The first version: text on one or all cores, layout, tables, pictures, encrypted files with an empty password, batches.
