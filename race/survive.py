"""Does the layout reader get through every file? survive.py LIST [what] : panics, errors, time-outs, slowest."""
import sys,subprocess,time
from concurrent.futures import ThreadPoolExecutor
fs=[l.split("\t")[0].strip() for l in open(sys.argv[1]) if l.strip()]; w=sys.argv[2] if len(sys.argv)>2 else "tables"
def one(f):
    t=time.time()
    try: r=subprocess.run(["target/release/layout",f,w],stdout=subprocess.DEVNULL,stderr=subprocess.PIPE,timeout=60); return f,r.returncode,r.stderr.decode()[-160:],time.time()-t
    except subprocess.TimeoutExpired: return f,"TIMEOUT","",60
with ThreadPoolExecutor(6) as ex: R=list(ex.map(one,fs))
bad=[r for r in R if r[1]!=0]; print(len(R),"files",len(bad),"bad"); [print(*b) for b in bad[:20]]; print("slowest",[(round(r[3],2),r[0][-40:]) for r in sorted(R,key=lambda r:-r[3])[:5]])
