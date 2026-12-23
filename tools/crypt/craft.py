"""craft.py BIN DEBUG_BIN DIR MUTANTS : encrypted files MuPDF cannot write, made by an encrypter of its own (Python's
cryptography), checked against the known text and, as judges of the files, MuPDF and PDFium. Then mutated dictionaries."""
import sys,subprocess,random,zlib,os,hashlib,warnings,collections
warnings.filterwarnings("ignore")
from cryptography.hazmat.primitives.ciphers import Cipher,modes,algorithms as A
try: from cryptography.hazmat.decrepit.ciphers.algorithms import ARC4
except ImportError: ARC4=A.ARC4
B,DBG,D,N=sys.argv[1],sys.argv[2],sys.argv[3],int(sys.argv[4])
PAD=bytes.fromhex("28BF4E5E4E758A4164004E56FFFA01082E2E00B6D0683E802F0CA9FE6453697A")
md5=lambda b:hashlib.md5(b).digest()
class R4:  # OpenSSL's legacy provider may be off, so by hand
    def __new__(c,k,d):
        s=list(range(256)); j=0
        for i in range(256): j=(j+s[i]+k[i%len(k)])&255; s[i],s[j]=s[j],s[i]
        o=bytearray(); i=j=0
        for b in d: i=(i+1)&255; j=(j+s[i])&255; s[i],s[j]=s[j],s[i]; o.append(b^s[(s[i]+s[j])&255])
        return bytes(o)
def aes(k,iv,d,pad=True):
    if pad: p=16-len(d)%16; d+=bytes([p])*p
    e=Cipher(A.AES(k),modes.CBC(iv)).encryptor(); return e.update(d)+e.finalize()
def h2b(pw,salt,u,r):
    k=hashlib.sha256(pw+salt+u).digest(); i=0
    while r==6:
        e=aes(k[:16],k[16:32],(pw+k+u)*64,False); k=[hashlib.sha256,hashlib.sha384,hashlib.sha512][sum(e[:16])%3](e).digest(); i+=1
        if i>=64 and e[-1]<=i-32: break
    return k[:32]
