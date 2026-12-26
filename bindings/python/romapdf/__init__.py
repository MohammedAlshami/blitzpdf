"""Very fast PDF text extraction.

    import romapdf
    doc = romapdf.extract("paper.pdf")     # a path, bytes, or an open file
    doc.text                                # all text
    for page in doc: print(page)            # page by page
"""
from __future__ import annotations

import ctypes
import json
import os
import sys
import threading
from dataclasses import dataclass, field
from pathlib import Path
from typing import BinaryIO, Iterable, Iterator, List, Sequence, Tuple, Union

__version__ = "0.3.0"
__all__ = ["Document", "PDFError", "Table", "extract", "extract_many", "tables"]

Source = Union[str, "os.PathLike[str]", bytes, bytearray, memoryview, BinaryIO]


class PDFError(ValueError):
    """The PDF could not be read."""


@dataclass(frozen=True)
class Document:
    """The text of a PDF. Behaves like a list of pages."""

    text: str = field(repr=False)
    """All text; pages are separated by form feeds."""
    page_count: int

    @property
    def pages(self) -> List[str]:
        return self.text.split("\f") if self.page_count else []

    def __len__(self) -> int:
        return self.page_count

    def __iter__(self) -> Iterator[str]:
        return iter(self.pages)

    def __getitem__(self, k):
        return self.pages[k]

    def __bool__(self) -> bool:
        return True

    def __str__(self) -> str:
        return self.text


@dataclass(frozen=True)
class Table:
    page: int
    """Page number, from 1."""
    label: str
    caption: str
    bbox: Tuple[float, float, float, float]
    header: int
    """How many rows at the top are headings."""
    rows: List[List[str]]


_Done = ctypes.CFUNCTYPE(None, ctypes.c_size_t, ctypes.c_void_p)


def _load() -> ctypes.CDLL:
    here = Path(__file__).parent
    end = {"win32": ".dll", "darwin": ".dylib"}.get(sys.platform, ".so")
    lib = _open(here / f"_romapdf{end}")
    fast = here / f"_romapdf_v3{end}"
    if fast.exists() and lib.romapdf_fast() and not os.environ.get("ROMAPDF_PLAIN"):
        return _open(fast)
    return lib


def _open(path: Path) -> ctypes.CDLL:
    try:
        lib = ctypes.CDLL(str(path))
    except OSError as e:
        raise ImportError(f"romapdf has no library for this system: {e}") from e
    size, ptr = ctypes.c_size_t, ctypes.c_void_p
    for name, back, args in (
        ("read", ptr, (ptr, size, ctypes.c_uint32, size)),
        ("ok", ctypes.c_uint32, (ptr,)),
        ("data", ptr, (ptr,)),
        ("len", size, (ptr,)),
        ("pages", size, (ptr,)),
        ("free", None, (ptr,)),
        ("many", None, (ctypes.c_char_p, size, size, _Done)),
        ("fast", ctypes.c_uint32, ()),
    ):
        f = getattr(lib, "romapdf_" + name)
        f.restype, f.argtypes = back, args
    return lib


_lib = _load()


def _take(reply: int) -> Tuple[str, int]:
    """The text and pages of a reply, or its error."""
    text = ctypes.string_at(_lib.romapdf_data(reply), _lib.romapdf_len(reply)).decode("utf-8")
    if not _lib.romapdf_ok(reply):
        raise PDFError(text)
    return text, _lib.romapdf_pages(reply)


def _bytes(source: Source):
    if isinstance(source, (str, os.PathLike)):
        with open(source, "rb") as f:
            return f.read()
    if hasattr(source, "read"):
        source = source.read()  # type: ignore[union-attr]
        if isinstance(source, str):
            raise TypeError("the file must be opened in binary mode")
    if isinstance(source, bytes):
        return source
    if isinstance(source, (bytearray, memoryview)):
        return bytes(source)
    raise TypeError(f"expected a path, bytes or a binary file, not {type(source).__name__}")


def _read(source: Source, what: int, threads: int) -> Tuple[str, int]:
    if threads < 0:
        raise ValueError("threads must not be negative")
    data = _bytes(source)
    # `data` stays alive during the call, and other Python threads run on.
    reply = _lib.romapdf_read(ctypes.cast(ctypes.c_char_p(data), ctypes.c_void_p), len(data), what, threads)
    try:
        return _take(reply)
    finally:
        _lib.romapdf_free(reply)


def extract(source: Source, *, threads: int = 0) -> Document:
    """Reads the text of a PDF: a path, its bytes, or a file opened in binary mode.

    `threads=0` picks a number that fits the size of the document. Raises
    `PDFError` if it is not a readable PDF, `OSError` if the file cannot be opened.
    """
    return Document(*_read(source, 0, threads))


def tables(source: Source, *, threads: int = 0) -> List[Table]:
    """Finds the tables that have a caption such as "Table 3"."""
    return [Table(**{**t, "bbox": tuple(t["bbox"])}) for t in json.loads(_read(source, 1, threads)[0])]


def extract_many(paths: Iterable[Union[str, "os.PathLike[str]"]], *, threads: int = 0) -> List[Union[Document, PDFError]]:
    """Reads many files on all cores. The results are in the order of `paths`.

    A file that cannot be read does not stop the others: its place holds a
    `PDFError` instead of a `Document`.
    """
    if isinstance(paths, (str, bytes, os.PathLike)):
        raise TypeError("expected a list of paths; use extract() for one file")
    if threads < 0:
        raise ValueError("threads must not be negative")
    names: Sequence[str] = [os.fspath(p) for p in paths]
    if any("\0" in n for n in names):
        raise ValueError("embedded null character in a path")
    out: List[Union[Document, PDFError]] = [PDFError("not read")] * len(names)

    def done(k: int, reply: int) -> None:
        try:
            out[k] = Document(*_take(reply))
        except PDFError as e:
            out[k] = e
        except BaseException as e:  # an exception cannot cross into the library
            out[k] = PDFError(repr(e))

    if names:
        joined = b"".join(n.encode("utf-8", "surrogateescape") + b"\0" for n in names)
        # In a thread of its own, so that Ctrl+C is not held up by a long batch.
        t = threading.Thread(target=_lib.romapdf_many, args=(joined, len(joined), threads, _Done(done)), daemon=True)
        t.start()
        t.join()
    return out
