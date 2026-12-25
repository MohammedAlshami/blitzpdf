"""bombs.py BIN [LAYOUT_BIN] [-k WORD] [-s SECONDS] [-m MB] : small files made to cost much.
SECONDS are of CPU time, all threads together, so that a busy computer does not matter.

Every file here is a few KB to a few MB and once made some version hang, crash or fill the memory. Each must end by itself with exit code 0
or 1 inside the time and memory given. BIN reads the text, LAYOUT_BIN (`layout`) the characters, tables and pictures.
Files are written to target/h. A new way to multiply work? Add a function here first, watch it fail, then fix it."""
import os, resource, subprocess, sys, time, zlib

args = sys.argv[1:] if __name__ == "__main__" else [""]
opt = {"-k": "", "-s": "10", "-m": "2000"}
for k in list(opt):
    if k in args:
        i = args.index(k); opt[k] = args[i + 1]; del args[i:i + 2]
BIN, LAYOUT = args[0], args[1] if len(args) > 1 else None
SECONDS, MB = float(opt["-s"]), int(opt["-m"])
CASES = {}


def case(what="text"):
    def add(f):
        CASES[f.__name__] = (f, what)
        return f
    return add


class Pdf:
    """Objects in, file out. Number 1 is the catalog, 2 the page tree, 3 Helvetica."""
    def __init__(self, head=b"%PDF-1.7\n"):
        self.o, self.next, self.kids, self.head = {}, 10, [], head
        self.o[3] = b"<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>"
        self.root, self.top = b"", b""

    def add(self, body, n=None):
        if n is None:
            n, self.next = self.next, self.next + 1
        self.o[n] = body
        return n

    def stream(self, data, extra=b"", n=None, pack=True):
        if pack:
            data = zlib.compress(data, 9); extra += b"/Filter/FlateDecode"
        return self.add(b"<<%s/Length %d>>stream\n" % (extra, len(data)) + data + b"\nendstream", n)

    def page(self, contents, res=b"<</Font<</F 3 0 R>>>>", extra=b"", box=b"0 0 612 792"):
        c = b"%d 0 R" % contents if isinstance(contents, int) else contents
        self.kids.append(self.add(b"<</Type/Page/Parent 2 0 R/MediaBox[%s]/Resources %s/Contents %s%s>>" % (box, res, c, extra)))

    def done(self):
        self.o[1] = b"<</Type/Catalog/Pages 2 0 R%s>>" % self.root
        self.o[2] = b"<</Type/Pages/Count %d/Kids[%s]%s>>" % (len(self.kids), b" ".join(b"%d 0 R" % k for k in self.kids), self.top)
        out, at = bytearray(self.head), {}
        for n, b in self.o.items():
            at[n] = len(out); out += b"%d 0 obj\n" % n + b + b"\nendobj\n"
        x, size = len(out), max(at) + 1
        out += b"xref\n0 %d\n" % size + b"".join(b"%010d 00000 n \n" % at[n] if n in at else b"0000000000 65535 f \n" for n in range(size))
        return bytes(out + b"trailer\n<</Size %d/Root 1 0 R>>\nstartxref\n%d\n%%%%EOF\n" % (size, x))


SHOW = b"BT /F 9 Tf 9 700 Td (x) Tj ET "


# ---------------------------------------------------------------- content

@case()
def cm_numbers_read_again():
    """A `cm` with endless digits, applied anew after each Q."""
    p = Pdf(); p.page(p.stream((b"0" * 90000 + b"1 0 0 1 0 0 cm BT /F 9 Tf " + b"q (a)Tj Q " * 9000) * 40)); return p.done()


@case()
def cm_without_end():
    """Every `cm` is noted down; nothing ever uses them."""
    p = Pdf(); s = p.stream(b"cm " * 40_000_000); p.page(b"[" + b"%d 0 R " % s * 2 + b"]"); return p.done()


@case()
def inline_images_poor_end():
    """No EI is a good one, so each search goes to the end of the buffer."""
    p = Pdf(); p.page(p.stream(b"BI ID \1 EI \1\1 " * 5_000_000)); return p.done()


