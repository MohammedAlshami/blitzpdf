"""Is the text right? score.py DIR BINARY [-l lang,lang] [-n FILES] [-s SKIP] [-w WORST] [-o OUT.json]   (DIR made by sample.py)
The judge is what at least two of PDFium, MuPDF and Poppler agree on, page by page:
 missed  words that two readers have and we do not        extra  words of ours that no reader has
 order   our characters in the same order as in the reader that is nearest to us
Each reader is scored in the same way against the other two, so that the numbers can be compared.
missed for ours is judged by three readers, for a reader by the other two: a little stricter for ours."""
import sys,os,json,hashlib,collections,unicodedata,argparse,subprocess,re
from concurrent.futures import ProcessPoolExecutor
from rapidfuzz.distance import Indel
R=("pdfium","mupdf","poppler")
DROP={ord(c):None for c in "\u200b\u200c\u200d\u200e\u200f\u202a\u202b\u202c\u202d\u202e\u2066\u2067\u2068\u2069\ufeff\u00ad\u0640"}
DROP.update({ord("\x02"):"-",ord("\ufffe"):"-"})
def norm(s): return unicodedata.normalize("NFKC",s.translate(DROP)).translate(DROP)
def bag(s): return collections.Counter(s.split())
def vote(bs):
    c={}
    for w in set().union(*bs):
        v=sorted((b[w] for b in bs),reverse=True)
        if v[1]: c[w]=v[1]
    return collections.Counter(c)
def order(a,bs):
    a="".join(a.split()); best=None
    for b in bs:
        b="".join(b.split()); m=len(a)+len(b)
        if m==0: return 0,0
        d=Indel.distance(a,b) if a!=b else 0
        if best is None or d/m<best[0]/best[1]: best=(d,m)
    return best or (0,0)
def one(z):
    f,d,b=z; p=f"{d}/refs/{hashlib.sha1(f.encode()).hexdigest()}.json"; o=json.load(open(p)); refs=[k for k in R if o.get(k)]
    if len(refs)<2: return f,None,"fewer than two readers"
    try: r=subprocess.run([b,f,"-t","1"],capture_output=True,timeout=60)
    except subprocess.TimeoutExpired: return f,None,"TIMEOUT"
    if r.returncode<0 or r.returncode>=100: return f,None,f"CRASH {r.returncode}"
    if r.returncode and not r.stdout: return f,None,"ERROR "+r.stderr.decode("utf-8","replace").strip()[-90:]
    me=r.stdout.decode("utf-8","replace").split("\f"); n=min(o["pages"],40); T=collections.defaultdict(lambda:[0]*5); bad=collections.Counter(); ext=collections.Counter()
    if len(me)!=o["pages"]: bad[f"PAGES {len(me)} not {o['pages']}"]+=1
    for i in range(n):
        s={k:norm(o[k][i]) if i<len(o[k]) else "" for k in refs}; s["ours"]=norm(me[i]) if i<len(me) else ""; B={k:bag(v) for k,v in s.items()}
        for k in ["ours"]+refs:
            q=[x for x in refs if x!=k]
            if len(q)<2: continue
            c=vote([B[x] for x in q]); u=B[q[0]]
            for x in q[1:]: u=u|B[x]
            m,e=c-B[k],B[k]-u; t=T[k]; t[0]+=sum(m.values()); t[1]+=sum(c.values()); t[2]+=sum(e.values()); t[3]+=sum(B[k].values())
            if k=="ours": bad.update(m); ext.update(e)
        a=order(s["ours"],[s[x] for x in refs]); T["ours"][4]+=a[0]; T["chars"][0]+=a[1]
    return f,{k:v for k,v in T.items()},(bad.most_common(12),ext.most_common(12))
if __name__=="__main__":
    a=argparse.ArgumentParser(); a.add_argument("dir"); a.add_argument("bin"); a.add_argument("-l"); a.add_argument("-n",type=int,default=150); a.add_argument("-s",type=int,default=0); a.add_argument("-w",type=int,default=0); a.add_argument("-o"); a=a.parse_args()
    L=a.l.split(",") if a.l else sorted(x[:-4] for x in os.listdir(a.dir) if x.endswith(".txt") and x not in("unreadable.txt","no_text.txt")); full={}
    print(f"{'':14}{'files':>6}{'words':>9} |{'ours: missed':>13}{'extra':>7}{'order':>8} |"+" |".join(f"{k:>8} missed  extra" for k in R))
    with ProcessPoolExecutor(int(os.environ.get("JOBS","5"))) as ex:
        for l in L:
            fs=[x.strip() for x in open(f"{a.dir}/{l}.txt")][a.s:a.s+a.n]; T=collections.defaultdict(lambda:[0]*5); rows=[]; k=0; err=[]
            for f,t,b in ex.map(one,[(f,a.dir,a.bin) for f in fs]):
                if t is None: err.append((b,f)); continue
                k+=1
                for x,v in t.items(): T[x]=[p+q for p,q in zip(T[x],v)]
                o=t.get("ours",[0]*5); rows.append(((o[0]+o[2])/max(20,o[1]),o[0]+o[2],f,o,b)); full[f]=(l,o,t["chars"][0] if "chars" in t else 0,b)
            pc=lambda x,y:100*x/max(1,y); o=T["ours"]
            print(f"{l:14}{k:6}{o[1]:9} |{pc(o[0],o[1]):12.2f}%{pc(o[2],o[3]):6.2f}%{100-pc(o[4],T['chars'][0]):7.2f}% |"+" |".join(f"{pc(T[r][0],T[r][1]):14.2f}%{pc(T[r][2],T[r][3]):6.2f}%" for r in R),flush=True)
            for b,f in err:
                if b!="fewer than two readers": print("   !!",b,f)
            for r in sorted(rows,reverse=True)[:a.w]: print(f"   {100*r[0]:6.1f}% {r[2]}\n        missed {r[4][0][:8]}\n        extra  {r[4][1][:8]}")
    if a.o: json.dump(full,open(a.o,"w"),ensure_ascii=False)
