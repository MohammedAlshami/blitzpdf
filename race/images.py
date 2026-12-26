"""Every extracted picture against MuPDF's: same size and same pixels? images.py LIST N SEED"""
import sys,random,subprocess,tempfile,glob,os,collections,io
import pymupdf, numpy as np
from PIL import Image
Image.MAX_IMAGE_PIXELS=None; pymupdf.TOOLS.mupdf_display_errors(False)
fs=[l.split("\t")[0].strip() for l in open(sys.argv[1]) if l.strip()]; random.Random(int(sys.argv[3])).shuffle(fs); c=collections.Counter(); bad=[]
for f in fs[:int(sys.argv[2])]:
    with tempfile.TemporaryDirectory(dir=os.path.expanduser("~/romapdf-tmp")) as t:
        o=subprocess.run(["target/release/layout",f,"images",t],capture_output=True,timeout=120).stdout.decode(); d=pymupdf.open(f)
        mu={i[0] for p in d for i in p.get_images(full=True)}; got=set()
        for l in o.split("\n"):
            if not l: continue
            n=l.split("\t")[0]; x=int(n.split(".")[0].split("-")[1]); got.add(x)
            if "not readable" in l: c["unreadable"]+=1; bad.append((f,x,"unreadable")); continue
            c["files "+n.split(".")[1]]+=1
            try:
                a=Image.open(f"{t}/{n}"); a.load(); p=pymupdf.Pixmap(d,x)
                if p.colorspace is None: q=np.frombuffer(p.samples,np.uint8).reshape(p.h,p.w,-1)[...,0]
                else:
                    if p.alpha: p=pymupdf.Pixmap(p,0)
                    q=pymupdf.Pixmap(pymupdf.csGRAY,p); q=np.frombuffer(q.samples,np.uint8).reshape(q.h,q.stride)[:,:q.w]
                if a.mode in("RGBA","LA"): a=a.convert(a.mode[:-1])
                g=np.asarray(a.convert("L"),float)
                if g.shape!=q.shape: c["wrong size"]+=1; bad.append((f,x,g.shape,q.shape)); continue
                e=np.abs(g-q).mean(); c["same" if e<3 else "close" if e<16 else "different"]+=1
                if e>=16: bad.append((f,x,n,round(e,1),d.xref_object(x,compressed=True)[:160]))
            except Exception as e: c["error"]+=1; bad.append((f,x,repr(e)[:80]))
        c["listed by mupdf"]+=len(mu); c["missing"]+=len(mu-got)
print(dict(c)); [print(*b) for b in bad[:14]]
