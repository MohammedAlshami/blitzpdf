"""mutate.py PACK N [SEED] : N damaged PDFs in one file, for the `fuzz` example.

Flipping bytes of a finished PDF mostly breaks its compression, and what lies behind is never reached. So the damage is done to the
objects while they are still text: numbers, names, references, operators, font programs, index rows. Then the streams are compressed
again and a correct index is written, or a slightly wrong one. PACK is a row of (u32 length, file)."""
import hashlib, random, re, struct, sys, zlib
try: from cryptography.hazmat.primitives.ciphers import Cipher, algorithms, modes
except ImportError: Cipher = None  # then only RC4


def sfnt(tables):
    out, at = b"\0\1\0\0" + len(tables).to_bytes(2, "big") + bytes(6), 12 + 16 * len(tables); body = b""
    for t, b in tables.items(): out += t + bytes(4) + (at + len(body)).to_bytes(4, "big") + len(b).to_bytes(4, "big"); body += b
    return out + body


ODD = [b"0", b"-1", b"1", b"2", b"7", b"16", b"255", b"256", b"257", b"4095", b"32767", b"65535", b"65536", b"16777217", b"2147483647", b"2147483648", b"4294967295",
       b"4294967296", b"9223372036854775807", b"18446744073709551615", b"-9223372036854775808", b"99999999999999999999999", b".", b"-.", b"0.00000000000000001", b"1e9",
       b"3" * 40, b"340282350000000000000000000000000000000", b"-999999999.9", b"1.5.5", b"--3"]
WORDS = [b"q", b"Q", b"cm", b"BT", b"ET", b"Tf", b"Tj", b"TJ", b"'", b'"', b"Td", b"TD", b"Tm", b"T*", b"Tc", b"Tw", b"Tz", b"TL", b"Ts", b"Do", b"BI", b"ID", b"EI", b"BDC", b"BMC", b"EMC",
         b"[", b"]", b"(", b")", b"<", b">", b"<<", b">>", b"%", b"\\", b"/", b"#", b"re", b"f", b"W", b"n", b"R", b"null", b"true", b"obj", b"endobj", b"stream", b"endstream",
         b"beginbfchar", b"beginbfrange", b"endbfrange", b"begincidrange", b"begincodespacerange", b"usecmap", b"<ffff>", b"<00>", b"<D835DC34>", b"\n", b" " * 40, b"\0" * 9]
NAMES = b"Type Pages Page Kids Count Parent Contents Resources Font XObject Subtype Form Image Type0 Type1 Type3 TrueType CIDFontType2 FontFile FontFile2 FontFile3 FontDescriptor ToUnicode Encoding " \
        b"Differences BaseEncoding DescendantFonts W W2 DW DW2 CIDToGIDMap CIDSystemInfo Ordering Identity-H Identity-V UniJIS-UTF16-H 90ms-RKSJ-H Filter FlateDecode LZWDecode ASCII85Decode ASCIIHexDecode RunLengthDecode " \
        b"DCTDecode JBIG2Decode CCITTFaxDecode JPXDecode Crypt DecodeParms Predictor Columns Colors BitsPerComponent Width Height ColorSpace Indexed ICCBased Separation DeviceN DeviceRGB DeviceCMYK SMask Decode ImageMask " \
        b"Matrix BBox Length First N ObjStm XRef Index Prev Size Root Encrypt ActualText MCID OCGs OC OCProperties Annots Rect A URI S GoTo D Dest Names Dests Outlines Title Next StructTreeRoot K Pg RoleMap Rotate MediaBox CropBox".split()
TOKEN = re.compile(rb"/[^\s()<>\[\]{}/%]*|\d+ 0 R|[-+.\d]+|<<|>>|[\[\]<>()]|[^\s()<>\[\]{}/%]+|\s+|.", re.S)


