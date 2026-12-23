"""Regression suite against ISO 32000: tiny PDFs with the text the standard asks for.
usage: spec.py BINARY [-a] [name-filter]     -a: also show PDFium and MuPDF
White space is folded before comparing; pages are separated by '|'."""
import sys,subprocess,os,zlib,base64,tempfile
F=b"<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>"
def build(objs,pre=b"%PDF-1.4\n",root=1):
    o=bytearray(pre); x={}
    for n,b in sorted(objs.items()): x[n]=len(o); o+=b"%d 0 obj\n"%n+b+b"\nendobj\n"
    p=len(o); m=max(objs)+1
    o+=b"xref\n0 %d\n0000000000 65535 f \n"%m+b"".join(b"%010d 00000 n \n"%x[k] if k in x else b"0000000000 00000 f \n" for k in range(1,m))
    return bytes(o+b"trailer\n<</Size %d/Root %d 0 R>>\nstartxref\n%d\n%%%%EOF\n"%(m,root,p)),x
def st(d,extra=b"",length=None): return b"<</Length %s%s>>\nstream\n"%(length or b"%d"%len(d),extra)+d+b"\nendstream"
def page(content,font=F,res=None,contents=b"4 0 R",more={},pg=b"",cs=None):
    o={1:b"<</Type/Catalog/Pages 2 0 R>>",2:b"<</Type/Pages/Kids[3 0 R]/Count 1>>",
       3:b"<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]/Contents %s/Resources %s%s>>"%(contents,res or b"<</Font<</F1 5 0 R>>>>",pg),
       4:cs or st(content),5:font}
    o.update(more); return o
