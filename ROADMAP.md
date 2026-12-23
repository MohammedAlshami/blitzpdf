# Roadmap

In rough order. Much of the first group exists as prototypes that still need merging and testing.

**Safety**
- [x] Limits for hostile files: endless recursion, decompression bombs, slow repair
- [x] Survive a file that is shortened while it is being read (it is memory-mapped)
- [ ] Pages with thousands of different images or forms (slow today)

**Better text**
- [x] Word spacing around kerning
- [x] Mathematical symbols with unusual glyph names
- [x] Replacement text (`/ActualText`) and fake-bold duplicates
- [x] Rare cases of the PDF specification: escaped names, odd inline images, hybrid files

**More files**
- [x] AES-256 encryption
- [x] Predefined Chinese, Japanese and Korean encodings, vertical text
- [x] Arabic and Hebrew in reading order

**Use**
- [x] Batch mode for many files
- [ ] Faster program start, lower memory, streaming output
- [ ] One binary for old and new CPUs, ARM, macOS, Windows
- [ ] Python package

Not planned: OCR, rendering, editing PDFs.