def type1(r):
    """A small Type 1 program with two glyphs, a subroutine and an accent."""
    def enc(b, k):
        o = bytearray()
        for c in b:
            o.append(c ^ k >> 8); k = ((o[-1] + k) * 52845 + 22719) & 0xffff
        return bytes(o)
    num = lambda *v: b"".join(bytes([x + 139]) if -107 <= x <= 107 else b"\xff" + struct.pack(">i", x) for x in v)
    box = num(0, 500) + b"\x0d" + num(50, 0) + b"\x15" + num(400) + b"\x06" + num(700) + b"\x07" + num(-400) + b"\x06\x09\x0e"
    call = num(0, 500) + b"\x0d" + num(0) + b"\x0a\x0e"
    seac = num(0, 500) + b"\x0d" + num(0, 10, 10, 65, 66) + b"\x0c\x06"
    glyphs = {b".notdef": box, b"A": box, b"B": call, b"Aacute": seac}
    if r.random() < .5:
        k = r.choice(list(glyphs)); g = bytearray(glyphs[k]); g[r.randrange(len(g))] = r.randrange(256); glyphs[k] = bytes(g)
    cs = b"".join(b"/%s %d RD %s ND\n" % (k, len(v) + 4, enc(b"xxxx" + v, 4330)) for k, v in glyphs.items())
    sub = enc(b"xxxx" + num(50, 0) + b"\x15" + num(300) + b"\x06" + num(300) + b"\x07\x0b", 4330)
    body = b"xxxxdup /Private 8 dict dup begin /lenIV 4 def /Subrs 1 array\ndup 0 %d RD %s NP\n/CharStrings 4 dict dup begin\n%s end" % (len(sub), sub, cs)
    if r.random() < .5: body = damage(r, body)
    return b"%!PS-AdobeFont-1.0: X\n/FontMatrix [0.001 0 0 0.001 0 0] def /Encoding 256 array\ndup 65 /A put\ndup 66 /B put\ndup 67 /Aacute put\nreadonly def\ncurrentfile eexec\n" + enc(body, 55665)


def cff(r, cid=False):
    def index(items):
        if not items: return b"\0\0"
        out, at = b"", 1
        for x in items: out += at.to_bytes(2, "big"); at += len(x)
        return len(items).to_bytes(2, "big") + b"\2" + out + at.to_bytes(2, "big") + b"".join(items)
    n28 = lambda v: b"\x1c" + struct.pack(">h", v)
    glyph = n28(50) + n28(0) + b"\x15" + n28(400) + b"\6" + n28(700) + b"\7" + n28(-400) + b"\6\x0e"
    calls = n28(-107) + b"\x0a\x0e"
    chars = index([b"\x0e", glyph, calls, n28(1) * 14 + b"\x08\x0e"])
    subrs = index([n28(9) + n28(9) + b"\x15" + n28(9) * 6 + b"\x08\x0b"])
    head, names, strings = b"\1\0\4\2", index([b"X"]), index([b"alpha", b"extra"])
    charset, enc = b"\0" + struct.pack(">HHH", 34, 35, 391), b"\0\3ABC"
    def top(a, b, c, d):
        t = (n28(391) + n28(392) + n28(0) + b"\x0c\x1e" if cid else b"") + n28(a) + b"\x0f" + n28(b) + b"\x10" + n28(c) + b"\x11" + n28(4) + n28(d) + b"\x12"
        return index([t + (n28(d) + b"\x0c\x24" + n28(a) + b"\x0c\x25" if cid else b"")])
    base = len(head + names + top(0, 0, 0, 0) + strings + index([]))
    a = base; b = a + len(charset); c = b + len(enc); d = c + len(chars)
    f = bytearray(head + names + top(a, b, c, d) + strings + index([]) + charset + enc + chars + n28(4) + b"\x13" + subrs)
    for _ in range(r.choice([0, 0, 1, 1, 3])): f[r.randrange(len(f))] = r.choice([0, 1, 255, 128, r.randrange(256)])
    return bytes(f)


