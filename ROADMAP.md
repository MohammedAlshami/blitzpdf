# Roadmap

In rough order. Much of the first group exists as prototypes that still need merging and testing.

**Safety**
- [ ] Limits for hostile files: endless recursion, decompression bombs, slow repair
- [ ] Survive a file that is shortened while it is being read (it is memory-mapped)
- [ ] Pages with thousands of different images or forms (slow today)

**Better text**
- [ ] Word spacing around kerning
- [ ] Mathematical symbols with unusual glyph names
- [ ] Replacement text (`/ActualText`) and fake-bold duplicates
- [ ] Rare cases of the PDF specification: escaped names, odd inline images, hybrid files

**More files**
- [ ] AES-256 encryption
- [ ] Predefined Chinese, Japanese and Korean encodings, vertical text
- [ ] Arabic and Hebrew in reading order

**Use**
- [ ] Batch mode for many files
- [ ] Faster program start, lower memory, streaming output
- [ ] One binary for old and new CPUs, ARM, macOS, Windows
- [ ] Python package

Not planned: OCR, rendering, editing PDFs.
