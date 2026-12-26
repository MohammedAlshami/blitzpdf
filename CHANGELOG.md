# Changelog

What changes for people who use blitzpdf. The newest is on top; [semver](https://semver.org) applies.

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