def truetype(r):
    pt = lambda n, xy: struct.pack(">hhhhh", 1, 0, 0, 500, 700) + struct.pack(">HH", n - 1, 0) + b"\1" * n + b"".join(struct.pack(">h", v) for v in xy)
    square = pt(4, (50, 400, 0, -400, 0, 0, 700, 0))
    comp = struct.pack(">hhhhh", -1, 0, 0, 500, 700) + struct.pack(">HHbb", 0x22, 1, 10, 10) + struct.pack(">HHhhh", 0x0b, 1, 5, 5, 0x2000)
    g, loca = b"", [0]
    for x in (b"", square, comp, square): g += x + b"\0" * (len(x) % 2); loca.append(len(g))
    head = bytearray(54); head[18:20] = b"\3\xe8"; head[51] = 1
    seg = struct.pack(">HHHHHHH", 4, 32, 0, 4, 4, 1, 0) + struct.pack(">HHHHHHHHH", 67, 0xffff, 0, 65, 0xffff, 65536 - 64, 1, 0, 0)
    cmap = struct.pack(">HHHHI", 0, 1, 3, 1, 12) + seg
    f = bytearray(sfnt({b"cmap": cmap, b"glyf": g, b"head": bytes(head), b"loca": b"".join(x.to_bytes(4, "big") for x in loca)}))
    for _ in range(r.choice([0, 0, 1, 2, 5])): f[r.randrange(len(f))] = r.choice([0, 1, 255, 127, r.randrange(256)])
    return bytes(f)


CONTENT = b"""/Artifact BMC q 1 0 0 1 10 20 cm BT /F1 12 Tf 50 700 Td (Hello \\(world\\) \\101\\n) Tj 0 -14 TD [(ker) -250 (ned) 30.5 (x)] TJ T* (next) ' 1 2 (quote) " ET Q EMC
/Span <</ActualText (fi) /MCID 3>> BDC BT /F2 9 Tf 1 0 0 1 60 600 Tm <004100420043> Tj /F3 9 Tf (ABC) Tj /F4 10 Tf [(AB) -900 (C)] TJ ET EMC /OC /P1 BDC (hidden) Tj EMC
q 0.5 0 0 0.5 0 0 cm /X1 Do Q /I1 Do /I2 Do BI /W 4 /H 4 /BPC 8 /CS /G ID 0123456789abcdef EI
/P <</MCID 0>> BDC BT /F1 10 Tf 50 500 Td (Table 1. Results) Tj 0 -20 Td (a) Tj 90 0 Td (b) Tj -90 -12 Td (c) Tj 90 0 Td (d) Tj -90 -12 Td (e) Tj 90 0 Td (1.5) Tj ET EMC
50 490 200 0.5 re f 50 440 200 0.5 re f 0 0 m 100 0 l 100 50 l h S 10 10 50 50 re W n 1 0 0 rg /G1 gs BT /F5 11 Tf 3 Tr 2 Tc 1 Tw 90 Tz 3 Ts 14 TL <82a0> Tj /F6 8 Tf (\\327\\220A) Tj ET
0.1 0.2 0.3 0.4 k 5 w /CS0 cs 0.5 sc BT /F1 10 Tf -1 0 0 1 300 300 Tm (back) Tj 0 1 -1 0 9 9 Tm (up) Tj ET
"""
TOUNI = b"/CIDInit /ProcSet findresource begin 1 begincodespacerange <0000> <ffff> endcodespacerange 2 beginbfchar <0041> <0041> <0042> <D835DC34> endbfchar 3 beginbfrange <0043> <0050> <0061> " \
        b"<0060> <0062> [<0066006c> <0031> <05D0>] <0070> <0079> <004100420043004400450046> endbfrange endcmap"
CMAP = b"/CIDInit begincmap /WMode 0 def 2 begincodespacerange <00> <80> <8140> <9ffc> endcodespacerange 2 begincidrange <20> <7e> 231 <8140> <817e> 633 endcidrange 1 begincidchar <82a0> 843 endcidchar endcmap"