def lit(b): return b"("+b"".join(b"\\"+bytes([c]) if c in b"()\\" else {13:b"\\r",10:b"\\n",9:b"\\t",8:b"\\b",12:b"\\f"}.get(c,bytes([c])) for c in b)+b")"
def octal(b): return b"("+b"".join(b"\\%03o"%c+(b"\\\n" if i%7==3 else b"") for i,c in enumerate(b))+b")"
def hx(b): return b"<"+b.hex().encode()+b">"
def hxw(b): return b"< "+b"\n ".join(b"%02X"%c for c in b)+b" >"
TXT=[b"First page, plain words (one)",b"Second page of the document",b"Third page goes last"]
WANT=b"\f".join(TXT)
def make(v=1,r=2,bits=40,cfm=None,user=b"",owner=b"boss",fmt=hx,indirect=False,meta=True,stmf=b"StdCF",crypt=None,xref="table",gen=0,noperms=False,cut=False,filt=b"/Standard",length=None,old=False,noid=False,extra=b""):
    n=bits//8; P=-44; ID=b"" if noid else bytes(range(16)); ent={}
    if v<5:
        pad=lambda p:(p+PAD)[:32]
        k=md5(pad(owner)); 
        if r>2:
            for _ in range(50): k=md5(k)
        O=pad(user)
        for i in range(20 if r>2 else 1): O=R4(bytes(c^i for c in k[:n]),O)
        key=md5(pad(user)+O+P.to_bytes(4,"little",signed=True)+ID+(b"\xff"*4 if r>=4 and not meta else b""))
        if r>2:
            for _ in range(50): key=md5(key[:n])
        key=key[:n]
        if r==2: U=R4(key,PAD)
        else:
            U=md5(PAD+ID)
            for i in range(20): U=R4(bytes(c^i for c in key),U)
            U+=bytes(16)
        ent={b"O":O,b"U":U}
    else:
        rnd=random.Random(3); key=rnd.randbytes(32); s=[rnd.randbytes(8) for _ in range(4)]
        U=h2b(user,s[0],b"",r)+s[0]+s[1]; UE=aes(h2b(user,s[1],b"",r),bytes(16),key,False)
        O=h2b(owner,s[2],U,r)+s[2]+s[3]; OE=aes(h2b(owner,s[3],U,r),bytes(16),key,False)
        pe=P.to_bytes(4,"little",signed=True)+b"\xff"*4+(b"T" if meta else b"F")+b"adb"+b"rand"
        ent={b"O":O,b"U":U,b"OE":OE,b"UE":UE,b"Perms":aes(key,bytes(16),pe,False)}
        if noperms: ent[b"Perms"]=bytes(16)
    def enc(num,g,d,m):
        if m in(None,"Identity"): return d
        if m=="AESV3": return bytes(range(16))+aes(key,bytes(range(16)),d)
        k=md5(key+num.to_bytes(3,"little")+g.to_bytes(2,"little")+(b"sAlT" if m=="AESV2" else b""))[:min(16,n+5)]
        return R4(k,d) if m=="V2" else bytes(range(16))+aes(k,bytes(range(16)),d)
    default=(cfm or "V2") if (v<4 or stmf!=b"Identity") else None
    out=bytearray(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n"); at={}
    def put(num,body,g=0): at[num]=(1,len(out),g); out.extend(b"%d %d obj\n"%(num,g)+body+b"\nendobj\n")
    def stream(num,d,data,g=0,m=default): e=enc(num,g,data,m); put(num,b"<<"+d+b"/Length %d>>stream\n"%len(e)+e+b"\nendstream",g)
    objs={1:b"<</Type/Catalog/Pages 2 0 R/Metadata 9 0 R>>",2:b"<</Type/Pages/Count 3/Kids[10 0 R 11 0 R 12 0 R]/Resources<</Font<</F1 3 0 R>>>>>>",
      3:b"<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>"}
    for i in range(3): objs[10+i]=b"<</Type/Page/Parent 2 0 R/MediaBox[0 0 600 800]/Contents %d %d R>>"%(20+i,gen)
    for i,t in enumerate(TXT):
        c=b"BT /F1 12 Tf 50 700 Td "+lit(t)+b" Tj ET "+b"% filler\n"*(30 if i<2 else 3000); m,d=default,b"/Filter/FlateDecode"
        c=zlib.compress(c)
        if crypt=="identity" and i!=1: m,d=None,b"/Filter[/Crypt/FlateDecode]"+(b"/DecodeParms[<</Name/Identity>> null]" if i else b"")
        if crypt=="named" and i!=1: m,d=cfm,b"/Filter[/Crypt/FlateDecode]/DecodeParms[<</Type/CryptFilterDecodeParms/Name/Two>> null]"
        if crypt=="single" and i==0: c=zlib.decompress(c); m,d=cfm,b"/Filter/Crypt/DecodeParms<</Name/Two>>"
        stream(20+i,d,c,gen,m)
    stream(9,b"/Type/Metadata/Subtype/XML",b"<x/>",0,default if meta else None)
    ev={k:fmt(x) for k,x in ent.items()}; ev[b"P"]=b"%d"%P if r%2 else b"%d"%(P+2**32); ev[b"V"]=b"%d"%v; ev[b"R"]=b"%d"%r; ev[b"Filter"]=filt
    if v!=1 or length: ev[b"Length"]=b"%d"%(length or bits)
    if not meta: ev[b"EncryptMetadata"]=b"false"
    if v>=4:
        one=b"<</Type/CryptFilter/CFM/%s/AuthEvent/DocOpen/Length %d>>"%(cfm.encode(),n)
        if indirect: put(40,one); put(41,b"/"+cfm.encode()); one=b"40 0 R"; two=b"<</CFM 41 0 R>>"
        else: two=one
        ev[b"CF"]=b"<</StdCF %s/Two %s>>"%(one,two); ev[b"StmF"]=ev[b"StrF"]=b"/"+stmf
    if indirect:
        for i,k in enumerate(list(ev)): put(80+i,ev[k]); ev[k]=b"%d 0 R"%(80+i)
    ed=b"<<"+b"".join(b"/"+k+b" "+x+b"\n" for k,x in ev.items())+extra+b">>"
    put(30,ed); idv=b"[%s%s]"%(hx(ID),hx(ID))
    if indirect: put(31,b"[32 0 R 32 0 R]"); put(32,hx(ID)); idv=b"31 0 R"
    if xref=="table":
        for k,b in objs.items(): put(k,b)
        if old: put(70,b"null")
        top=max(at)+1; x=len(out); tr=b"/Size %d/Root 1 0 R"%top; e=b"/Encrypt 30 0 R/ID %s"%idv
        def table(rows): return b"".join(b"%d 1\n%010d %05d n \n"%(k,at[k][1],at[k][2]) for k in rows)
        if cut: return bytes(out)
        out+=b"xref\n0 1\n0000000000 65535 f \n"+table(sorted(at))+b"trailer\n<<"+tr+e+b">>\n"
        if old: y=len(out); out+=b"xref\n"+table([70])+b"trailer\n<<"+tr+b"/Prev %d>>\n"%x; x=y
    else:
        head=b"";body=b""
        for k,b in objs.items(): head+=b"%d %d "%(k,len(body)); body+=b+b"\n"
        stream(60,b"/Type/ObjStm/N %d/First %d/Filter/FlateDecode"%(len(objs),len(head)),zlib.compress(head+body))
        for i,k in enumerate(objs): at[k]=(2,60,i)
        x=len(out); at[61]=(1,x,0); rows=b"".join(bytes([at.get(k,(0,0,0))[0]])+at.get(k,(0,0,0))[1].to_bytes(4,"big")+at.get(k,(0,0,0))[2].to_bytes(2,"big") for k in range(100))
        out+=b"61 0 obj\n<</Type/XRef/Size 100/W[1 4 2]/Root 1 0 R/Encrypt 30 0 R/ID %s/Filter/FlateDecode/Length %d>>stream\n"%(idv,len(zlib.compress(rows)))+zlib.compress(rows)+b"\nendstream\nendobj\n"
    out+=b"startxref\n%d\n%%%%EOF\n"%x
    return bytes(out)
K={"r2":dict(),"r3 40":dict(v=1,r=3),"r3 128":dict(v=2,r=3,bits=128),"r3 56":dict(v=2,r=3,bits=56),"r3 96":dict(v=2,r=3,bits=96),"r3 length in bytes":dict(v=2,r=3,bits=128,length=16),
 "v1 length lies":dict(v=1,r=3,length=128),"r4 V2":dict(v=4,r=4,bits=128,cfm="V2"),"r4 AES":dict(v=4,r=4,bits=128,cfm="AESV2"),"r5":dict(v=5,r=5,bits=256,cfm="AESV3"),"r6":dict(v=5,r=6,bits=256,cfm="AESV3")}
full={}
for k,a in K.items():
    full[k]=a
    for w,x in {"literal":dict(fmt=lit),"octal":dict(fmt=octal),"spaced hex":dict(fmt=hxw),"indirect":dict(indirect=True),"objstm":dict(xref="stream"),"objstm indirect":dict(xref="stream",indirect=True),"generation":dict(gen=3),"old trailer":dict(old=True)}.items(): full[k+", "+w]={**a,**x}
    if a.get("v",1)>=4:
        for w,x in {"metadata plain":dict(meta=False),"StmF Identity":dict(stmf=b"Identity"),"Crypt named":dict(stmf=b"Identity",crypt="named"),"Crypt single":dict(stmf=b"Identity",crypt="single"),"Crypt identity":dict(crypt="identity")}.items(): full[k+", "+w]={**a,**x}
full["r6, bad perms"]={**K["r6"],"noperms":True}; full["r5, bad perms"]={**K["r5"],"noperms":True}
full["r6, no trailer"]={**K["r6"],"cut":True}; full["r3, no trailer nor id"]={**K["r3 128"],"cut":True,"noid":True}
L={k+", locked":{**a,"user":b"secret"} for k,a in K.items()}
L.update({k+", empty owner":{**a,"user":b"secret","owner":b""} for k,a in K.items()})
L["no trailer, id lost"]={**K["r3 128"],"cut":True}
U={"other handler":{**K["r4 AES"],"filt":b"/Adobe.PubSec"},"v3":dict(v=3,r=3),}
def run(b,p,*a):
    try: r=subprocess.run(["prlimit","--as=4000000000",b,p,*a],capture_output=True,timeout=20); return r.returncode,r.stdout,r.stderr[-300:]
    except subprocess.TimeoutExpired: return "HANG",b"",b""
import pymupdf,pypdfium2; pymupdf.TOOLS.mupdf_display_errors(False)
def judges(d):
    o=[]
    try: x=pymupdf.open(stream=d,filetype="pdf"); o.append("LOCKED" if x.needs_pass else b"\f".join(q.get_text().strip().encode() for q in x)==WANT)
    except Exception as e: o.append("error: "+str(e)[:60])
    try: x=pypdfium2.PdfDocument(d); o.append(b"\f".join(q.get_textpage().get_text_range().strip().encode() for q in x)==WANT)
    except Exception as e: o.append("error: "+str(e)[:60])
    return o
norm=lambda t:b"\f".join(x.strip() for x in t.split(b"\f"))
bad=0; tally=collections.Counter(); files=[]
for k,a in {**full,**L,**U}.items():
    d=make(**a); p=f"{D}/{k.replace(' ','_').replace(',','')}.pdf"; open(p,"wb").write(d); j=judges(d); tally[str(j)]+=1
    if k in full: files.append(d)
    for b in(B,DBG):
        for t in"1","3":
            g=run(b,p,"-t",t); ok=(g[0]==0 and norm(g[1])==WANT) if k in full else g[0]==1 and g[1]==b"" and (b"needs a password" in g[2] if k in L else b"unsupported" in g[2])
            if not ok: bad+=1; print("BAD",k,g,"MuPDF, PDFium:",j)
    if k in full and j!=[True,True]: print("note: judges on",repr(k),j)
print("crafted",len(full)+len(L)+len(U),"bad",bad,"judges (MuPDF, PDFium)",dict(tally))
random.seed(9); seen=collections.Counter(); W=[b"0",b"-1",b"99999999999999999999",b"null",b"<<",b">>",b"[",b"]",b"()",b"<>",b"30 0 R",b"/Identity",b"/StdCF",b"/AESV2",b"/AESV3",b"/V2",b"5",b"6",b"4",b"("]
import re
for i in range(N):
    d=bytearray(random.choice(files)); s=d.find(b"30 0 obj"); e=d.find(b"endobj",s) if random.random()<.8 else len(d); s=max(s,0) if random.random()<.8 else 0; only=d[s:s+8]==b"30 0 obj" and e<len(d)
    for _ in range(random.choice((1,1,2,5))):
        q=random.randrange(s,max(s+1,min(e,len(d)))); j=random.randrange(5)
        if j==0: d[q]=random.randrange(256)
        elif j==1: del d[q:q+random.randrange(1,60)]
        elif j==2: d[q:q]=random.choice(W)
        else:
            m=list(re.finditer(rb"/[A-Za-z]+ ?|\b\d+\b|<[0-9a-f]+>",bytes(d[s:e])))
            if m: m=random.choice(m); d[s+m.start():s+m.end()]=random.choice(W)+b" "
    p=f"{D}/m.pdf"; open(p,"wb").write(d); a=run(DBG,p,"-t","3"); b=run(B,p,"-t","1")
    if a[0] not in(0,1) or b[0] not in(0,1) or a[:2]!=b[:2]: bad+=1; print("CRASH/DISAGREE",i,a[0],b[0],a[2]); open(f"{D}/crash{i}.pdf","wb").write(d)
    t=norm(b[1]); seen["error" if b[0] else "right" if t==WANT else "part" if all(x in TXT or not x for x in t.split(b"\f")) else "OTHER, dictionary only" if only else "OTHER"]+=1
    if b[0]==0 and any(x and x not in TXT for x in t.split(b"\f")): open(f"{D}/other{i}.pdf","wb").write(d)
print("mutants",N,dict(seen),"BAD",bad)
