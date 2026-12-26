"""cases.py BINARY : what families.py leaves out - embedded CMaps, ToUnicode with 1-byte codes, CIDToGIDMap with
the font's own cmap, vertical metrics, lines and spaces, strings in every spelling."""
import sys,io,zlib
sys.path.insert(0,"tools/cjk"); from families import pdf,outs,lit,B
from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen
def st(b,d=b""): return b"<<%s/Length %d>>stream\n"%(d,len(b))+b+b"\nendstream"
def ttf(chars): # glyph k is chars[k-1]
    p=TTGlyphPen(None); p.moveTo((0,0)); p.lineTo((500,0)); p.lineTo((500,500)); p.closePath(); g=p.glyph()
    n=[".notdef"]+["g%d"%k for k in range(1,len(chars)+1)]
    f=FontBuilder(1000,isTTF=True); f.setupGlyphOrder(n); cm={}
    for k,cs in enumerate(chars):
        for c in cs: cm[ord(c)]=n[k+1]
    f.setupCharacterMap(cm); f.setupGlyf({x:g for x in n}); f.setupHorizontalMetrics({x:(600,0) for x in n}); f.setupHorizontalHeader(ascent=800,descent=-200)
    f.setupNameTable({}); f.setupOS2(); f.setupPost(); o=io.BytesIO(); f.save(o); return o.getvalue()