def seed(r):
    """Objects as (dictionary without /Length and /Filter, data or None)."""
    o, st = {}, lambda d, b: (d, b)
    o[1] = (b"<</Type/Catalog/Pages 2 0 R/Outlines<</First 30 0 R/Last 30 0 R>>/Names<</Dests 32 0 R>>/OCProperties<</OCGs[33 0 R]/D<</OFF[33 0 R]>>>>/StructTreeRoot 34 0 R>>", None)
    o[2] = (b"<</Type/Pages/Count 3/Kids[3 0 R 4 0 R 36 0 R]/MediaBox[0 0 612 792]/Resources 5 0 R>>", None)
    o[3] = (b"<</Type/Page/Parent 2 0 R/Contents 6 0 R/Annots[31 0 R]/CropBox[0 0 600 780]>>", None)
    o[4] = (b"<</Type/Page/Parent 2 0 R/Contents[6 0 R 7 0 R]/Rotate 90>>", None)
    o[36] = (b"<</Type/Page/Parent 2 0 R/Contents 7 0 R/Resources<</Font<</F1 10 0 R>>>>>>", None)
    o[5] = (b"<</Font<</F1 10 0 R/F2 11 0 R/F3 12 0 R/F4 13 0 R/F5 14 0 R/F6 15 0 R>>/XObject<</X1 8 0 R/I1 20 0 R/I2 21 0 R>>/Properties<</P1 33 0 R>>/ExtGState<</G1<</Font[10 0 R 7]>>>>>>", None)
    big = r.random() < .15  # long enough to be read in windows
    o[6] = st(b"<<>>", CONTENT * (r.choice([60, 200]) if big else 1))
    o[7] = st(b"<<>>", b"BT /F1 12 Tf 50 650 Td (second) Tj /X1 Do ET " * r.choice([1, 3]))
    o[8] = st(b"<</Type/XObject/Subtype/Form/BBox[0 0 500 500]/Matrix[1 0 0 1 5 5]/Resources 5 0 R/OC 33 0 R>>", b"BT /F1 8 Tf 9 9 Td (form) Tj ET /I1 Do /X1 Do")
    o[10] = (b"<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding<</BaseEncoding/WinAnsiEncoding/Differences[1/fi/f_f_i 65/A/uni20AC/alpha/C20/g123]>>>>", None)
    o[11] = (b"<</Type/Font/Subtype/Type0/BaseFont/X/Encoding/Identity-H/DescendantFonts[16 0 R]/ToUnicode 22 0 R>>", None)
    o[12] = (b"<</Type/Font/Subtype/TrueType/BaseFont/ABCDEF+Y/FirstChar 65/LastChar 67/Widths[500 600 700]/FontDescriptor 17 0 R>>", None)
    o[13] = (b"<</Type/Font/Subtype/Type1/BaseFont/Z/FirstChar 65/Widths[500 24 0 R 700]/FontDescriptor 18 0 R>>", None)
    o[14] = (b"<</Type/Font/Subtype/Type0/BaseFont/J/Encoding 23 0 R/DescendantFonts[25 0 R]>>", None)
    o[15] = (b"<</Type/Font/Subtype/Type1/BaseFont/H/FontDescriptor 19 0 R/Encoding<</Differences[65/A]>>>>", None)
    o[16] = (b"<</Type/Font/Subtype/CIDFontType2/BaseFont/X/DW 1000/W[65[500 600] 70 80 300]/CIDSystemInfo<</Ordering(Identity)>>/FontDescriptor 17 0 R/CIDToGIDMap 26 0 R>>", None)
    o[17] = (b"<</Type/FontDescriptor/FontName/X/Flags 4/FontFile2 27 0 R>>", None)
    o[18] = (b"<</Type/FontDescriptor/FontName/Z/Flags 4/FontFile3 28 0 R>>", None)
    o[19] = (b"<</Type/FontDescriptor/FontName/H/Flags 4/FontFile 29 0 R>>", None)
    o[20] = st(b"<</Subtype/Image/Width 8/Height 4/BitsPerComponent 8/ColorSpace/DeviceRGB/DecodeParms<</Predictor 15/Colors 3/Columns 8>>/SMask 35 0 R>>", (b"\2" + bytes(range(24))) * 4)
    o[21] = st(b"<</Subtype/Image/Width 9/Height 4/BitsPerComponent %d/ColorSpace %s>>" % (r.choice([1, 2, 4, 8, 16]), r.choice([b"[/Indexed/DeviceCMYK 3<000102030405060708090a0b0c0d0e0f>]", b"[/Separation/X/DeviceGray 9 0 R]", b"[/DeviceN[/A/B/C]/DeviceRGB 9 0 R]", b"/DeviceCMYK"])), bytes(range(200)))
    o[35] = st(b"<</Subtype/Image/Width 8/Height 4/BitsPerComponent 8/ColorSpace/DeviceGray>>", bytes(32))
    o[22], o[23] = st(b"<<>>", TOUNI), st(b"<</Type/CMap/CMapName/Q/UseCMap/%s>>" % r.choice([b"90ms-RKSJ-H", b"Identity-H", b"UniJIS-UTF16-H"]), CMAP)
    o[24] = (b"650", None)
    o[25] = (b"<</Type/Font/Subtype/CIDFontType0/BaseFont/J/CIDSystemInfo<</Registry(Adobe)/Ordering(Japan1)>>/W2[1[-500 1 2]]/DW2[880 -1000]>>", None)
    o[26], o[27], o[28], o[29] = st(b"<<>>", bytes(2 * 65) + b"\0\1\0\2\0\3"), st(b"<<>>", truetype(r)), st(b"<</Subtype/Type1C>>", cff(r, r.random() < .3)), st(b"<</Length1 200>>", type1(r))
    o[30] = (b"<</Title(One)/Dest[3 0 R/XYZ 0 700 0]/Next 30 0 R/First 31 0 R>>", None)
    o[31] = (b"<</Subtype/Link/Rect[50 500 90 510]/A<</S/GoTo/D(there)>>/Title<FEFF0041>>>", None)
    o[32] = (b"<</Names[(there)[4 0 R/FitH 500]]/Kids[32 0 R]>>", None)
    o[33] = (b"<</Type/OCG/Name(L)/OCGs[33 0 R]/ActualText(x)>>", None)
    o[34] = (b"<</Type/StructTreeRoot/RoleMap<</T1/H1/H1/T1>>/K[<</S/T1/Pg 3 0 R/K[0 3 34 0 R<</Type/MCR/MCID 1>>]>>]>>", None)
    return o


