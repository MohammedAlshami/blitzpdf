"""Speed + accuracy vs. the saved PDFium and MuPDF output (run baseline.py first)."""
import subprocess,glob,os,unicodedata,collections,sys
from rapidfuzz.distance import Indel
B="target/release/blitzpdf"
def norm(s): return unicodedata.normalize("NFKC",s.replace("\x02","-").replace("\ufffe","-").replace("\u00ad","-"))
def words(a,b):
    A,B=collections.Counter(a.split()),collections.Counter(b.split()); n=sum((A&B).values()); return n,sum(A.values()),sum(B.values())
def score(x,y):
    n=a=b=0; ed=L=0
    for p,q in zip(x,y):
        p,q=norm(p),norm(q); r=words(p,q); n+=r[0];a+=r[1];b+=r[2]
        p,q="".join(p.split()),"".join(q.split()); m=len(p)+len(q); L+=m; ed+=Indel.distance(p,q) if p!=q else 0
    return 200*n/max(1,a+b),100-100*ed/max(1,L)
print("word% = same words per page, char% = same characters in same order (no spaces)")
print(f"{'':20}{'1 thread':>9}{'auto':>8} |{'vs pdfium':>14} |{'vs mupdf':>14} |{'pdfium~mupdf':>14}")
for f in sorted(glob.glob("corpus/*.pdf")):
    n=os.path.basename(f)
    if len(sys.argv)>1 and sys.argv[1] not in n: continue
    r=subprocess.run([B,f],capture_output=True)
    if r.returncode: print(n,r.stderr.decode()[-300:]); continue
    me=r.stdout.decode().split("\f"); P=open(f"race/ref/{n}.pdfium.txt",newline="").read().split("\f"); M=open(f"race/ref/{n}.mupdf.txt",newline="").read().split("\f")
    assert len(me)==len(P)==len(M),(len(me),len(P),len(M))
    t=[subprocess.run([B,f,*a,"--bench","15"],capture_output=True,text=True).stdout.split()[0] for a in(["-t","1"],[])]
    s=[score(me,P),score(me,M),score(P,M)]
    print(f"{n:20}{float(t[0]):9.2f}{float(t[1]):8.2f} |"+" |".join(f"{a:7.1f}{b:7.1f}" for a,b in s),flush=True)