FD=b"<</Type/FontDescriptor/FontName/Foo/Flags 4/FontBBox[0 -200 1000 900]/Ascent 880/Descent -120/CapHeight 700/StemV 80/ItalicAngle 0/FontFile2 11 0 R>>"
T0=lambda enc,tu=b"":b"<</Type/Font/Subtype/Type0/BaseFont/Foo/Encoding %s/DescendantFonts[6 0 R]%s>>"%(enc,tu)
TU=b"/ToUnicode 12 0 R"
def tu(b,sp=b"<00> <ff>"): return st(b"/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /X def /CMapType 2 def 1 begincodespacerange "+sp+b" endcodespacerange "+b+b" endcmap end end")
def em(b,name=b"/X"): return st(b"/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName "+name+b" def /CMapType 1 def "+b+b" endcmap CMapName currentdict /CMap defineresource pop end end",b"/Type/CMap/CMapName%s/CIDSystemInfo<</Registry(Adobe)/Ordering(Identity)/Supplement 0>>"%name)
one=b"1 begincodespacerange <00> <ff> endcodespacerange 1 begincidrange <00> <ff> 0 endcidrange"
s=lambda t:b"BT /F1 10 Tf 300 700 Td "+t+b" ET"
jis=lambda t:t.encode("cp932")
uj=lambda t:t.encode("utf-16-be")
I=b"Identity"; J=b"Japan1"
C=[
 ("1-byte codes, ToUnicode",s(b"(AB\\)C) Tj"),b"10 0 R",I,b"",{10:em(one),5:T0(b"10 0 R",TU),12:tu(b"2 beginbfrange <41> <43> <0061> <29> <29> <2C7F> endbfrange")},"ab\u2c7fc"),
 ("1-byte codes, Tw",s(b"50 Tw (AB C) Tj 0 Tw (D) Tj"),b"10 0 R",I,b"/W[0[500] 32[250] 65[500 500 500 500]]",{10:em(one),5:T0(b"10 0 R",TU),12:tu(b"2 beginbfrange <41> <44> <0061> <20> <20> <0020> endbfrange")},"ab cd"),
 ("mixed embedded, usecmap",s(lit(b"A"+jis("日本")+b"B")+b" Tj"),b"10 0 R",J,b"",{10:em(b"/90ms-RKSJ-H usecmap 1 begincidchar <42> 264 endcidchar")},"A日本A"),
 ("embedded, UseCMap in dict",s(lit(jis("日本"))+b" Tj"),b"10 0 R",J,b"",{10:st(b"begincmap endcmap",b"/Type/CMap/CMapName/Y/UseCMap/90ms-RKSJ-H")},"日本"),
 ("embedded, UseCMap stream",s(lit(jis("日本A"))+b" Tj"),b"10 0 R",J,b"",{10:st(b"begincmap 1 begincidchar <41> 265 endcidchar endcmap",b"/Type/CMap/CMapName/Y/UseCMap 13 0 R"),13:em(b"/90ms-RKSJ-H usecmap")},"日本B"),
 ("ToUnicode wins, else CID",s(b"<82a0 82a2> Tj"),b"/90ms-RKSJ-H",J,b"",{5:T0(b"/90ms-RKSJ-H",TU),12:tu(b"1 beginbfchar <82a0> <0058> endbfchar",b"<8140> <fcfc>")},"Xい"),
 ("Identity-H, some ToUnicode",s(b"<034b 034d> Tj"),b"/Identity-H",J,b"",{5:T0(b"/Identity-H",TU),12:tu(b"1 beginbfchar <034b> <0058> endbfchar",b"<0000> <ffff>")},"Xい"),
 ("CIDToGIDMap + cmap",s(b"<0005 0006 0007> Tj"),b"/Identity-H",I,b"/CIDToGIDMap 13 0 R/DW 600",{6:None,7:FD,11:st(ttf(["a","\u00a0 ","\u2f00一","ж"])),13:st(bytes([0,0]*5+[0,4,0,3,0,1]))},"ж一a"),
 ("cmap, identity gids",s(b"<0001 0002 0003 0004> Tj"),b"/Identity-H",I,b"/CIDToGIDMap/Identity/DW 600",{6:None,7:FD,11:st(ttf(["a","\u00a0 ","\u2f00一","ж"]))},"a 一ж"),
 ("vertical, two lines",s(b"<"+uj("日本語").hex().encode()+b"> Tj -15 0 Td <"+uj("漢字").hex().encode()+b"> Tj"),b"/UniJIS-UTF16-V",J,b"",{},"日本語\n漢字"),
 ("vertical, pieces of a line",s(b"("+uj("日本").replace(b"\\",b"\\\\")+b") Tj 0 -20 Td <"+uj("漢字").hex().encode()+b"> Tj"),b"/UniJIS-UTF16-V",J,b"",{},"日本漢字"),
 ("vertical, gap",s(b"<"+uj("日本").hex().encode()+b"> Tj 0 -30 Td <"+uj("漢字").hex().encode()+b"> Tj"),b"/UniJIS-UTF16-V",J,b"",{},"日本 漢字"),
 ("vertical, W2",s(b"<"+uj("日本").hex().encode()+b"> Tj 0 -10 Td <"+uj("漢字").hex().encode()+b"> Tj"),b"/UniJIS-UTF16-V",J,b"/DW2[880 -500]",{},"日本漢字"),
 ("vertical, W2 array",s(b"<0001 0002> Tj 0 -10 Td <0003> Tj"),b"/Identity-V",J,b"/W2[1[-500 250 880 -500 250 880] 3 9 -500 250 880]",{}," !\""),
 ("vertical TJ",s(b"[<"+uj("日").hex().encode()+b"> 1000 <"+uj("本").hex().encode()+b"> -100 <"+uj("語").hex().encode()+b">] TJ"),b"/UniJIS-UTF16-V",J,b"",{},"日 本語"),
 ("vertical Tz, Tc",s(b"50 Tz -1 Tc <"+uj("日本").hex().encode()+b"> Tj 0 Tc 0 -22 Td <"+uj("語").hex().encode()+b"> Tj"),b"/UniJIS-UTF16-V",J,b"",{},"日本語"),
 ("modes mixed, Latin turned",b"BT /F1 10 Tf 300 700 Td <"+uj("日本").hex().encode()+b"> Tj ET BT /F2 10 Tf 0 -1 1 0 297 680 Tm (ABC) Tj ET",b"/UniJIS-UTF16-V",J,b"",{},"日本ABC"),
 ("hex, odd and spaced",s(b"<65 E5 6\n72C 8 A 9 E> Tj <65E5 672> Tj"),b"/UniJIS-UTF16-H",J,b"",{},"日本語日\u6720"),
 ("identity hex, odd",s(b"<034b 034c 0 3 4 d 034> Tj"),b"/Identity-H",J,b"",{},"あぃいｑ"),
]
if __name__=="__main__":
    bad=0
    for n,c,enc,coll,w,x,want in C:
        if x.get(6,0) is None: x[6]=b"<</Type/Font/Subtype/CIDFontType2/BaseFont/Foo/CIDSystemInfo<</Registry(Adobe)/Ordering(Identity)/Supplement 0>>/FontDescriptor 7 0 R%s>>"%w
        a,p,m=outs(pdf(c,enc,coll,w,x)); ok=a==want; bad+=not ok
        print("ok  " if ok else "BAD ",f"{n:28}",repr(want),"" if ok else "got "+repr(a),"| pdfium",repr(p.replace("\r","")),"| mupdf",repr(m.rstrip("\n")))
    print("bad",bad)