def damage(r, b):
    """A few changes to text made of PDF tokens, or to bytes."""
    for _ in range(r.choice([1, 1, 2, 4, 12])):
        if not b: return b
        t = TOKEN.findall(b) if len(b) < 60_000 else None
        k = r.random()
        if t is None or k < .15:
            p = r.randrange(len(b)); n = r.choice([1, 1, 2, 9, 300])
            b = r.choice([b[:p] + bytes([r.randrange(256)]) + b[p + 1:], b[:p] + b[p + n:], b[:p] + b[max(0, p - n):p] * r.choice([1, 2, 60]) + b[p:], b[:p], b[:p] + r.choice(ODD + WORDS) + b[p:]])
            continue
        p = r.randrange(len(t)); x = t[p]
        if k < .55:  # another one of the same kind
            if re.fullmatch(rb"\d+ 0 R", x): t[p] = b"%d 0 R" % r.randrange(1, 40)
            elif x[:1] in b"0123456789+-.": t[p] = r.choice(ODD)
            elif x[:1] == b"/": t[p] = b"/" + r.choice(NAMES) if r.random() < .7 else r.choice([b"/", b"/#41", b"/" + b"N" * r.choice([9, 300, 5000]), b"/uni" + b"0041" * 300, b"/a_b_c_d_e_f_g"])
            elif not x.isspace(): t[p] = r.choice(WORDS)
        elif k < .65: t[p] = b""
        elif k < .75: t[p] = x * r.choice([2, 30, 3000 if len(x) < 9 else 3])
        elif k < .85: t.insert(p, b" " + r.choice(ODD + WORDS + [b"/" + n for n in NAMES] + [b"%d 0 R" % r.randrange(1, 40)]) + b" ")
        else:
            q = r.randrange(len(t)); n = r.choice([1, 3, 20]); t[p:p] = t[q:q + n]
        b = b"".join(t)[:400_000]
    return b