@case()
def long_glyphs_on_every_page():
    """One byte prints 768; all pages share the content."""
    p = Pdf()
    u = p.stream(b"1 beginbfchar <61> <" + b"4E00" * 128 + b"> endbfchar")
    f = p.add(b"<</Type/Font/Subtype/Type1/BaseFont/Helvetica/ToUnicode %d 0 R>>" % u)
    c = p.stream(b"BT /F 9 Tf (" + b"a" * 22000 + b") Tj ET")
    for _ in range(3000): p.page(c, b"<</Font<</F %d 0 R>>>>" % f)
    return p.done()


@case()
def codespaces():
    """256 overlapping code ranges tried for every byte shown."""
    p = Pdf()
    m = p.stream(b"100 begincodespacerange " + b"".join(b"<00%02x> <ff%02x> " % (i, i) for i in range(255)) + b"<00> <ff> endcodespacerange 1 begincidrange <00> <ff> 1 endcidrange",
                 b"/Type/CMap")
    d = p.add(b"<</Type/Font/Subtype/CIDFontType2/BaseFont/X/DW 500>>")
    f = p.add(b"<</Type/Font/Subtype/Type0/BaseFont/X/Encoding %d 0 R/DescendantFonts[%d 0 R]>>" % (m, d))
    p.page(p.stream(b"BT /F 9 Tf " + (b"(" + b"\xff" * 60000 + b") Tj ") * 2000 + b"ET"), b"<</Font<</F %d 0 R>>>>" % f); return p.done()


# ------------------------------------------------------- objects and index

@case()
def image_with_huge_dictionary():
    """Each `Do` walks a megabyte to learn that this is only a picture."""
    p = Pdf(); x = p.add(b"<</A(" + b"x" * 2_000_000 + b")/Subtype/Image>>")
    p.page(p.stream(b"/X Do " * 2_000_000), b"<</XObject<</X %d 0 R>>>>" % x); return p.done()


@case()
def blanks_behind_obj():
    """The number is found at once, the object only after megabytes of blanks."""
    p = Pdf(); x = p.add(b" " * 4_000_000 + b"<</Subtype/Image>>")
    p.page(p.stream(b"/X Do " * 2_000_000), b"<</XObject<</X %d 0 R>>>>" % x); return p.done()


@case()
def blanks_before_endstream():
    p = Pdf(); x = p.add(b"<</Subtype/Form/Length 1>>stream\nq" + b" " * 4_000_000 + b"endstream")
    p.page(p.stream(b"/X Do " * 200_000), b"<</XObject<</X %d 0 R>>>>" % x); return p.done()


@case()
def resources_without_the_kind():
    """17 large resource dictionaries, one more than are remembered."""
    p = Pdf(); names = []
    c = p.stream(b"/Y Do")
    for i in range(17):
        r = p.add(b"<</A(" + b"x" * 200_000 + b")>>")
        names.append(p.stream(b"/Y Do", b"/Subtype/Form/Resources %d 0 R" % r))
    res = b"<</XObject<<" + b"".join(b"/X%d %d 0 R" % (i, n) for i, n in enumerate(names)) + b">>>>"
    p.page(p.stream(b"".join(b"/X%d Do " % i for i in range(17)) * 100_000), res); return p.done()


@case()
def filter_list_of_references():
    p = Pdf(); big = p.add(b"(" + b"x" * 1_000_000 + b")")
    s = p.add(b"<</Length 1/Filter[" + b"%d 0 R " % big * 20_000 + b"]>>stream\nq\nendstream")
    p.page(s); return p.done()


@case()
def filters_that_end_in_nothing():
    """128 MB are unpacked, then a hex filter finds no digits: nothing to pay for."""
    p = Pdf(); z = zlib.compress(b"x" * 130_000_000, 9)
    x = p.stream(z, b"/Subtype/Form/Filter[/FlateDecode/ASCIIHexDecode]", pack=False)
    p.page(p.stream(b"/X Do " * 100_000), b"<</XObject<</X %d 0 R>>>>" % x); return p.done()