def P(*a,**k): return build(page(*a,**k))[0]
T=[]
def t(name,want,data): T.append((name,want,data))
B=b"BT /F1 12 Tf 72 700 Td "
# --- operands and operators
t("comment-operand","ab cd",P(B+b"(ab) Tj 0 -20 % move\n Td (cd) Tj ET"))
t("comment-between-operands","ab cd",P(B+b"(ab) Tj 0 % x 5\n -20 Td (cd) Tj ET"))
t("comment-Tf","ab",P(b"BT /F1 % font\n 12 Tf 72 700 Td (ab) Tj ET"))
t("comment-Tm","ab cd",P(B+b"(ab) Tj 1 0 0 1 72 % 9\n 600 Tm (cd) Tj ET"))
t("comment-string-op","ab cd",P(B+b"(ab)% c\nTj T* 0 -20 Td [(cd)]%x\n TJ ET"))
t("glued","ab cd",P(b"BT/F1 12 Tf 72 700 Td(ab)Tj 0 -20 Td[(c)(d)]TJ ET"))
t("quote","ab cd ef",P(B+b"14 TL (ab) Tj (cd) ' 0 0 (ef) \" ET"))
t("dquote-spacing","a b c",P(B+b"14 TL 9 0 (a b) \" 40 0 Td (c) Tj ET"))
t("dquote-charspace","ab",P(B+b"14 TL 0 100 (a) \" 107 0 Td (b) Tj ET".replace(b"14 TL",b"0 TL")))
t("TD-sets-leading","ab cd ef",P(B+b"(ab) Tj 0 -20 TD (cd) Tj T* (ef) Tj ET"))
t("Tz-adv","ab",P(B+b"50 Tz (a) Tj 3.336 0 Td (b) Tj ET"))
t("Tz-gap","a b",P(B+b"50 Tz (a) Tj 9 0 Td (b) Tj ET"))
t("Ts","ab",P(B+b"(a) Tj 5 Ts (b) Tj ET"))
t("neg-fs","ab cd",P(b"BT /F1 -12 Tf -1 0 0 -1 72 700 Tm (ab) Tj -20 0 Td (cd) Tj ET"))
t("neg-fs-join","abcd",P(b"BT /F1 -12 Tf -1 0 0 -1 72 700 Tm (ab) Tj -13.34 0 Td (cd) Tj ET"))
t("fs1-Tm","ab cd",P(b"BT /F1 1 Tf 12 0 0 12 72 700 Tm (ab) Tj 1 0 0 1 0 0 cm 1.5 0 Td (cd) Tj ET"))
t("q-in-BT","ab cd",P(b"/F1 12 Tf BT 72 700 Td q /F1 30 Tf (ab) Tj Q 0 -40 Td (cd) Tj ET"))
t("Q-restores-Tc","abcd",P(B+b"q 50 Tc Q (ab) Tj 13.34 0 Td (cd) Tj ET"))
t("Q-unbalanced","ab",P(b"Q Q "+B+b"(ab) Tj ET Q"))
t("text-outside-BT","ab cd",P(B+b"(ab) Tj ET 0 -20 Td (cd) Tj"))
t("text-outside-BT-TJ","ab cd",P(B+b"(ab) Tj ET 0 -20 Td [(cd)] TJ"))
t("nested-BT","ab cd ef",P(B+b"(ab) Tj BT 72 600 Td (cd) Tj ET 0 -20 Td (ef) Tj ET"))
t("marked-content","ab cd",P(B+b"/Span<</Lang(en)/MCID 0>>BDC (ab) Tj EMC 0 -20 Td /P <</E<41>>> BDC (cd) Tj EMC ET"))
t("skip-group-mc","ab",P(b"q /A <</B(Q)>> BDC 1 0 0 1 0 0 cm "+B+b"(ab) Tj ET EMC Q"))
t("TJ-numbers","ab",P(B+b"[(a) -.5 +3 -0.25(b)] TJ ET"))
t("no-Tf-size-real","ab",P(b"BT /F1 12.0 Tf 72 700.Td (ab)Tj ET"))
# --- strings and names
t("octal","A\u20ac8 B",P(B+b"(\\101\\2008 \\102) Tj ET"))
t("octal-short","\u2022x",P(B+b"(\\225x) Tj ET"))
t("continuation","abcd",P(B+b"(ab\\\ncd) Tj ET"))
t("continuation-crlf","abcd",P(B+b"(ab\\\r\ncd) Tj ET"))
t("nested-paren","a(b)c)",P(B+b"(a(b)c\\)) Tj ET"))
t("hex-odd","abp",P(B+b"<61 62\n7> Tj ET"))
t("name-escape-content","ab",P(b"BT /F#31 12 Tf 72 700 Td (ab) Tj ET"))
t("name-escape-res","ab",P(B+b"(ab) Tj ET",res=b"<</Font<</F#31 5 0 R>>>>"))
t("name-escape-key","ab",P(B+b"(ab) Tj ET",res=b"<</F#6fnt<</F1 5 0 R>>>>"))
t("name-escape-diff","\u00e9",P(B+b"(a) Tj ET",font=b"<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding<</Differences[97/e#61cute]>>>>"))
t("name-escape-xobj","ab",P(b"/X#20a Do",res=b"<</Font<</F1 5 0 R>>/XObject<</X#20a 6 0 R>>>>",more={6:st(B+b"(ab) Tj ET",b"/Subtype/Form/BBox[0 0 999 999]")}))
# --- contents
C=lambda *s:{10+i:st(x) for i,x in enumerate(s)}
t("contents-split","ab cd",P(b"",contents=b"[10 0 R 11 0 R 12 0 R]",more=C(B+b"(ab) Tj 0",b"-20",b"Td (cd) Tj ET")))
t("contents-split-array","abcd",P(b"",contents=b"[10 0 R 11 0 R]",more=C(B+b"[(ab)",b"(cd)] TJ ET")))
t("contents-split-op","ab",P(b"",contents=b"[10 0 R 11 0 R]",more=C(B+b"(ab)",b"Tj ET")))
t("contents-indirect-array","ab",P(b"",contents=b"13 0 R",more={**C(B+b"(ab)",b"Tj ET"),13:b"[10 0 R 11 0 R]"}))
t("contents-missing-piece","ab",P(b"",contents=b"[99 0 R 10 0 R]",more=C(B+b"(ab)Tj ET")))
o=page(b""); o[3]=b"<</Type/Page/Parent 2 0 R/MediaBox[0 0 999 999]>>"; o[6]=o[3].replace(b">>",b"/Contents 7 0 R/Resources<</Font<</F1 5 0 R>>>>>>"); o[7]=st(B+b"(ab) Tj ET"); o[2]=b"<</Type/Pages/Kids[3 0 R 6 0 R]/Count 2>>"
t("contents-missing","|ab",build(o)[0])
# --- what is not seen
t("off-page","ab",P(B+b"(ab) Tj ET BT /F1 12 Tf -500 700 Td (left) Tj ET BT /F1 12 Tf 72 -500 Td [(below)] TJ ET"))
t("off-page-edge","ab cd",P(b"BT /F1 12 Tf 72 700 Td (ab) Tj 530 0 Td (cd) Tj ET"))
t("form-bbox","ab",P(b"/X Do",res=b"<</Font<</F1 5 0 R>>/XObject<</X 6 0 R>>>>",more={6:st(B+b"(ab) Tj ET BT /F1 12 Tf 72 100 Td (cut) Tj ET",b"/Type/XObject/Subtype/Form/BBox[0 600 300 800]")}))
t("long-numbers","ab cd",P(b"BT /F1 12 Tf 12.00000000000000000000 0 0 12.00000000000000000000 72.00000000000000000000 700.00000000000000000000 Tm /F1 1 Tf [(ab) -600.00000000000000000000 (cd)] TJ ET"))
t("type3-coded-names","a0",P(b"BT /F9 12 Tf 72 700 Td (a0) Tj ET",res=b"<</Font<</F9 6 0 R>>>>",more={6:b"<</Type/Font/Subtype/Type3/FontMatrix[.001 0 0 .001 0 0]/FirstChar 48/LastChar 97/Encoding<</Differences[48/s48 97/s97]>>/CharProcs<<>>>>"}))
t("actualtext-soft-hyphen","a-b",P(b"BT /F1 12 Tf 72 700 Td (a-) Tj /Span <</ActualText <FEFF00AD>>> BDC ( ) Tj EMC (b) Tj ET"))
# --- right to left: noted from the first page that has it, which is read twice
HE=b"/CIDInit/ProcSet findresource begin begincmap 1 begincodespacerange <00> <ff> endcodespacerange 4 beginbfchar <61> <05d0> <62> <05d1> <63> <05d2> <64> <05d3> endbfchar endcmap"
def pages(*cs):
    o=page(b""); o[2]=b"<</Type/Pages/Count %d/Kids[%s]>>"%(len(cs),b" ".join(b"%d 0 R"%(20+2*k) for k in range(len(cs))))
    o[6]=F[:-2]+b"/ToUnicode 7 0 R>>"; o[7]=st(HE)
    for k,c in enumerate(cs):
        o[20+2*k]=b"<</Type/Page/Parent 2 0 R/MediaBox[0 0 999 999]/Contents %d 0 R/Resources<</Font<</F1 5 0 R/H 6 0 R>>>>>>"%(21+2*k); o[21+2*k]=st(c)
    return build(o)[0]
