"""fuzz.py BINARY ROMAPDF_DEBUG N : hostile CMaps, crafted and mutated. Fails on a crash, a hang (over 2 s for the
release build), more than 1 GB of address space, or if the two builds differ."""
import sys,random,subprocess,time,zlib
sys.path.insert(0,"tools/cjk"); A,D,N=sys.argv[1],sys.argv[2],int(sys.argv[3])
from families import pdf,lit
from cases import st,tu,TU,T0,em,ttf,FD,C
def z(b,d=b""): c=zlib.compress(b,9); return b"<<%s/Filter/FlateDecode/Length %d>>stream\n"%(d,len(c))+c+b"\nendstream"
def run(b,t=20):
    s=time.time()
    try: r=subprocess.run(["prlimit","--as=1000000000",b,"target/cjk/z.pdf","-t","1"],capture_output=True,timeout=t); return r.returncode,r.stdout,time.time()-s,r.stderr[-300:]
    except subprocess.TimeoutExpired: return "HANG",b"",t,b""
s=b"BT /F1 10 Tf 300 700 Td (ABCDEFGH\x82\xa0\x81\x41) Tj <0102034142434482a08e> Tj [<41> 900 (BC)] TJ ET"
J,I=b"Japan1",b"Identity"; R=b"1 begincidrange "; E=b" endcidrange "
full=b"<00000000> <ffffffff> 0 "; two=b"<0000> <ffff> 0 "
H={"huge ranges":{10:z(R+full*300000+E)},"two-byte ranges":{10:z(R+two*300000+E)},"many pages":{10:z(R+b"".join(b"<%08x> <%08x> 5 "%(k<<8,k<<8) for k in range(300000))+E)},
 "cid overflow":{10:st(R+b"<00> <ff> 65535 <00> <ff> 99999999999999999999 <00> <ff> -5 "+E)},"backwards":{10:st(R+b"<ff> <00> 1 <ffff> <00> 1 <> <> 1 <0102030405060708> <0102030405060708> 1"+E)},
 "self UseCMap":{10:em(R+b"<00> <ff> 0"+E).replace(b"/Type/CMap",b"/Type/CMap/UseCMap 10 0 R")},
 "circle of three":{10:z(R+two*99999+E,b"/UseCMap 13 0 R"),13:z(R+two*99999+E,b"/UseCMap 14 0 R"),14:z(R+two*99999+E,b"/UseCMap 10 0 R")},
 "usecmap again and again":{10:z(b"/UniJIS-UTF16-H usecmap "*300000)},"usecmap itself":{10:em(b"/X usecmap "+R+b"<00> <ff> 0"+E)},
 "codespaces":{10:z(b"9 begincodespacerange "+b"<00> <ff> <0000> <ffff> <000000> <ffffff> <00000000> <ffffffff> <ff> <00> <1234> <12> "*50000+b"endcodespacerange")},
 "ToUnicode huge":{5:T0(b"10 0 R",TU),10:em(R+b"<00> <ff> 0"+E),12:z(b"1 beginbfrange "+b"<00000000> <ffffffff> <0041> <0000> <ffff> <00410042004300440045> "*200000+b"endbfrange")},
 "ToUnicode huge, Identity":{5:T0(b"/Identity-H",TU),12:z(b"1 beginbfrange "+b"<0000> <ffff> <0041> <0000> <ffff> <00410042004300440045> "*200000+b"endbfrange")},
 "W huge":{5:T0(b"/Identity-V"),"w":b"/W2[%s]/DW2[1]"%(b"0 65535 -500 1 1 "*100000)},"W2 odd":{5:T0(b"/Identity-V"),"w":b"/W2[1[1]2[]3 4 5]/DW2[]"},
 "gid map to itself":{5:T0(b"/Identity-H"),7:FD,11:st(ttf(["a","b"])),13:st(b"\xff\xff"*70000),"w":b"/CIDToGIDMap 13 0 R"},
 "font file is a cmap":{5:T0(b"/Identity-H"),7:FD,11:em(R+E)}}
bad=0
def check(name,d,strict=True):
    global bad
    open("target/cjk/z.pdf","wb").write(d); a=run(A); b=run(D,60); msg=""
    if a[0] not in(0,1) or b[0] not in(0,1): msg=f"CRASH {a[0]} {b[0]} {a[3] or b[3]}"
    elif a[:2]!=b[:2]: msg="BUILDS DIFFER"
    elif a[2]>2: msg="SLOW"
    if msg: bad+=1; print(msg,name,"%.2f s"%a[2],len(d)); open("target/cjk/bad%d.pdf"%bad,"wb").write(d)
    return a
for n,x in H.items():
    x=dict(x); w=x.pop("w",b""); a=check(n,pdf(s,b"10 0 R",J if "ToU" not in n and "gid" not in n else I,w,x)); print(f"{n:28} {a[2]*1e3:6.0f} ms {len(a[1])} bytes")
import rtl
C=C+[(n,None,rtl.doc(i),0,0,{},0) for n,i,_ in rtl.C]
random.seed(8); words=[b"<",b">",b"<<",b"[",b"]",b"(",b"endcidrange",b"begincidrange",b"begincidchar",b"usecmap",b"beginbfrange",b"<00> <ffffffff> 1",b"/WMode 1 def",b"/Identity-V usecmap",b"/GBK2K-V usecmap",b"/Encoding/90ms-RKSJ-V",b"/UseCMap 10 0 R",b"%",b"-1",b"99999999999"]
seen=0
for i in range(N):
    n,c,enc,coll,w,x,_=random.choice(C); x={k:v for k,v in x.items() if v}
    d=bytearray(enc if c is None else pdf(c,enc,coll,w,x)); lo=d.find(b"4 0 obj")
    for _ in range(random.choice((1,2,5,20))):
        p=random.randrange(lo,len(d)); t=random.randrange(5)
        if t==0: d[p]=random.randrange(256)
        elif t==1: d[p]=random.choice(b"0123456789abcdef<>[]/ ")
        elif t==2: del d[p:p+random.randrange(1,30)]
        elif t==3: d[p:p]=random.choice(words)
        else: d[p:p]=d[max(0,p-60):p]*random.choice((1,1,30))
    seen+=len(check(f"mutant {i} of {n}",bytes(d))[1])>1
print(N,"mutants,",seen,"with text; BAD",bad)