@case()
def object_streams_kept():
    """40 object streams of 128 MB: all stay in memory."""
    p = Pdf(); data = zlib.compress(b"5 0 <</Type/Page>>" + b" " * 130_000_000, 9)
    n = 40
    out, at = bytearray(b"%PDF-1.7\n"), {}
    c = zlib.compress(b"".join(b"/F%d 9 Tf (x) Tj " % i for i in range(n)))
    objs = {1: b"<</Type/Catalog/Pages 2 0 R>>", 2: b"<</Type/Pages/Count 1/Kids[3 0 R]>>",
            3: b"<</Type/Page/Parent 2 0 R/Contents 4 0 R/Resources<</Font<<" + b"".join(b"/F%d %d 0 R" % (i, 200 + i) for i in range(n)) + b">>>>>>",
            4: b"<</Length %d/Filter/FlateDecode>>stream\n" % len(c) + c + b"\nendstream"}
    for i in range(n): objs[100 + i] = b"<</Type/ObjStm/N 1/First 4/Length %d/Filter/FlateDecode>>stream\n" % len(data) + data + b"\nendstream"
    for k, b in objs.items(): at[k] = len(out); out += b"%d 0 obj\n" % k + b + b"\nendobj\n"
    rows = b"".join((b"\1" + at[k].to_bytes(4, "big") + b"\0\0") if k in at else (b"\2" + (k - 100).to_bytes(4, "big") + b"\0\0") if 200 <= k < 200 + n else bytes(7) for k in range(200 + n))
    x = len(out)
    out += b"900 0 obj<</Type/XRef/Size %d/W[1 4 2]/Root 1 0 R/Length %d>>stream\n" % (200 + n, len(rows)) + rows + b"\nendstream endobj\nstartxref\n%d\n%%%%EOF" % x
    return bytes(out)


@case()
def unclosed_objects_and_no_trailer():
    """Looking for the lost /Encrypt walks from every object to the end."""
    return b"%PDF-1.4\n/Standard\n" + b"".join(b"%d 0 obj<</A(\n" % i for i in range(1, 400_000))


@case()
def sections_of_the_index():
    """A long chain of /Prev, each compared with all before it."""
    out, prev = bytearray(b"%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[]/Count 0>>endobj\n"), None
    for _ in range(400_000):
        at = len(out); out += b"xref\n0 0\ntrailer<<" + (b"/Prev %d" % prev if prev else b"") + b"/Root 1 0 R>>\n"; prev = at
    return bytes(out + b"startxref\n%d\n%%%%EOF" % prev)


# ------------------------------------------------------------------- fonts

def fonts(p, n, make):
    names = [p.add(make(i)) for i in range(n)]
    res = b"<</Font<<" + b"".join(b"/F%d %d 0 R" % (i, f) for i, f in enumerate(names)) + b">>>>"
    p.page(p.stream(b"BT " + b"".join(b"/F%d 9 Tf <0041> Tj " % i for i in range(n)) + b"ET"), res)
    return p.done()


@case()
def widths_for_every_cid():
    """40 bytes of /W make a table of half a megabyte, in thousands of fonts."""
    p = Pdf(); d = p.add(b"<</Type/Font/Subtype/CIDFontType2/BaseFont/X/W[0 65535 500]>>")
    return fonts(p, 12000, lambda i: b"<</Type/Font/Subtype/Type0/Encoding/Identity-H/DescendantFonts[%d 0 R]>>" % d)


@case()
def width_arrays_by_reference():
    p = Pdf(); a = p.add(b"[" + b"1 " * 1_000_000 + b"]")
    d = p.add(b"<</Type/Font/Subtype/CIDFontType2/BaseFont/X/W[" + b"0 %d 0 R " % a * 100_000 + b"]>>")
    return fonts(p, 1, lambda i: b"<</Type/Font/Subtype/Type0/Encoding/Identity-H/DescendantFonts[%d 0 R]>>" % d)