def lzw(d):
    """Valid LZW without compression: 9-bit codes, cleared often."""
    bits = "".join(("100000000" if i % 200 == 0 else "") + f"{c:09b}" for i, c in enumerate(d)) + "100000001"
    bits += "0" * (-len(bits) % 8); return int(bits, 2).to_bytes(len(bits) // 8, "big") if bits else b""


FILL = bytes.fromhex("28BF4E5E4E758A4164004E56FFFA01082E2E00B6D0683E802F0CA9FE6453697A")


def rc4(k, d):
    s, j, o = list(range(256)), 0, bytearray()
    for i in range(256): j = (j + s[i] + k[i % len(k)]) & 255; s[i], s[j] = s[j], s[i]
    i = j = 0
    for b in d: i = (i + 1) & 255; j = (j + s[i]) & 255; s[i], s[j] = s[j], s[i]; o.append(b ^ s[(s[i] + s[j]) & 255])
    return bytes(o)


def aes(k, iv, d):
    e = Cipher(algorithms.AES(k), modes.CBC(iv)).encryptor(); return e.update(d) + e.finalize()


def lock(r):
    """Encryption with an empty password: the dictionary, and what encrypts the data of object n."""
    md5 = lambda b: hashlib.md5(b).digest()
    kind = r.choice(["40", "128", "V2", "AESV2", "R5", "R6"] if Cipher else ["40", "128", "V2"])
    hexed = lambda **e: b"".join(b"/%s<%s>" % (k.encode(), v.hex().encode()) for k, v in e.items())
    if kind[0] == "R":
        def digest(salt):
            k, i = hashlib.sha256(salt).digest(), 0
            while kind == "R6":
                e = aes(k[:16], k[16:32], k * 64); k = [hashlib.sha256, hashlib.sha384, hashlib.sha512][sum(e[:16]) % 3](e).digest(); i += 1
                if i >= 64 and e[-1] <= i - 32: break
            return k[:32]
        key, a, b = r.randbytes(32), r.randbytes(8), r.randbytes(8)
        d = b"<</Filter/Standard/V 5/R %s/Length 256/P -44/CF<</StdCF<</CFM/AESV3>>>>/StmF/StdCF/StrF/StdCF" % kind[1:].encode()
        d += hexed(O=bytes(48), OE=bytes(32), U=digest(a) + a + b, UE=aes(digest(b), bytes(16), key), Perms=aes(key, bytes(16), b"\xd4\xff\xff\xff\xff\xff\xff\xffTadbrand"))
    else:
        rev, n = {"40": (2, 5), "128": (3, 16)}.get(kind, (4, 16)); O = r.randbytes(32)
        key = md5(FILL + O + b"\xd4\xff\xff\xff" + bytes(range(16)))
        for _ in range(50 if rev > 2 else 0): key = md5(key[:n])
        key = key[:n]
        if rev == 2: U = rc4(key, FILL)
        else:
            U = md5(FILL + bytes(range(16)))
            for i in range(20): U = rc4(bytes(c ^ i for c in key), U)
            U += bytes(16)
        d = b"<</Filter/Standard/V %d/R %d/Length %d/P -44" % ({2: 1, 3: 2, 4: 4}[rev], rev, 8 * n) + hexed(O=O, U=U)
        if rev == 4: d += b"/CF<</StdCF<</CFM/%s/Length 16>>>>/StmF/StdCF/StrF/StdCF" % kind.encode()
    def seal(num, b):
        if kind[0] != "R": k = md5(key + struct.pack("<I", num)[:3] + b"\0\0" + (b"sAlT" if kind == "AESV2" else b""))[:min(16, len(key) + 5)]
        else: k = key
        if kind[0] not in "RA": return rc4(k, b)
        p = 16 - len(b) % 16; b = bytes(16) + aes(k, bytes(16), b + bytes([p]) * p)
        return b[:r.randrange(len(b) + 1)] if r.random() < .03 else b
    return d + b">>", seal


def pack(r, d, b, seal=lambda b: b):
    """The stream object, by one of the ways to encode it."""
    k = r.random(); f = b"/Filter/FlateDecode"
    if k < .72: b = zlib.compress(b, r.choice([0, 1, 9]))
    elif k < .8: f = b""
    elif k < .85: b, f = zlib.compress(b).hex().encode() + b">", b"/Filter[/ASCIIHexDecode/FlateDecode]"
    elif k < .9: b, f = lzw(b[:20000]), b"/Filter/LZWDecode"
    elif k < .95: b, f = b"".join(bytes([len(b[i:i + 128]) - 1]) + b[i:i + 128] for i in range(0, len(b), 128)) + b"\x80", b"/Filter/RunLengthDecode"
    else: c = zlib.compressobj(9, 8, -15, 9, zlib.Z_HUFFMAN_ONLY); b = b"\x78\x9c" + c.compress(b) + c.flush()
    if r.random() < .06 and b:  # damage inside the compressed data
        b = bytearray(b)
        for _ in range(r.choice([1, 4])): b[r.randrange(len(b))] ^= 1 << r.randrange(8)
        b = bytes(b[:r.randrange(1, len(b) + 1)] if r.random() < .3 else b)
    b = seal(b)
    n = len(b) if r.random() < .95 else r.choice([0, 1, len(b) + 9, 1 << 40])
    d = d.rstrip()
    return (d[:-2] if d.endswith(b">>") else d) + b"/Length %d%s>>stream\n" % (n, f) + b + b"\nendstream"


def write(r, o):
    out, at, inner, enc, seal = bytearray(b"%PDF-1.7\n"), {}, {}, b"", lambda n, b: b
    if r.random() < .2:
        d, seal = lock(r); d = damage(r, d) if r.random() < .15 else d
        o = {**o, 89: (d, None)}; enc = b"/ID[<%s><00>]/Encrypt 89 0 R" % bytes(range(16)).hex().encode()
    lone = [n for n, (d, b) in o.items() if b is None and n != 89]
    streams = r.random() < .4  # an index stream, and dictionaries in object streams
    if streams:
        some = r.sample(lone, len(lone) * 2 // 3)
        for i, n in enumerate(some): inner[n] = i
        head, body = b"", b""
        for n in some: head += b"%d %d " % (n, len(body)); body += o[n][0] + b" "
        o = {**{n: x for n, x in o.items() if n not in inner}, 90: (b"<</Type/ObjStm/N %d/First %d>>" % (len(some), len(head)), damage(r, head) + body if r.random() < .1 else head + body)}
    order = list(o); r.shuffle(order)
    for n in order:
        d, b = o[n]; at[n] = len(out)
        out += b"%d 0 obj\n" % n + (d if b is None else pack(r, d, b, lambda b: seal(n, b))) + b"\nendobj\n"
    for n in list(at):
        if r.random() < .004: at[n] = r.choice([0, at[n] + 1, len(out), 9999999999])
    x = len(out); root = b"/Root 1 0 R"
    if streams:
        w = r.choice([(1, 4, 2), (1, 3, 1), (2, 4, 2), (1, 8, 2)]); size = 92
        put = lambda *v: b"".join((x & (1 << 8 * k) - 1).to_bytes(k, "big") for x, k in zip(v, w))
        rows = [put(1, at[n], 0) if n in at else put(2, 90, inner[n]) if n in inner else put(0, 0, 0) for n in range(size)]; rows[91] = put(1, x, 0)
        up = r.random() < .5; k = sum(w); data = b"".join(rows); parm = b""
        if up:
            prev, data = bytes(k), b""
            for q in rows: data += b"\2" + bytes((a - c) & 255 for a, c in zip(q, prev)); prev = q
            parm = b"/DecodeParms<</Predictor 12/Columns %d>>" % k
        if r.random() < .08: data = damage(r, data)
        d = b"/Type/XRef/Size %d/W[%d %d %d]%s%s%s" % (size, *w, root, enc, parm); c = zlib.compress(data)
        if r.random() < .1: d = damage(r, d)
        out += b"91 0 obj<<%s/Filter/FlateDecode/Length %d>>stream\n" % (d, len(c)) + c + b"\nendstream endobj\n"
    else:
        size = max(at) + 1; t = b"xref\n0 %d\n" % size + b"".join(b"%010d 00000 n \n" % at[n] if n in at else b"0000000000 65535 f \n" for n in range(size))
        t += b"trailer\n<</Size %d%s%s>>\n" % (size, root, enc)
        out += damage(r, t) if r.random() < .06 else t
    return bytes(out + b"startxref\n%d\n%%%%EOF\n" % x)


def mutant(k):
    r = random.Random(k); o = seed(r)
    for _ in range(r.choice([0, 1, 1, 1, 2, 3, 6])):
        n = r.choice(list(o)); d, b = o[n]
        if b is not None and r.random() < .7: b = damage(r, b)
        else: d = damage(r, d)
        o[n] = (d, b)
    if r.random() < .05: o[r.choice(list(o))] = o[r.choice(list(o))]
    f = write(r, o)
    if r.random() < .05: f = f[:r.randrange(len(f))]
    return f


if __name__ == "__main__":
    first = int(sys.argv[3]) if len(sys.argv) > 3 else 0
    with open(sys.argv[1], "wb") as out:
        for k in range(int(sys.argv[2])): f = mutant(first + k); out.write(struct.pack("<I", len(f)) + f)
