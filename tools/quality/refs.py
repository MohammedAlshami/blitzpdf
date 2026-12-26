"""What three other readers say. refs.py PDF OUT.json : pages of text from PDFium, MuPDF and Poppler (the first 40 pages).
Runs as a process of its own per file, because a damaged PDF can take a C library down with it."""
import sys,json,subprocess,ctypes
MOST=40
def pdfium(f):
    import pypdfium2 as p, pypdfium2.raw as r
    d=p.PdfDocument(f); out=[]
    for i in range(min(len(d),MOST)):
        pg=r.FPDF_LoadPage(d.raw,i); t=r.FPDFText_LoadPage(pg); n=max(0,r.FPDFText_CountChars(t))
        b=(ctypes.c_ushort*(n+1))(); k=r.FPDFText_GetText(t,0,n,b)
        out.append(bytes(b)[:max(0,k-1)*2].decode("utf-16le","replace")); r.FPDFText_ClosePage(t); r.FPDF_ClosePage(pg)
    return len(d),out
def mupdf(f):
    import pymupdf
    pymupdf.TOOLS.mupdf_display_errors(False)
    with pymupdf.open(f) as d: return len(d),[d[i].get_text() for i in range(min(len(d),MOST))]
def poppler(f):
    s=subprocess.run(["pdftotext","-l",str(MOST),"-enc","UTF-8",f,"-"],capture_output=True,timeout=100).stdout.decode("utf-8","replace").split("\f")
    return None,s[:-1] if len(s)>1 else s
if __name__=="__main__":
    o={}; n=0
    for name,fn in(("pdfium",pdfium),("mupdf",mupdf),("poppler",poppler)):
        try: k,o[name]=fn(sys.argv[1]); n=k or n
        except Exception as e: o[name]=None; o[name+" error"]=repr(e)[:200]
    o["pages"]=n; json.dump(o,open(sys.argv[2],"w"))