@case()
def ranges_of_far_codes():
    """A range of four-byte codes: a million entries from 60 bytes."""
    p = Pdf(); u = p.stream(b"1 beginbfrange " + b"<00010000> <0010ffff> <0041> " * 16 + b"endbfrange")
    m = p.stream(b"1 begincodespacerange <00000000> <ffffffff> endcodespacerange", b"/Type/CMap")
    d = p.add(b"<</Type/Font/Subtype/CIDFontType2/BaseFont/X>>")
    return fonts(p, 3000, lambda i: b"<</Type/Font/Subtype/Type0/Encoding %d 0 R/DescendantFonts[%d 0 R]/ToUnicode %d 0 R>>" % (m, d, u))


@case()
def ranges_of_long_texts():
    """Each code of each range gets a text of its own, 768 bytes long."""
    p = Pdf(); u = p.stream(b"1 beginbfrange " + (b"<00> <ff> <" + b"4E00" * 256 + b"> ") * 4000 + b"endbfrange")
    return fonts(p, 1, lambda i: b"<</Type/Font/Subtype/Type1/BaseFont/X/ToUnicode %d 0 R>>" % u)


@case()
def fonts_written_inline():
    """A font without a number is loaded again at every Tf."""
    p = Pdf(); n = 40
    f = b"<</Type/Font/Subtype/Type0/Encoding/Identity-H/DescendantFonts[<</Subtype/CIDFontType2/W[0 65535 500]>>]>>"
    p.page(p.stream(b"BT " + b"".join(b"/G%d 9 Tf <0041> Tj " % i for i in range(n)) * 50_000 + b"ET"), b"<</Font<<" + b"".join(b"/G%d %s" % (i, f) for i in range(n)) + b">>>>")
    return p.done()


@case()
def differences_shared():
    """A megabyte of glyph names, read anew by each font that refers to it."""
    p = Pdf(); e = p.add(b"<</Differences[0" + b"/alpha_beta" * 100_000 + b"]>>")
    return fonts(p, 12000, lambda i: b"<</Type/Font/Subtype/Type1/BaseFont/X/Encoding %d 0 R>>" % e)


# ------------------------------------------------------------------ layout

@case("chars")
def characters_kept():
    """A character of the layout takes a hundred bytes, in the file a thousandth."""
    p = Pdf(); s = p.stream(b"BT /F 9 Tf " + b"(abcdefghij) Tj 1 0 Td " * 5_000_000 + b"ET"); p.page(s); return p.done()


@case("chars")
def marks_never_closed():
    p = Pdf(); p.page(p.stream(b"/A<<>>BDC " * 3_000_000)); return p.done()


@case("chars")
def names_not_found():
    """Every name that is missing is compared with all the others."""
    p = Pdf(); res = b"<</Font<</F 3 0 R" + b"".join(b"/N%d 3 0 R" % i for i in range(100_000)) + b">>>>"
    p.page(p.stream(b"/Q 9 Tf " * 1_000_000), res); return p.done()


@case("chars")
def names_read_for_every_form():
    p = Pdf(); r = p.add(b"<</Font<</F 3 0 R" + b"".join(b"/N%d 3 0 R" % i for i in range(100_000)) + b">>>>")
    x = p.stream(b"/F 9 Tf", b"/Subtype/Form/Resources %d 0 R" % r)
    p.page(p.stream(b"/X Do " * 200_000), b"<</XObject<</X %d 0 R>>>>" % x); return p.done()


@case("chars")
def replacement_text_by_name():
    p = Pdf(); s = p.add(b"<</ActualText(" + b"x" * 1_000_000 + b")>>")
    p.page(p.stream(b"/A/P BDC EMC " * 1_000_000), b"<</Properties<</P %d 0 R>>>>" % s); return p.done()


@case("chars")
def layers_of_layers():
    p = Pdf(); n = 50_000; refs = b"".join(b"%d 0 R " % (1000 + i) for i in range(n))
    g = p.add(b"<</OCGs[" + refs + b"]>>"); p.root = b"/OCProperties<</D<</OFF[" + refs + b"]>>>>"
    p.page(p.stream(b"/OC/P BDC EMC " * 10_000), b"<</Properties<</P %d 0 R>>>>" % g); return p.done()


