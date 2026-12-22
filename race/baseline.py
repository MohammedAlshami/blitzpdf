import sys,time,glob,os,ctypes
import pypdfium2 as p, pypdfium2.raw as r
import pymupdf
def pdfium(f):
    # raw C calls, one bulk copy per page: as little Python overhead as possible
    d=p.PdfDocument(f); out=[]
    for i in range(len(d)):
        pg=r.FPDF_LoadPage(d.raw,i); t=r.FPDFText_LoadPage(pg)
        n=r.FPDFText_CountChars(t)
        b=(ctypes.c_ushort*(n+1))(); k=r.FPDFText_GetText(t,0,n,b)
        out.append(bytes(b)[:max(0,k-1)*2].decode('utf-16le','replace'))
        r.FPDFText_ClosePage(t); r.FPDF_ClosePage(pg)
    d.close(); return "\f".join(x.replace("\f"," ") for x in out)
def mupdf(f):
    with pymupdf.open(f) as d: return "\f".join(x.get_text().replace("\f"," ") for x in d)
if __name__=="__main__":
    os.makedirs("race/ref",exist_ok=True)
    print(f"{'file':20}{'pdfium ms':>11}{'mupdf ms':>11}{'chars':>10}")
    for f in sorted(glob.glob("corpus/*.pdf")):
        res=[]
        for name,fn in(("pdfium",pdfium),("mupdf",mupdf)):
            best=9e9
            for _ in range(3):
                t=time.perf_counter(); s=fn(f); best=min(best,time.perf_counter()-t)
            open(f"race/ref/{os.path.basename(f)}.{name}.txt","w").write(s); res.append((best*1e3,len(s)))
        print(f"{os.path.basename(f):20}{res[0][0]:11.1f}{res[1][0]:11.1f}{res[0][1]:10}",flush=True)
