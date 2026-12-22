"""Labelled glyph shapes from PDFs whose fonts say what their glyphs mean. collect.py LIST N OUT.npz"""
import sys,random,subprocess,collections,unicodedata,re
from concurrent.futures import ProcessPoolExecutor
import numpy as np
L="target/release/layout"
SAME={"\u2126":"Ω","\u00b5":"μ","\u2206":"Δ","\u2010":"-","\u2011":"-","\u00ad":"-","\u2215":"/","\u2044":"/","\u2219":"·","\u22c5":"·","\u03d5":"φ","\u2223":"|","\u2032":"′"}
def norm(c):
    if 0x1D400<=ord(c)<=0x1D7FF: c=unicodedata.normalize("NFKC",c)
    return SAME.get(c,c)
def one(f):
    try: o=subprocess.run([L,f,"glyphs","raw"],capture_output=True,timeout=60).stdout.decode("utf8","replace")
    except Exception: return []
    r=[]
    for l in o.split("\n"):
        q=l.split("\t")
        if len(q)!=5 or len(q[0])!=1: continue
        a=q[4].split(" ")
        if len(a)!=7 or len(a[0])!=1152: continue
        r.append((q[0],q[1],q[3].split("+")[-1],bytes.fromhex(a[0]),tuple(float(x) for x in a[1:]),f))
    return r
if __name__=="__main__":
    fs=[l.strip() for l in open(sys.argv[1]) if l.strip()]; random.Random(0).shuffle(fs); fs=fs[:int(sys.argv[2])]
    D={}; U=[]
    with ProcessPoolExecutor(6) as ex:
        for r in ex.map(one,fs,chunksize=4):
            for c,code,font,px,e,f in r:
                o=ord(c)
                if o==0xfffd or 0xe000<=o<=0xf8ff or o<33 or 0x7f<=o<=0xa0: U.append((font,code,px,e,f)); continue
                k=(px,tuple(round(x,2) for x in e[:5])); d=D.setdefault(k,(collections.Counter(),collections.Counter(),e)); d[0][norm(c)]+=1; d[1][re.sub(r"[-,]?(Bold|Italic|Oblique|Roman|Regular|Medium|Semi|Light|MT|PS|It|Bd)+.*$","",font)[:14]]+=1
    K=list(D); print(len(K),"shapes",len(U),"unknown")
    np.savez_compressed(sys.argv[3],px=np.frombuffer(b"".join(k[0] for k in K),np.uint8).reshape(-1,576),ex=np.array([D[k][2] for k in K],np.float32),ch=np.array([ord(D[k][0].most_common(1)[0][0]) for k in K]),agree=np.array([D[k][0].most_common(1)[0][1]/sum(D[k][0].values()) for k in K],np.float32),n=np.array([sum(D[k][0].values()) for k in K]),fam=np.array([D[k][1].most_common(1)[0][0] for k in K]),
      upx=np.frombuffer(b"".join(u[2] for u in U),np.uint8).reshape(-1,576),uex=np.array([u[3] for u in U],np.float32).reshape(-1,6),ufont=np.array([u[0] for u in U]),ucode=np.array([u[1] for u in U]),ufile=np.array([u[4] for u in U]))