@case("links")
def links_shared_by_pages():
    p = Pdf(); a = p.add(b"<</Subtype/Link/Rect[0 0 9 9]/A<</S/URI/URI(http://x)>>>>"); l = p.add(b"[" + b"%d 0 R " % a * 100_000 + b"]")
    c = p.stream(SHOW)
    for _ in range(3000): p.page(c, extra=b"/Annots %d 0 R" % l)
    return p.done()


@case("outline")
def one_title_for_all():
    p = Pdf(); t = p.add(b"(" + b"x" * 500_000 + b")"); p.page(p.stream(SHOW)); n = 50_000; first = p.next
    for i in range(n): p.add(b"<</Title %d 0 R/Next %d 0 R>>" % (t, first + i + 1))
    p.root = b"/Outlines<</First %d 0 R>>" % first; return p.done()


@case("outline")
def name_tree_kids():
    p = Pdf(); p.page(p.stream(SHOW)); n, first = 20_000, p.next; k = first + n
    for i in range(n): p.add(b"<</Kids %d 0 R/X %d>>" % (k, i))
    p.add(b"[" + b"".join(b"%d 0 R " % (first + i) for i in range(n)) + b"]")
    p.root = b"/Names<</Dests %d 0 R>>" % first; return p.done()


def sfnt(tables):
    out, at = b"\0\1\0\0" + len(tables).to_bytes(2, "big") + bytes(6), 12 + 16 * len(tables); body = b""
    for t, b in tables.items(): out += t + bytes(4) + (at + len(body)).to_bytes(4, "big") + len(b).to_bytes(4, "big"); body += b
    return out + body


def with_program(p, prog, key=b"FontFile2", sub=b"TrueType", text=b"!"):
    f = p.stream(prog); d = p.add(b"<</Type/FontDescriptor/FontName/X/Flags 4/%s %d 0 R>>" % (key, f))
    n = p.add(b"<</Type/Font/Subtype/%s/BaseFont/X/FirstChar 0/Widths[%s]/FontDescriptor %d 0 R>>" % (sub, b"500 " * 256, d))
    p.page(p.stream(b"BT /F 9 Tf 9 700 Td (" + text + b") Tj ET"), b"<</Font<</F %d 0 R>>>>" % n); return p.done()


@case("chars")
def glyphs_of_glyphs():
    """Each composite glyph names the next one 32 times, six levels deep."""
    g = b""; loca = [0]
    for i in range(8):
        g += b"\xff\xff" + bytes(8) + b"".join(((0x20 if k < 31 else 0) | 2).to_bytes(2, "big") + min(i + 1, 7).to_bytes(2, "big") + b"\1\1" for k in range(32)) if i < 7 else \
            b"\0\1" + bytes(8) + b"\0\3\0\0" + b"\1" * 4 + b"\0\0\0\x64\0\x64\0\0" + b"\0\0\0\0\0\x64\0\0"
        loca.append(len(g))
    head = bytearray(54); head[18:20] = b"\x03\xe8"; head[50:52] = b"\0\1"
    cmap = b"\0\0\0\1\0\1\0\0\0\0\0\x0c" + b"\0\0\1\6\0\0" + bytes([0] * 256)
    cmap = bytearray(cmap); cmap[12 + 6 + 33] = 2  # code "!" is glyph 2, five levels above the last
    return with_program(Pdf(), sfnt({b"cmap": bytes(cmap), b"glyf": g, b"head": bytes(head), b"loca": b"".join(x.to_bytes(4, "big") for x in loca)}))


@case("chars")
def type1_length_wraps():
    """A length of 2^64 - 1 ends before it begins."""
    def enc(b, r):
        o = bytearray()
        for c in b: v = c ^ r >> 8; o.append(v); r = ((v + r) * 52845 + 22719) & 0xffff
        return bytes(o)
    prog = b"%!PS-AdobeFont-1.0\n/Encoding 256 array\ndup 33 /exclam put\nreadonly def\ncurrentfile eexec " + enc(b"xxxx/CharStrings 1 dict dup begin\n/exclam 18446744073709551615 RD abc ND end", 55665)
    return with_program(Pdf(), prog, b"FontFile", b"Type1")


