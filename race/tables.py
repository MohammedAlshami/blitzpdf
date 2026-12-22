"""Tables against the article's own XML. tables.py LIST N SEED [mupdf]
cells: same text in any place (F1); pairs: right and lower neighbours agree too (F1), so rows and columns must be right."""
import sys,random,subprocess,re,os,glob,collections,unicodedata
from concurrent.futures import ProcessPoolExecutor
import xml.etree.ElementTree as E
L="target/release/layout"
def norm(s):
    s=unicodedata.normalize("NFKC",s).lower()
    for a in "‐‑‒–—−­": s=s.replace(a,"-")
    return re.sub(r"[\s\u200b\u2009]+","",s).replace("’","'").replace("‘","'")
def num(s):
    m=re.search(r"(?:table|tab\.?)\s*([a-z]?\d+(?:\.\d+)?|[ivxl]+)\b",s.lower()); return m and m.group(1)
def gold(f):
    d=os.path.dirname(f); x=(glob.glob(d+"/*.xml")+glob.glob(d+"/*.nxml"))
    if not x: return {}
    t=re.sub(r"<!DOCTYPE[^>]*(\[[^\]]*\])?[^>]*>","",open(x[0],encoding="utf8",errors="ignore").read(),count=1); t=re.sub(r"&(?!#|amp;|lt;|gt;|quot;|apos;)\w+;"," ",t)
    try: r=E.fromstring(t.encode())
    except E.ParseError: return {}
    out={}
    for w in r.iter("table-wrap"):
        l=w.find("label"); tb=[x for x in w.iter("table")]
        if l is None or not tb: continue
        k=num("".join(l.itertext()));
        if not k: continue
        g=[]
        for t in tb:
            occ={}; base=len(g)
            for i,tr in enumerate(t.iter("tr")):
                j=0; row={}
                for c in tr:
                    if c.tag not in("td","th"): continue
                    while (i,j) in occ: j+=1
                    rs=int(c.get("rowspan") or 1) if (c.get("rowspan") or "1").isdigit() else 1; cs=int(c.get("colspan") or 1) if (c.get("colspan") or "1").isdigit() else 1
                    s=norm("".join(c.itertext()))
                    row[j]=s
                    for a in range(rs):
                        for b in range(cs): occ[i+a,j+b]=1
                    j+=cs
                g.append(row)
        out[k]=[[r.get(j,"") for j in range(max(r,default=-1)+1)] for r in g]
    return out
def ours(f):
    o=subprocess.run([L,f,"tables"],capture_output=True,timeout=100).stdout.decode(); T={}; cur=None
    for l in o.split("\n"):
        if l.startswith("## page"):
            k=num(l.split("\t")[0]); cur=T.setdefault(k,[])
        elif cur is not None and l: cur.append([norm(c) for c in l.split("\t")])
    return T
def mupdf(f):
    import pymupdf
    T={}
    for p in pymupdf.open(f):
        cap=[(b[1],b[0],num(b[4][:30])) for b in p.get_text("blocks") if re.match(r"\s*(Table|TABLE)\s",b[4])]
        for t in p.find_tables().tables:
            c=[(abs(y-t.bbox[1]),k) for y,x,k in cap if k and -30<t.bbox[1]-y<130]
            if c: T.setdefault(min(c)[1],[]).extend([[norm(x or "") for x in r] for r in t.extract()])
    return T
def parts(g):
    g=[[c for c in r] for r in g]; cells=collections.Counter(c for r in g for c in r if c); pr=collections.Counter()
    for i,r in enumerate(g):
        k=[c for c in r if c]
        for a,b in zip(k,k[1:]): pr["r",a,b]+=1
        for j,c in enumerate(r):
            if not c: continue
            for q in g[i+1:]:
                if j<len(q) and q[j]: pr["d",c,q[j]]+=1; break
    return cells,pr
def f1(a,b):
    k=sum((a&b).values()); return 2*k/max(1,sum(a.values())+sum(b.values()))
def one(a):
    f,m=a
    try: g=gold(f); o=(mupdf if m else ours)(f) if g else {}
    except Exception as e: return f,[("ERR "+repr(e)[:60],0,0,0)]
    r=[]
    for k,t in g.items():
        if not t or not any(any(x) for x in t): continue
        if k not in o: r.append((k,0,0.,0.)); continue
        (a,b),(c,d)=parts(t),parts(o[k]); r.append((k,1,f1(a,c),f1(b,d)))
    return f,r
if __name__=="__main__":
    fs=[l.split("\t")[0].strip() for l in open(sys.argv[1]) if l.strip()]; random.Random(int(sys.argv[3])).shuffle(fs); fs=fs[:int(sys.argv[2])]
    m=len(sys.argv)>4 and sys.argv[4]=="mupdf"; R=[]
    with ProcessPoolExecutor(5) as ex:
        for f,r in ex.map(one,[(f,m) for f in fs]):
            for x in r: R.append((f,)+x)
    n=max(1,len(R)); print(f"{n} tables in {len(fs)} papers: found {100*sum(r[2] for r in R)/n:.1f}%  cells F1 {100*sum(r[3] for r in R)/n:.1f}  pairs F1 {100*sum(r[4] for r in R)/n:.1f}  (found only: {100*sum(r[3] for r in R)/max(1,sum(r[2] for r in R)):.1f} / {100*sum(r[4] for r in R)/max(1,sum(r[2] for r in R)):.1f})  perfect {100*sum(r[3]>.995 for r in R)/n:.1f}%")
    if "-v" in sys.argv:
        for r in sorted(R,key=lambda r:r[4]): print(r[1],r[2],f"{r[3]:.2f} {r[4]:.2f}",r[0])
