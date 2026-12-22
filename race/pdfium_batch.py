"""Used by the test page. stdin: u32 processes, u32 n, n * (u64 pdf size, u64 text size), then all pdfs, then all of our texts.
stdout: JSON with PDFium's wall time and, per file, its time and how much of the text agrees (characters in the same order)."""
import sys,struct,json,time,os,contextlib,io
from multiprocessing import get_context
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
import baseline
sys.argv=["x","NOTHING"]
with contextlib.redirect_stdout(io.StringIO()): import compare
r=sys.stdin.buffer; procs,n=struct.unpack("<II",r.read(8))
sizes=[struct.unpack("<QQ",r.read(16)) for _ in range(n)]
P=[r.read(a) for a,_ in sizes]; T=[r.read(b) for _,b in sizes]
def extract(i):
    t=time.perf_counter()
    try: s=baseline.pdfium(P[i])
    except Exception: s=None
    return i,(time.perf_counter()-t)*1e3,s
def score(a):
    i,s=a
    if s is None: return i,None
    x=T[i].decode("utf-8","replace").split("\f"); y=s.split("\f")
    if not "".join(x).split() and not "".join(y).split(): return i,100.0
    return i,compare.score(x,y)[1]
order=sorted(range(n),key=lambda i:-len(P[i])); ms=[0]*n; txt=[None]*n; same=[None]*n
def go(run):
    t=time.perf_counter()
    for i,m,s in run(extract,order): ms[i]=m; txt[i]=s
    return (time.perf_counter()-t)*1e3
ctx=get_context("fork")
with ctx.Pool(8) as pool:
    pool.map(abs,range(64))           # processes are up before the clock starts
    if procs==1: wall=go(map)
    else: wall=go(pool.imap_unordered)
    for i,v in pool.imap_unordered(score,[(i,txt[i]) for i in order]): same[i]=v
print(json.dumps({"wall":wall,"processes":procs,"files":[{"ms":a,"same":b} for a,b in zip(ms,same)]}))