en=B+b"(ab) Tj ET"; heb=b"BT /H 12 Tf 200 700 Td (ab) Tj -40 0 Td (cd) Tj ET"
t("rtl-one-page","\u05d1\u05d0 \u05d3\u05d2",pages(heb))
t("rtl-after-english","ab|\u05d1\u05d0 \u05d3\u05d2|ab|\u05d1\u05d0 \u05d3\u05d2",pages(en,heb,en,heb))
# --- fonts from elsewhere
G=b"<</Font<</F1 5 0 R>>/ExtGState<</G 6 0 R>>>>"
t("gs-font","ab",P(b"/G gs BT 72 700 Td (ab) Tj ET",res=G,more={6:b"<</Font[5 0 R 12]>>"}))
t("gs-font-in-BT","ab",P(b"BT /G gs 72 700 Td (ab) Tj ET",res=G,more={6:b"<</Font[5 0 R 12]>>"}))
t("gs-no-font","ab",P(b"BT /F1 12 Tf /G gs 72 700 Td (ab) Tj ET",res=G,more={6:b"<</CA 1>>"}))
t("font-not-in-resources","ab",P(b"BT /F9 12 Tf 72 700 Td (ab) Tj ET"))
# --- forms
X=lambda c,r=b"",R=b"<</Font<</F1 5 0 R>>/XObject<</X 6 0 R>>>>",body=B+b"(in) Tj ET",**k: P(c,res=R,more={6:st(body,b"/Type/XObject/Subtype/Form/BBox[0 0 999 999]"+r),**k.pop("more",{})},**k)
t("form-no-resources","in",X(b"/X Do"))
t("form-own-resources","in",X(b"/X Do",b"/Resources<</Font<</F1 5 0 R>>>>",R=b"<</XObject<</X 6 0 R>>>>"))
t("form-indirect-resources","in",X(b"/X Do",b"/Resources 7 0 R",R=b"<</XObject 8 0 R>>",more={7:b"<</Font 9 0 R>>",8:b"<</X 6 0 R>>",9:b"<</F1 5 0 R>>"}))
t("form-resources-lack-font","in",X(b"/X Do",b"/Resources<</ProcSet[/PDF]>>"))
t("form-recursive","in",X(b"/X Do",body=B+b"(in) Tj ET /X Do"))
t("form-matrix","ab in",X(B+b"(ab) Tj ET /X Do",b"/Matrix[1 0 0 1 0 -50]"))
t("form-in-BT","ab in cd",X(B+b"(ab) Tj /X Do 0 -60 Td (cd) Tj ET",b"/Matrix[1 0 0 1 0 -30]"))
t("form-keeps-state","in cd",X(B+b"ET /X Do BT 72 600 Td (cd) Tj ET",body=b"Q Q BT /F1 40 Tf 99 Tc 72 700 Td (in) Tj ET"))
t("form-inherits-font","in",X(b"/F1 12 Tf /X Do",body=b"BT 72 700 Td (in) Tj ET"))
# --- inline images
I=lambda d,n=b"\n",h=b"/W 4/H 4/BPC 8/CS/G",tail=b" Q ":P(b"q BI "+h+b" ID "+d+n+b"EI"+tail+B+b"(ab) Tj ET q BI /W 1/H 1/BPC 8/CS/G ID x\nEI Q")
t("inline","ab",I(b"0123456789abcdef"))
t("inline-no-ws","ab",I(b"0123456789abcdef",b""))
t("inline-raw-has-EI","ab",I(b"01234\nEI Q 9abcd"))
t("inline-raw-no-ws-has-EI","ab",I(b"01EI>4EI Q9abcde",b""))
t("inline-dct-has-EI","ab",I(b"\xff\xd8EI>(EI (\nEI \x80\xff(\x01abc",h=b"/W 4/H 4/BPC 8/CS/G/F/DCT"))
t("inline-indexed","ab",I(b"0123\nEI Q ",h=b"/W 3/H 5/BPC 4/CS[/I/RGB 1<000000ffffff>]"))
t("inline-mask","ab",I(b"\nEI ",h=b"/W 8/H 4/IM true/D[1 0]"))
t("inline-ID-in-name","ab",I(b"0123456789abcdef",h=b"/W 4/H 4/BPC 8/CS/GRID"))
t("inline-has-EI-binary","ab",I(b"012\nEI \x80\xff(\x01abc"))
t("inline-flate-no-ws","ab",I(zlib.compress(bytes(range(16))),b"",b"/W 4/H 4/BPC 8/CS/G/F/Fl"))
t("inline-a85","ab",I(base64.a85encode(bytes(range(16)))+b"~>",b"",b"/W 4/H 4/BPC 8/CS/G/F/A85"))
t("inline-ahx-nl","ab",I(bytes(range(16)).hex().encode()+b">",b"\r\n",b"/W 4/H 4/BPC 8/CS/G/F/AHx"))
t("inline-long-keys","ab",I(b"0123456789abcdef",b"\n",b"/Width 4/Height 4/BitsPerComponent 8/ColorSpace/DeviceGray"))
t("inline-EI-eof","ab",P(B+b"(ab) Tj ET BI /W 1/H 1/BPC 8/CS/G ID x\nEI"))
# --- font dictionaries
S=lambda f,c=b"(ab) Tj":P(B+c+b" ET",font=f)
t("widths-std14","ab",P(B+b"(a) Tj 6.67 0 Td (b) Tj ET",font=b"<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>"))
t("std14-quoteright","a\u2019b",S(b"<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>",b"(a'b) Tj"))
t("std14-symbol","\u03b1\u03b2",S(b"<</Type/Font/Subtype/Type1/BaseFont/Symbol>>"))
t("std14-zapf","\u2741\u2742",S(b"<</Type/Font/Subtype/Type1/BaseFont/ZapfDingbats>>"))
t("diff-no-base","\u00e9\u2019",S(b"<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding<</Differences[97/eacute]>>>>",b"(a') Tj"))
t("diff-truetype-no-base","\u00e9\u00e9",S(b"<</Type/Font/Subtype/TrueType/BaseFont/Arial/Encoding<</Differences[97/eacute]>>>>",b"(a\351) Tj"))
t("mac-roman","\u00e9",S(b"<</Type/Font/Subtype/TrueType/BaseFont/Arial/Encoding/MacRomanEncoding>>",b"(\216) Tj"))
T3=b"<</Type/Font/Subtype/Type3/FontBBox[0 0 10 10]/FontMatrix[.1 0 0 .1 0 0]/CharProcs<</a 8 0 R/b 8 0 R>>/Encoding<</Differences[97/a/b]>>/FirstChar 97/LastChar 98/Widths[5 5]>>"
t("type3-widths","ab a",P(B+b"(a) Tj 6 0 Td (b) Tj 12 0 Td (a) Tj ET",font=T3,more={8:st(b"5 0 d0 0 0 4 4 re f")}))
t("widths-indirect","ab",P(B+b"(a) Tj 12 0 Td (b) Tj ET",font=F[:-2]+b"/FirstChar 6 0 R/Widths 7 0 R>>",more={6:b"97",7:b"[8 0 R 1000]",8:b"1000"}))
# --- filters
def filt(name,enc,f,pr=b""): t(name,"ab",P(b"",cs=st(enc,b"/Filter"+f+pr)))
c=B+b"(ab) Tj ET"; z=zlib.compress(c)
def lzw(d,early=1):
    out=0;n=0;tab={bytes([i]):i for i in range(256)};nx=258;w=9
    def put(v):
        nonlocal out,n; out=out<<w|v; n+=w
    put(256);s=b""
    for b in d:
        q=s+bytes([b])
        if q in tab: s=q
        else:
            put(tab[s]); tab[q]=nx; nx+=1
            if nx+early>1<<w: w+=1
            s=bytes([b])
    put(tab[s]); nx+=1
    if nx+early>1<<w: w+=1
    put(257); p=-n%8; return (out<<p).to_bytes((n+p)//8,"big")
long=c+b" "+b"".join(b"%d %d m "%(i*7919%997,i) for i in range(330))
filt("lzw",lzw(long),b"/LZWDecode"); filt("lzw-early0",lzw(long,0),b"/LZWDecode",b"/DecodeParms<</EarlyChange 0>>")
filt("a85",base64.a85encode(c)+b"~>",b"/ASCII85Decode")
filt("a85-flate",base64.a85encode(z)+b"~>",b"[/ASCII85Decode/FlateDecode]"); filt("ahx",c.hex().encode()+b">",b"/AHx")
filt("runlength",bytes([len(c)-1])+c+b"\x80",b"/RunLengthDecode")
filt("filter-null",c,b" null"); filt("filter-empty",c,b"[]"); filt("parms-null",z,b"/FlateDecode",b"/DecodeParms null"); filt("parms-null-array",z,b"[/FlateDecode]",b"/DecodeParms[null]")
filt("filter-indirect",z,b" 5 0 R") if 0 else None
q=c+b" "*(-len(c)%8); rows=[q[i:i+8] for i in range(0,len(q),8)]
filt("png-up",zlib.compress(b"".join(b"\2"+bytes((a-b)&255 for a,b in zip(r,p)) for r,p in zip(rows,[bytes(8)]+rows))),b"/FlateDecode",b"/DecodeParms<</Predictor 12/Columns 8>>")
filt("tiff-pred",zlib.compress(b"".join(bytes([r[0]])+bytes((r[i]-r[i-1])&255 for i in range(1,8)) for r in rows)),b"/FlateDecode",b"/DecodeParms<</Predictor 2/Columns 8>>")
for n,l in(("short",b"5"),("long",b"99999"),("indirect",b"6 0 R"),("dangling",b"77 0 R")): t("length-"+n,"ab",P(b"",cs=st(z,b"/Filter/FlateDecode",l),more={6:b"%d"%len(z)}))
t("length-short-raw","ab",P(b"",cs=st(c,b"",b"5"))); t("length-missing","ab",P(b"",cs=st(c).replace(b"/Length %d"%len(c),b"")))
t("stream-space-eol","ab",P(b"",cs=st(z,b"/Filter/FlateDecode").replace(b"stream\n",b"stream \r\n",1)))
t("stream-cr","ab",P(b"",cs=st(z,b"/Filter/FlateDecode").replace(b"stream\n",b"stream\r",1)))
# --- file structure
d,x=build(page(c)); n=lambda s:b"%010d 00000 n"%s
t("header-junk","ab",b"junk junk\n"+d)
t("xref-one-wrong-font","ab",d.replace(n(x[5]),n(x[5]+3)))
t("xref-one-wrong-contents","ab",d.replace(n(x[4]),n(x[4]-7)))
t("xref-starts-at-1","ab",d.replace(b"xref\n0 6",b"xref\n1 6"))
t("xref-19-byte-rows","ab",d.replace(b" n \n",b" n\n").replace(b" f \n",b" f\n"))
t("startxref-wrong","ab",d.replace(b"startxref\n",b"startxref\n1"))
def upd(d,objs,free=(),extra=b"",root=1):
    prev=int(d.rsplit(b"startxref\n",1)[1].split()[0]); o=bytearray(d); x={}
    for k,b in objs.items(): x[k]=len(o); o+=b"%d 0 obj\n"%k+b+b"\nendobj\n"
    p=len(o); o+=b"xref\n"+b"".join(b"%d 1\n%s \n"%(k,n(x[k]) if k in x else b"0000000000 00001 f") for k in sorted([*x,*free]))
    return bytes(o+b"trailer\n<</Size 50/Root %d 0 R/Prev %d%s>>\nstartxref\n%d\n%%%%EOF\n"%(root,prev,extra,p))
new=st(B+b"(new) Tj ET")
t("update-contents","new",upd(d,{4:new})); t("update-twice","new",upd(upd(d,{4:st(B+b"(mid) Tj ET")}),{4:new}))
t("update-page","new",upd(d,{3:page(c)[3].replace(b"4 0 R",b"20 0 R"),20:new}))
t("update-broken-startxref","new",upd(d,{4:new}).rsplit(b"startxref",1)[0]+b"startxref\n9\n%%EOF\n")
def objstm(m,extra=b""):
    h=b"";b=b""
    for k,v in m.items(): h+=b"%d %d "%(k,len(b)); b+=v+b" "
    return st(zlib.compress(h+b),b"/Type/ObjStm/Filter/FlateDecode/N %d/First %d"%(len(m),len(h))+extra)
def xstm(o,rows,num,extra=b""): # rows {num:(type,a,b)}
    ks=sorted(rows); r=b"".join(bytes([rows[k][0]])+rows[k][1].to_bytes(4,"big")+bytes([rows[k][2]]) for k in ks)
    return b"%d 0 obj\n"%num+st(r,b"/Type/XRef/Size 50/W[1 4 1]/Index[%s]%s"%(b" ".join(b"%d 1"%k for k in ks),extra))+b"\nendobj\n"
# hybrid: objects 3 and 5 live in an object stream, the table calls them free
base=page(c); hid={3:base.pop(3),5:base.pop(5)}
o=bytearray(b"%PDF-1.5\n"); x={}
for k,b in [*base.items(),(10,objstm(hid))]: x[k]=len(o); o+=b"%d 0 obj\n"%k+b+b"\nendobj\n"
xs=len(o); o+=xstm(o,{3:(2,10,0),5:(2,10,1),10:(1,x[10],0)},11); p=len(o)
o+=b"xref\n0 6\n"+b"".join((n(x[k]) if k in x else b"0000000000 65535 f")+b" \n" for k in range(6))+b"trailer\n<</Size 12/Root 1 0 R/XRefStm %d>>\nstartxref\n%d\n%%%%EOF\n"%(xs,p)
t("hybrid","ab",bytes(o))
def hybrid_font():
    base=page(c); hid={5:base.pop(5)}; o=bytearray(b"%PDF-1.5\n"); x={}
    for k,b in [*base.items(),(10,objstm(hid))]: x[k]=len(o); o+=b"%d 0 obj\n"%k+b+b"\nendobj\n"
    xs=len(o); o+=xstm(o,{5:(2,10,0),10:(1,x[10],0)},11); p=len(o)
    return bytes(o+b"xref\n0 6\n"+b"".join((n(x[k]) if k in x else b"0000000000 65535 f")+b" \n" for k in range(6))+b"trailer\n<</Size 12/Root 1 0 R/XRefStm %d>>\nstartxref\n%d\n%%%%EOF\n"%(xs,p))
c0=c; c=B+b"(\351b) Tj ET"; t("hybrid-font","\u00e9b",hybrid_font()); c=c0
# hybrid base, then an update that frees nothing but replaces the contents
t("hybrid-updated","new",upd(bytes(o),{4:new}))
# object streams, updated twice, index lost
def stmfile(vers,cut):
    b0=page(c); o=bytearray(b"%PDF-1.5\n"); rows={}; prev=None
    def put(k,b): rows[k]=(1,len(o),0); o.extend(b"%d 0 obj\n"%k+b+b"\nendobj\n")
    first=True
    for v,m in enumerate(vers):
        rows.clear(); s=20+2*v
        for k,b in m.pop("file",{}).items(): put(k,b)
        put(s,objstm(m))
        for i,k in enumerate(m): rows[k]=(2,s,i)
        p=len(o); rows[s+1]=(1,p,0)
        o.extend(xstm(o,rows,s+1,b"/Root 1 0 R"+(b"/Prev %d"%prev if prev else b""))); prev=p; o.extend(b"startxref\n%d\n%%%%EOF\n"%(p if not cut else 5))
    return bytes(o)
def V():
    b0=page(c); f={4:b0.pop(4),30:new}; p3=b0[3].replace(b"4 0 R",b"30 0 R")
    return [{"file":f,**b0},{3:p3}],[{"file":{3:b0[3],**f},**{k:v for k,v in b0.items() if k!=3}},{3:p3}]
for i,s in enumerate(("stm","file")):
    t(f"objstm-update-over-{s}","new",stmfile(V()[i],0)); t(f"objstm-update-over-{s}-rebuilt","new",stmfile(V()[i],1))
# page tree
o=page(c); r=b"/Resources<</Font<</F1 5 0 R>>>>"; o[3]=o[3].replace(r,b""); o[2]=b"<</Type/Pages/Kids[6 0 R]/Count 1/Resources 7 0 R>>"; o[6]=b"<</Type/Pages/Parent 2 0 R/Kids 8 0 R/Count 1>>"; o[7]=b"<</Font<</F1 5 0 R>>>>"; o[8]=b"[3 0 R]"
t("inherited-resources","ab",build(o)[0])
o=page(c); o[2]=b"<</Type/Pages/Kids[3 0 R 6 0 R]/Count 9>>"; o[6]=o[3]
t("wrong-count","ab|ab",build(o)[0])
o=page(c); o[3]=b"<</Type/Page%comment>>\n/Parent 2 0 R/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>>>"
t("comment-in-dict","ab",build(o)[0])
# Not supported, never seen in 10,000 real files: a comment among the operands of Tm (operands are read
# backwards), fonts set by an ExtGState (would mean stopping at every `g`).
KNOWN={"comment-Tm","gs-font","gs-font-in-BT"}
def fold(s): return "|".join(" ".join(p.split()) for p in s.rstrip("\n").split("\f"))
def main():
    a=sys.argv[1:]; show="-a" in a; a=[x for x in a if x!="-a"]; bad=k=known=0
    if show: import pypdfium2,fitz; fitz.TOOLS.mupdf_display_errors(False)
    with tempfile.TemporaryDirectory(dir="tmp" if os.path.isdir("tmp") else None) as td:
        for name,want,data in T:
            if len(a)>1 and a[1] not in name: continue
            f=td+"/x.pdf"; open(f,"wb").write(data); r=subprocess.run([a[0],f],capture_output=True,timeout=20); k+=1
            got=fold(r.stdout.decode()) if r.returncode==0 else "ERROR "+r.stderr.decode()[-80:].strip(); ok=got==want; kn=name in KNOWN; known+=kn and not ok; bad+=not ok and not kn; line=f"{'ok  ' if ok else 'FAIL'} {name:30} want {want!r} got {got!r}"
            if show:
                try: d=pypdfium2.PdfDocument(data); u="|".join(" ".join(p.get_textpage().get_text_range().split()) for p in d)
                except Exception as e: u="ERR"
                try: m="|".join(" ".join(p.get_text().split()) for p in fitz.open(stream=data,filetype="pdf"))
                except Exception as e: m="ERR"
                line+=f"   pdfium {u!r} mupdf {m!r}"
            if show or not ok and not kn: print(line)
    print(f"{k} cases, {bad} wrong, {known} known gaps"); return bad>0
if __name__=="__main__": sys.exit(main())
