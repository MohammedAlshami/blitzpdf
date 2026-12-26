import io
import os
import sys
import tempfile
import threading
import unittest
from pathlib import Path

import blitzpdf


def pdf(*pages: str) -> bytes:
    """A PDF with one line of text on each page."""
    n = len(pages)
    kids = " ".join(f"{4 + 2 * k} 0 R" for k in range(n))
    objects = [
        "<</Type/Catalog/Pages 2 0 R>>",
        f"<</Type/Pages/Count {n}/Kids[{kids}]>>",
        "<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>",
    ]
    for k, text in enumerate(pages):
        content = f"BT /F 12 Tf 50 700 Td ({text}) Tj ET"
        objects.append(f"<</Type/Page/Parent 2 0 R/MediaBox[0 0 600 800]/Contents {5 + 2 * k} 0 R/Resources<</Font<</F 3 0 R>>>>>>")
        objects.append(f"<</Length {len(content)}>>stream\n{content}\nendstream")
    out = "%PDF-1.4\n" + "".join(f"{i} 0 obj{o}endobj\n" for i, o in enumerate(objects, 1))
    return (out + "trailer<</Root 1 0 R>>\n").encode("latin-1")


class Extract(unittest.TestCase):
    def test_pages(self):
        doc = blitzpdf.extract(pdf("Hello world", "Second page"))
        self.assertEqual(doc.page_count, 2)
        self.assertEqual([p.strip() for p in doc], ["Hello world", "Second page"])
        self.assertEqual(doc[1].strip(), "Second page")
        self.assertEqual(len(doc), 2)

    def test_sources(self):
        data = pdf("caf\xe9")
        with tempfile.TemporaryDirectory() as d:
            path = Path(d) / "\u0628\u062d\u062b caf\xe9.pdf"
            path.write_bytes(data)
            with open(path, "rb") as f:
                sources = [data, bytearray(data), memoryview(data), io.BytesIO(data), str(path), path, f]
                for s in sources:
                    self.assertEqual(blitzpdf.extract(s).text.strip(), "caf\xe9")
            self.assertEqual(blitzpdf.extract_many([path])[0].text.strip(), "caf\xe9")

    def test_errors(self):
        for bad in (b"", b"not a pdf", b"%PDF-1.4"):
            with self.assertRaises(blitzpdf.PDFError):
                blitzpdf.extract(bad)
        with self.assertRaises(FileNotFoundError):
            blitzpdf.extract("/no/such/file.pdf")
        with self.assertRaises(TypeError):
            blitzpdf.extract(5)
        with self.assertRaises(TypeError):
            blitzpdf.extract(io.StringIO("x"))
        with self.assertRaises(TypeError):
            blitzpdf.extract_many("one.pdf")
        with self.assertRaises(ValueError):
            blitzpdf.extract(pdf("x"), threads=-1)

    def test_many(self):
        with tempfile.TemporaryDirectory() as d:
            paths = []
            for k in range(40):
                paths.append(os.path.join(d, f"{k}.pdf"))
                Path(paths[-1]).write_bytes(b"broken" if k == 7 else pdf(f"File {k}"))
            paths.append(os.path.join(d, "missing.pdf"))
            got = blitzpdf.extract_many(paths)
        self.assertEqual(len(got), 41)
        for k, r in enumerate(got):
            if k in (7, 40):
                self.assertIsInstance(r, blitzpdf.PDFError)
            else:
                self.assertEqual(r.text.strip(), f"File {k}")
        self.assertEqual(blitzpdf.extract_many([]), [])

    def test_from_many_python_threads(self):
        data, bad = [pdf(f"Text {k}") for k in range(8)], []

        def work(k):
            for _ in range(200):
                if blitzpdf.extract(data[k]).text.strip() != f"Text {k}":
                    bad.append(k)

        threads = [threading.Thread(target=work, args=(k,)) for k in range(8)]
        [t.start() for t in threads]
        [t.join() for t in threads]
        self.assertEqual(bad, [])

    def test_tables(self):
        self.assertEqual(blitzpdf.tables(pdf("No table here")), [])


if __name__ == "__main__":
    print(sys.version, blitzpdf._lib._name)
    unittest.main()
