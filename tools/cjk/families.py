"""families.py BLITZ : one small PDF per predefined CMap, real text encoded with Python's codecs, so the expected
output is known; the same files through PDFium and MuPDF. Prints what each gets wrong."""
import os,sys,subprocess,unicodedata
import pypdfium2,pymupdf
pymupdf.TOOLS.mupdf_display_errors(False)
B=sys.argv[1]; P="target/cjk/f.pdf"; os.makedirs("target/cjk",exist_ok=True)
SC="简体中文测试,ABC 123。汉字编码"; TC="繁體中文測試,ABC 123。漢字編碼"; JA="日本語の文字コード、ABC 123。カタカナ漢字"; KO="한국어 문자 코드, ABC 123. 대한민국"
u16,u8,u32="utf-16-be","utf-8","utf-32-be"
hw="ｱｲｳ半角"
def gl(c): # 7-bit row/cell codes: the EUC bytes without their top bits
    return lambda s:bytes(x&127 for x in s.encode(c))
F=[("GB1",SC,{"GB-EUC":"gb2312","GBpc-EUC":"gb2312","GBK-EUC":"gbk","GBKp-EUC":"gbk","GBK2K":"gb18030","UniGB-UCS2":u16,"UniGB-UTF16":u16,"UniGB-UTF8":u8,"UniGB-UTF32":u32}),
 ("CNS1",TC,{"B5":"big5","B5pc":"big5","ETen-B5":"cp950","ETenms-B5":"cp950","HKscs-B5":"big5hkscs","ETHK-B5":"big5hkscs","HKgccs-B5":"big5","UniCNS-UCS2":u16,"UniCNS-UTF16":u16,"UniCNS-UTF8":u8,"UniCNS-UTF32":u32}),
 ("Japan1",JA+hw,{"RKSJ":"shift_jis","90ms-RKSJ":"cp932","90msp-RKSJ":"cp932","90pv-RKSJ":"cp932","Ext-RKSJ":"cp932","Add-RKSJ":"cp932","EUC":"euc_jp","UniJIS-UCS2":u16,"UniJIS-UCS2-HW":u16,"UniJIS-UTF16":u16,"UniJIS2004-UTF16":u16,"UniJIS-UTF8":u8,"UniJIS-UTF32":u32}),
 ("Korea1",KO,{"KSC-EUC":"euc_kr","KSCms-UHC":"cp949","KSCms-UHC-HW":"cp949","KSCpc-EUC":"euc_kr","KSC-Johab":"johab","UniKS-UCS2":u16,"UniKS-UTF16":u16,"UniKS-UTF8":u8,"UniKS-UTF32":u32}),
 ("GB1","简体中文测试",{"GB":gl("gb2312")}),("Japan1","日本語の文字",{"":gl("euc_jp")}),("Korea1","한국어",{"KSC":gl("euc_kr")})]
def pdf(content,enc,coll,w=b"",extra={}):
    o={1:b"<</Type/Catalog/Pages 2 0 R>>",2:b"<</Type/Pages/Kids[3 0 R]/Count 1>>",3:b"<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]/Contents 4 0 R/Resources<</Font<</F1 5 0 R/F2 8 0 R>>>>>>",
     4:b"<</Length %d>>stream\n"%len(content)+content+b"\nendstream",5:b"<</Type/Font/Subtype/Type0/BaseFont/Foo/Encoding %s/DescendantFonts[6 0 R]>>"%enc,
     6:b"<</Type/Font/Subtype/CIDFontType0/BaseFont/Foo/CIDSystemInfo<</Registry(Adobe)/Ordering(%s)/Supplement 2>>/FontDescriptor 7 0 R%s>>"%(coll,w),
     7:b"<</Type/FontDescriptor/FontName/Foo/Flags 4/FontBBox[0 -200 1000 900]/Ascent 880/Descent -120/CapHeight 700/StemV 80/ItalicAngle 0>>",
     8:b"<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>",**extra}
    b=b"%PDF-1.6\n"; x={}
    for k in sorted(o): x[k]=len(b); b+=b"%d 0 obj\n"%k+o[k]+b"\nendobj\n"
    p=len(b); n=max(o)+1; b+=b"xref\n0 %d\n0000000000 65535 f \n"%n+b"".join(b"%010d 00000 n \n"%x.get(k,0) for k in range(1,n))+b"trailer<</Size %d/Root 1 0 R>>\nstartxref\n%d\n%%%%EOF"%(n,p)
    return b
def outs(d):
    open(P,"wb").write(d); r=subprocess.run([B,P],capture_output=True); assert r.returncode==0,r.stderr
    doc=pypdfium2.PdfDocument(P); a=doc[0].get_textpage().get_text_bounded(); doc.close()
    m=pymupdf.open(P)[0].get_text()
    return r.stdout.decode(),a,m
def lit(s): return b"("+s.replace(b"\\",b"\\\\").replace(b"(",b"\\(").replace(b")",b"\\)")+b")"
sq=lambda s:"".join(unicodedata.normalize("NFKC",s).split())
if __name__=="__main__":
    ok=[0,0,0]; n=0
    for coll,txt,cm in F:
        for name,enc in cm.items():
            s=enc(txt) if callable(enc) else txt.encode(enc)
            for v in "HV":
                nm=f"{name}-{v}" if name else v
                c=b"BT /F1 12 Tf 300 700 Td "+lit(s)+b" Tj ET BT /F1 12 Tf 200 700 Td <"+s.hex().encode()+b"> Tj ET"
                g=outs(pdf(c,b"/"+nm.encode(),coll.encode())); n+=1; bad=[]
                for k,(who,t) in enumerate(zip(("blitz","pdfium","mupdf"),g)):
                    if sq(t)==sq(txt)*2: ok[k]+=1
                    else: bad.append(f"{who}: {''.join(t.split())[:45]!r}")
                lines=[l for l in g[0].split("\n") if l.strip()]
                if len(lines)!=(2 if v=="V" else 1) and v=="V": bad.append(f"lines {len(lines)}")
                if bad: print(nm,"|",sq(txt)[:20],"|"," ".join(bad))
    print(n,"CMaps; right: blitz %d pdfium %d mupdf %d"%tuple(ok))
