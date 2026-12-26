"""Draws PDFs at random from folders and sorts them by language. sample.py OUTDIR N ROOT...
Writes OUTDIR/<language>.txt (one path per line) and keeps the readers' texts in OUTDIR/refs/."""
import sys,os,random,json,subprocess,hashlib,re,collections,unicodedata
from concurrent.futures import ThreadPoolExecutor
H=os.path.dirname(os.path.abspath(__file__))
STOP={"english":"the of and to in is for that with are","german":"der die und das ist nicht mit von den eine","french":"le les des et dans une est pour que du",
"spanish":"el los las una por con para del como se","portuguese":"os uma para com não dos ao pela são em","italian":"il della che di per sono gli una nel dei",
"indonesian":"yang dan di dengan untuk pada ini dari dalam adalah","turkish":"ve bir bu ile için olarak olan daha da göre","polish":"w z na się jest oraz nie do że przez",
"vietnamese":"và của các là trong được có cho không những","czech":"a se na je v že které jako pro byl","romanian":"și în care este pentru din sau prin nu ale"}
STOP={k:set(v.split()) for k,v in STOP.items()}
def ref(f,out):
    p=f"{out}/refs/{hashlib.sha1(f.encode()).hexdigest()}.json"
    if not os.path.exists(p):
        try: subprocess.run([sys.executable,H+"/refs.py",f,p+".t"],capture_output=True,timeout=150); os.replace(p+".t",p)
        except Exception: return None
    return p
def language(t):
    c=collections.Counter()
    for x in t[:60000]:
        if not x.isalpha(): continue
        o=ord(x)
        c["arabic" if 0x600<=o<0x780 or 0xfb50<=o<0xff00 else "hebrew" if 0x590<=o<0x600 else "cyrillic" if 0x400<=o<0x530 else "greek" if 0x370<=o<0x400 else
          "japanese" if 0x3040<=o<0x3100 else "korean" if 0xac00<=o<0xd7b0 else "chinese" if 0x4e00<=o<0xa000 else "indic" if 0x900<=o<0xe00 else "thai" if 0xe00<=o<0xe80 else "latin" if o<0x250 or 0x1e00<=o<0x1f00 else "other"]+=1
    n=sum(c.values())
    if n<300: return "no_text"
    if c["japanese"]>.05*n: return "japanese"
    if c["arabic"]>.3*n: return "persian_urdu" if sum(x in "پچژگکیےٹڈ" for x in t[:60000])>.02*n else "arabic"
    k,v=c.most_common(1)[0]
    if k!="latin": return k if v>.4*n else "mixed"
    for z in("arabic","chinese","korean","cyrillic","indic","thai","hebrew","greek"):
        if c[z]>.12*n: return z
    w=collections.Counter(re.findall(r"[^\W\d_]+",t[:60000].lower())); s={k:sum(w[x] for x in v) for k,v in STOP.items()}; k=max(s,key=s.get)
    return k if s[k]>.04*sum(w.values()) else "latin_other"
if __name__=="__main__":
    out,n=sys.argv[1],int(sys.argv[2]); os.makedirs(out+"/refs",exist_ok=True); fs=[]
    for r in sys.argv[3:]: x=[l.strip() for l in open(r)]; random.Random(7).shuffle(x); fs+=x[:n]
    def one(f):
        try:
            if not 2000<os.path.getsize(f)<12e6: return f,None
            p=ref(f,out); o=json.load(open(p)); t=max((" ".join(o[k] or []) for k in("pdfium","mupdf","poppler")),key=len)
            return f,language(unicodedata.normalize("NFKC",t))
        except Exception: return f,None
    L=collections.defaultdict(list)
    with ThreadPoolExecutor(int(os.environ.get("JOBS","5"))) as ex:
        for f,l in ex.map(one,fs): L[l or "unreadable"].append(f)
    for k,v in L.items(): open(f"{out}/{k}.txt","w").write("\n".join(v)+"\n"); print(k,len(v))
