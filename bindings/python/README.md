# blitzpdf for Python

Very fast PDF text extraction. Written in Rust, no other packages needed.

```bash
pip install blitzpdf --find-links https://github.com/MohammedAlshami/blitzpdf/releases/expanded_assets/v0.2.0
```

```python
import blitzpdf

doc = blitzpdf.extract("paper.pdf")      # a path, bytes, or a file opened with "rb"
print(doc.text)                          # all text
for number, page in enumerate(doc, 1):   # page by page
    print(number, page)

# Many files, on all cores. A broken file gives a PDFError in its place.
for result in blitzpdf.extract_many(["a.pdf", "b.pdf"]):
    if isinstance(result, blitzpdf.PDFError):
        print("could not read:", result)
    else:
        print(result.page_count)

# Tables that have a caption such as "Table 3".
for table in blitzpdf.tables("paper.pdf"):
    print(table.page, table.caption, table.rows)
```

Other Python threads keep running while a PDF is read. Scanned pages give no text (there is no OCR), and files that need a password
raise `PDFError`.

Before you use it on files from strangers, read the
[limits](https://github.com/MohammedAlshami/blitzpdf#limits). MIT license.