@case("tables")
def table_on_an_endless_page():
    """The page is a million kilometres wide, and so is the table."""
    p = Pdf(); w = 4_000_000_000
    rows = b"".join(b"1 0 0 1 10 %d Tm (a) Tj 1 0 0 1 %d %d Tm (b) Tj " % (680 - 12 * i, w - 1000, 680 - 12 * i) for i in range(6))
    p.page(p.stream(b"BT /F 9 Tf 9 700 Td (Table 1. Costs) Tj " + rows + b"ET 9 690 %d 1 re f 9 600 %d 1 re f" % (w - 100, w - 100)), box=b"0 0 4000000000 792")
    return p.done()


@case("tables")
def captions_rules_and_words():
    """Many captions times many lines times many words."""
    p = Pdf()
    t = b"".join(b"1 0 0 1 %d %.2f Tm (Table %d) Tj " % (20 + 100 * (i % 5), 780 - .7 * (i // 5), i % 900) for i in range(5000))
    w = b"".join(b"1 0 0 1 %d %.3f Tm (w) Tj " % (20 + 11 * (i % 50), 780 - .013 * i) for i in range(50_000))
    r = b"".join(b"15 %.3f 580 .1 re f " % (780 - .012 * i) for i in range(60_000))
    p.page(p.stream(b"BT /F 2 Tf " + t + w + b"ET " + r)); return p.done()


@case("images")
def pictures_of_nothing():
    """64 million samples, none of them in the file, two hundred times."""
    p = Pdf(); names = [p.stream(b"", b"/Subtype/Image/Width 8191/Height 8191/BitsPerComponent 8/ColorSpace/DeviceRGB") for _ in range(200)]
    p.page(p.stream(b"".join(b"/I%d Do " % i for i in range(200))), b"<</XObject<<" + b"".join(b"/I%d %d 0 R" % (i, n) for i, n in enumerate(names)) + b">>>>"); return p.done()


def run(cmd):
    def limit():
        resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
        # The loop below looks 200 times a second; these hold in between, and
        # should this script be killed. Address space is more than memory used.
        resource.setrlimit(resource.RLIMIT_CPU, (int(SECONDS) + 2,) * 2)
        resource.setrlimit(resource.RLIMIT_AS, ((MB + 500) << 20,) * 2)
    p = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, preexec_fn=limit)
    page, tick, peak, cpu, why = os.sysconf("SC_PAGE_SIZE"), os.sysconf("SC_CLK_TCK"), 0, 0, ""
    while p.poll() is None:
        try:
            peak = max(peak, int(open(f"/proc/{p.pid}/statm").read().split()[1]) * page >> 20)
            cpu = sum(map(int, open(f"/proc/{p.pid}/stat").read().rsplit(")", 1)[1].split()[11:13])) / tick
        except (OSError, IndexError): pass
        if cpu > SECONDS: why = "HANG"
        if peak > MB: why = "MEMORY"
        if why: p.kill(); p.wait(); break
        time.sleep(.005)
    err = p.stderr.read()[-200:].decode("utf-8", "replace").strip()
    if not why and p.returncode not in (0, 1): why = f"CRASH {p.returncode} {err}"
    return why, cpu, peak


if __name__ == "__main__":
    os.makedirs("target/h/pics", exist_ok=True); bad = 0
    for name, (make, what) in CASES.items():
        if opt["-k"] not in name or what != "text" and not LAYOUT: continue
        data, path = make(), f"target/h/{name}.pdf"; open(path, "wb").write(data)
        cmds = [[BIN, path, "-t", t] for t in "14"] if what == "text" else [[LAYOUT, path, what, *(["target/h/pics"] if what == "images" else [])]]
        for c in cmds:
            why, t, mb = run(c); bad += bool(why)
            print(f"{why.split()[0] if why else 'ok':7}{t:6.2f} s {mb:6} MB  {len(data):9} bytes  {name} {' '.join(c[2:])}  {why[5:] if why.startswith('CRASH') else ''}", flush=True)
        os.remove(path)
    print("BAD", bad); sys.exit(bool(bad))
