"""Dev-time only: packs Adobe's CMap resources for src/cmaps.rs.
usage: python3 tools/gen_cmaps.py CMAP_RESOURCES_DIR MAPPING_RESOURCES_PDF_DIR   (checkouts of the two
repositories at github.com/adobe-type-tools; BSD licence, see data/LICENSE-adobe-cmaps.txt)
Writes data/cmaps.bin (DEFLATE blobs) and src/cmap_index.rs (what is where). Uses pigz -11 if installed.

Blob of a CMap: runs of `code -> cid`, sorted by (bytes in the code, code), as four columns, each led by its
length: number of codes in the run - 1, gap to the end of the run before, cid - (last cid + 1), all varints, the
last zigzag; the fourth holds, per code length 1..4, the number of runs. Only what differs from the parent is
listed; cid 0 takes a mapping away. Codes of the Unicode CMaps are characters, whatever form they have in a file.
Blob of a collection: runs `cid -> character` in the same way, the last column being: number of runs, then for
each cid that needs more than one character `cid gap, UTF-8 length, UTF-8`."""
import sys,re,os,glob,subprocess,shutil,zlib
CM,MP=sys.argv[1:3]
COLL=["Japan1","GB1","CNS1","Korea1","KR"]
def parse(p):
    s=re.sub(r"(?m)^%.*$","",open(p,encoding="latin1").read())
    use=re.search(r"/(\S+)\s+usecmap",s); wm=re.search(r"/WMode (\d)",s)
    sp=[(bytes.fromhex(a),bytes.fromhex(b)) for blk in re.findall(r"begincodespacerange(.*?)endcodespacerange",s,re.S) for a,b in re.findall(r"<(\w+)>\s*<(\w+)>",blk)]
    m={}
    for k,blk in re.findall(r"begincid(range|char)(.*?)endcid",s,re.S):
        if k=="range":
            for a,b,c in re.findall(r"<(\w+)>\s*<(\w+)>\s*(\d+)",blk):
                for i in range(int(b,16)-int(a,16)+1): m[len(a)//2,int(a,16)+i]=int(c)+i
        else:
            for a,c in re.findall(r"<(\w+)>\s*(\d+)",blk): m[len(a)//2,int(a,16)]=int(c)
    return use and use[1],int(wm[1]) if wm else 0,sp,m
def vi(n):
    o=bytearray()
    while n>127: o.append(n&127|128); n>>=7
    o.append(n); return bytes(o)
zz=lambda n:n*2 if n>=0 else -n*2-1
def deflate(b):
    if shutil.which("pigz"):
        z=subprocess.run(["pigz","-11","-z","-c"],input=b,capture_output=True,check=True).stdout; assert zlib.decompress(z)==b
        return z[2:-4]
    c=zlib.compressobj(9,8,-15); return c.compress(b)+c.flush()
def columns(items): # [(section, key, value)] sorted; returns the three columns and runs per section
    runs=[]
    for s,k,v in items:
        if runs and runs[-1][0]==s and runs[-1][1]+runs[-1][3]==k and runs[-1][2]+runs[-1][3]==v: runs[-1][3]+=1
        else: runs.append([s,k,v,1])
    a=b=c=b""; end=0; val=0; sec=None; n={}
    for s,k,v,l in runs:
        if s!=sec: end=0; sec=s
        a+=vi(l-1); b+=vi(k-end); c+=vi(zz(v-val)); end=k+l; val=v+l; n[s]=n.get(s,0)+1
    return [a,b,c],n
join=lambda cols:b"".join(vi(len(c))+c for c in cols)
FORM=lambda n:next((i for i,k in((1,"UCS2"),(1,"UTF16"),(2,"UTF8"),(3,"UTF32")) if n.startswith("Uni") and k in n),0)
SRC={}
for p in sorted(glob.glob(CM+"/*/CMap/*")):
    n=os.path.basename(p); c=p.split("/")[-3].split("-")[1]
    if c in COLL and not n.startswith("Adobe-") and n!="WP-Symbol": SRC[n]=(COLL.index(c),*parse(p))
def whole(n):
    _,u,_,_,m=SRC[n]; return {**(whole(u) if u else {}),**m}
def space(n): return SRC[n][3] or space(SRC[n][1])
def chars(n,m):
    f=FORM(n); e=[None,"utf-16-be","utf-8","utf-32-be"][f]
    return m if not f else {(1,ord(k.to_bytes(l,"big").decode(e))):v for (l,k),v in m.items()}
FULL={n:chars(n,whole(n)) for n in SRC}
blob=b""; at={}; ent=[]; names=sorted(SRC,key=lambda n:(n.endswith("V"),"UTF16" not in n,n)); done=[]; raw=0
def add(b):
    global blob,raw
    raw+=len(b); z=deflate(b)
    if z not in at: at[z]=(len(blob),len(z)); blob+=z
    return at[z]
depth={}
for n in names:
    c,f=SRC[n][0],FULL[n]; best=None
    for p in [None]+[q for q in done if SRC[q][0]==c and depth[q]<3 and bool(FORM(q))==bool(FORM(n))]:
        g=FULL[p] if p else {}
        d=sorted((k[0],k[1],f.get(k,0)) for k in f.keys()|g.keys() if f.get(k,0)!=g.get(k,0))
        cols,cnt=columns(d); b=join(cols+[b"".join(vi(cnt.get(i,0)) for i in(1,2,3,4))]); z=len(zlib.compress(b,9))
        if best is None or z<best[0]: best=(z,p,b)
    _,p,b=best; done.append(n); depth[n]=depth[p]+1 if p else 0; o,l=add(b)
    sp=[[len(a),int.from_bytes(a,"big"),int.from_bytes(z,"big")] for a,z in space(n)]
    ent.append((n,f'    E {{ name: b"{n}", coll: {c}, form: {FORM(n)}, vert: {str(bool(SRC[n][2])).lower()}, base: {done.index(p) if p else 255}, at: ({o}, {l}), space: &[{", ".join("(%d, %#x, %#x)"%tuple(s) for s in sp)}] }},\n'))
split=len(blob); cent=[]
for c in COLL:
    s=re.sub(r"(?m)^%.*$","",open(f"{MP}/pdf2unicode/Adobe-{c}-UCS2",encoding="latin1").read()); m={}
    for k,blk in re.findall(r"beginbf(range|char)(.*?)endbf",s,re.S):
        blk=re.sub(r"\s+"," ",blk)
        if k=="char": it=[(a,a,b) for a,b in re.findall(r"<(\w+)> ?<(\w+)>",blk)]
        else:
            assert "[" not in blk; it=re.findall(r"<(\w+)> ?<(\w+)> ?<(\w+)>",blk)
        for a,b,t in it:
            for i in range(int(b,16)-int(a,16)+1):
                t2=(int(t,16)+i).to_bytes(len(t)//2,"big").decode("utf-16-be")
                if t2!="\ufffd": m[int(a,16)+i]=t2
    cols,cnt=columns([(0,k,ord(v)) for k,v in sorted(m.items()) if len(v)==1]); x=vi(cnt[0]); last=0
    for k,v in sorted(m.items()):
        if len(v)>1: u=v.encode(); x+=vi(k-last)+vi(len(u))+u; last=k
    o,l=add(join(cols+[x])); cent.append(f'    (b"{c}", {max(m)+1}, ({o}, {l})),\n'); print(c,len(m),"cids",l,"bytes")
os.makedirs("data",exist_ok=True); open("data/cmaps.bin","wb").write(blob)
open("src/cmap_index.rs","w").write("// Generated by tools/gen_cmaps.py from Adobe's cmap-resources and mapping-resources-pdf\n// (BSD licence: data/LICENSE-adobe-cmaps.txt).\nuse super::E;\n"
 f"pub static CMAPS: [E; {len(ent)}] = [\n"+"".join(e for _,e in ent)+f"];\n/// Ordering, number of CIDs, where the CID -> Unicode table is.\npub static COLLECTIONS: [(&[u8], usize, (usize, usize)); {len(cent)}] = [\n"+"".join(cent)+"];\n")
print(len(ent),"CMaps",split,"bytes; total",len(blob),"raw",raw)
