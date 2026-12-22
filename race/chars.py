"""Every character against PDFium: place, size, meaning. chars.py LIST N [SEED]   (LIST: file with one PDF path per line)"""
import sys,random,subprocess,ctypes,collections,unicodedata,os
from concurrent.futures import ProcessPoolExecutor
L="target/release/layout"
def pdfium(f):
    import pypdfium2 as p, pypdfium2.raw as r
    d=p.PdfDocument(f); out=[]
    for i in range(len(d)):
        pg=d[i]; t=r.FPDFText_LoadPage(pg.raw); n=r.FPDFText_CountChars(t); c=[]
        x=ctypes.c_double(); y=ctypes.c_double(); m=r.FS_MATRIX(); mb=pg.get_mediabox(); cb=pg.get_cropbox(fallback_ok=False) or mb; b=(max(mb[0],cb[0]),max(mb[1],cb[1]),min(mb[2],cb[2]),min(mb[3],cb[3])); rot=pg.get_rotation()
        for k in range(n):
            u=r.FPDFText_GetUnicode(t,k)
            if r.FPDFText_IsGenerated(t,k)==1 or u in(32,160,10,13,0,9): continue
            r.FPDFText_GetCharOrigin(t,k,x,y); r.FPDFText_GetMatrix(t,k,m)
            s=r.FPDFText_GetFontSize(t,k)*(m.c*m.c+m.d*m.d)**.5
            c.append((chr(u) if u<0x110000 else "?",x.value-b[0],b[3]-y.value,s))
        r.FPDFText_ClosePage(t); out.append((rot,c)); pg.close()
    return out
def ours(f):
    r=subprocess.run([L,f,"chars"],capture_output=True,timeout=60); o=collections.defaultdict(list)
    for l in r.stdout.decode().split("\n"):
        q=l.split("\t")
        if len(q)>12: o[int(q[0])].append((q[1],float(q[3]),float(q[5]),float(q[6]),q[2],q[12],q[9]))
    return o
N=lambda s:unicodedata.normalize("NFKC",s)
def one(f):
    try: A=pdfium(f); B=ours(f)
    except Exception as e: return f,None,repr(e)[:80],[]
    c=collections.Counter(); bad=collections.Counter(); 
    for n,(rot,a) in enumerate(A):
        b=B.get(n,[])
        if rot: c["rotated pages"]+=1; continue
        g=collections.defaultdict(list)
        for k,z in enumerate(b): g[round(z[1]),round(z[2])].append(k)
        used=set(); c["pdfium"]+=len(a); c["ours"]+=len(b); prev=-1
        for ch,x,y,s in a:
            best=None
            for i in(-1,0,1):
                for j in(-1,0,1):
                    for k in g.get((round(x)+i,round(y)+j),()):
                        if k in used: continue
                        e=abs(b[k][1]-x)+abs(b[k][2]-y)+(0 if N(b[k][0])==N(ch) else .7)
                        if e<1.4 and(best is None or e<best[0]): best=(e,k)
            if not best: c["missed"]+=1; bad["missed "+ch]+=1; continue
            k=best[1]; used.add(k); z=b[k]; c["placed"]+=1
            c["order ok"]+=k>prev; prev=k
            if N(z[0])==N(ch): c["same char"]+=1
            else: bad[f"{ch!r}->{z[0]!r} {z[5].split('+')[-1]}"]+=1
            c["same size"]+=abs(z[3]-s)<=.05*s+.05
        c["extra"]+=len(b)-len(used)
    return f,c,"",bad.most_common(8)
if __name__=="__main__":
    fs=[l.split("\t")[0].strip() for l in open(sys.argv[1]) if l.strip()]; random.Random(int(sys.argv[3]) if len(sys.argv)>3 else 1).shuffle(fs); fs=fs[:int(sys.argv[2])]
    T=collections.Counter(); W=collections.Counter(); rows=[]
    with ProcessPoolExecutor(4) as ex:
        for f,c,e,b in ex.map(one,fs):
            if c is None: print("ERR",f,e); continue
            T.update(c); rows.append(((c["missed"]+c["extra"]+c["placed"]-c["same char"])/max(1,c["pdfium"]),f,dict(c),b[:4]))
            for k,v in b: W[k]+=v
    p=max(1,T["placed"]); print(dict(T)); print(f"found {100*T['placed']/T['pdfium']:.3f}%  extra {100*T['extra']/T['ours']:.3f}%  same char {100*T['same char']/p:.3f}%  same size {100*T['same size']/p:.3f}%  order {100*T['order ok']/p:.3f}%")
    print("top differences",W.most_common(40))
    for r in sorted(rows,reverse=True)[:14]: print(f"{100*r[0]:.2f}%",*r[1:])
