"""hostile.py BASE NEW DEBUG : crafted + mutated PDFs. Fails on crash, hang, or (crafted ones) output unlike BASE."""
import sys,subprocess,random,zlib,struct,collections
BASE,NEW,DBG=sys.argv[1:4]; P="target/h/x.pdf"
def run(b,*a):
    try: r=subprocess.run(["prlimit","--as=4000000000",b,P,*a],capture_output=True,timeout=20); return r.returncode,r.stdout,r.stderr[-300:]
    except subprocess.TimeoutExpired: return "HANG",b"",b""
def pdf(npages=300,mode="table",pred=None,count=None,nest=False,eol=b" \n",breakrow=None,W=(1,3,1),index=None,selfstm=False,comment=False):
    """Pages; mode table | stream (dictionaries in object streams)."""
    o={}; o[1]=b"<</Type/Catalog/Pages 2 0 R>>"
    font=3; o[3]=b"<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>"
    pg=[10+2*i for i in range(npages)]
    kids=pg[:]
    if nest: # an inner node hidden where /Count claims only pages
        o[5]=b"<</Type/Pages/Parent 2 0 R/Count 2/Kids[%s]>>"%b" ".join(b"%d 0 R"%k for k in pg[-2:]); kids=pg[:-2]+[5]
    o[2]=b"<</Type/Pages/Resources<</Font<</F1 3 0 R>>>>/Count %d/Kids[%s]>>"%(len(kids) if count is None else count,b" ".join(b"%d 0 R"%k for k in kids))
    st={}
    for i,k in enumerate(pg):
        o[k]=b"<</Type/Page/Parent 2 0 R/Contents %d 0 R>>"%(k+1)
        c=zlib.compress(b"".join(b"BT /F1 12 Tf 10 %d Td (page number %d) Tj ET "%(i+20*j,i) for j in range(1 if i%50 else 400))); st[k+1]=c
    out=bytearray(b"%PDF-1.5\n"); ent={}
    def put(n,body): ent[n]=(1,len(out),0); out.extend(b"%d 0 obj\n"%n+body+b"\nendobj\n")
    def stream(d,c): return b"<<%s/Length %d>>stream\n"%(d,len(c))+c+b"\nendstream"
    for n,c in st.items(): put(n,stream(b"/Filter/FlateDecode",c))
    top=10+2*npages+1
    if mode=="table":
        for n,b in o.items(): put(n,b)
    else:
        ks=sorted(o); 
        size=1500 if selfstm=="big" else 40
        for g in range(0,len(ks),size):
            part=ks[g:g+size]; sn=top; top+=1
            head=b"";body=b""
            for n in part: head+=b"%d %d%s"%(n,len(body),b" %x\n" if comment else b" "); body+=o[n]+b" "
            c=zlib.compress(head+body)
            for i,n in enumerate(part): ent[n]=(2,sn,i)
            if selfstm is True: ent[sn]=(2,sn,0)
            else: put(sn,stream(b"/Type/ObjStm/N %d/First %d/Filter/FlateDecode"%(len(part),len(head)),c))
    x=len(out)
    if mode=="table":
        rows=[b"0000000000 65535 f"+eol]
        for n in range(1,top): rows.append(b"%010d 00000 %s"%((ent[n][1],b"n") if n in ent else (0,b"f"))+eol)
        if breakrow: rows[breakrow]=b"%d 0 n\n"%ent[breakrow][1]
        out+=b"xref\n0 %d\n"%top+b"".join(rows)+b"trailer\n<</Size %d/Root 1 0 R>>\n"%top
    else:
        ent[top]=(1,x,0); w0,w1,w2=W; r=[]
        for n in range(top+1):
            a,b,c=ent.get(n,(0,0,0)); r.append((a.to_bytes(w0,"big") if w0 else b"")+b.to_bytes(w1,"big")+c.to_bytes(w2,"big"))
        w=w0+w1+w2; raw=b"".join(r); parm=b""
        if pred:
            q=b"";prev=bytes(w)
            for i,a in enumerate(r):
                t=2 if pred=="up" else i%5
                if t==0:q+=b"\0"+a
                elif t==1:q+=b"\1"+bytes((a[j]-(a[j-1] if j else 0))&255 for j in range(w))
                elif t==2:q+=b"\2"+bytes((a[j]-prev[j])&255 for j in range(w))
                elif t==3:q+=b"\3"+bytes((a[j]-((a[j-1] if j else 0)+prev[j])//2)&255 for j in range(w))
                else:
                    l=b""
                    for j in range(w):
                        A,B,C=(a[j-1] if j else 0),prev[j],(prev[j-1] if j else 0);e=A+B-C
                        l+=bytes([(a[j]-min((A,B,C),key=lambda v:abs(e-v)))&255])
                    q+=b"\4"+l
                prev=a
            raw=q; parm=b"/DecodeParms<</Predictor 12/Columns %d>>"%w
        ix=index or b""
        out+=b"%d 0 obj\n"%top+stream(b"/Type/XRef/Size %d/W[%d %d %d]/Root 1 0 R/Filter/FlateDecode"%(top+1,w0,w1,w2)+ix+parm,zlib.compress(raw))+b"\nendobj\n"
    out+=b"startxref\n%d\n%%%%EOF\n"%x
    return bytes(out)
C={ "table":pdf(),"table crlf":pdf(eol=b"\r\n"),"odd rows":pdf(eol=b"\n"),"one odd row":pdf(breakrow=10),"one odd unused-late":pdf(breakrow=600),
 "count lies":pdf(count=7),"count huge":pdf(count=10**19),"hidden node":pdf(nest=True),"hidden node objstm":pdf(nest=True,mode="stream"),
 "stream":pdf(mode="stream"),"up":pdf(mode="stream",pred="up"),"all predictors":pdf(mode="stream",pred="mix"),
 "wide W":pdf(mode="stream",W=(1,8,2)),"W 1 4 2":pdf(mode="stream",W=(1,4,2),pred="up"),"W 2 4 2":pdf(mode="stream",W=(2,4,2)),
 "Index explicit":pdf(mode="stream",index=b"/Index[0 %d]"%(10+600+1+9)),"comments in pairs":pdf(mode="stream",comment=True),"big objstm":pdf(3000,mode="stream",selfstm="big",W=(1,3,2)),
 "few":pdf(3),"one":pdf(1),"9 pages":pdf(9,mode="stream") }
bad=0
for k,d in C.items():
    open(P,"wb").write(d); want=run(BASE,"-t","1")
    for b in (NEW,DBG):
        for t in "0","1","5","16":
            g=run(b,"-t",t)
            if g[:2]!=want[:2]: bad+=1; print("DIFF",k,t,b,want[0],len(want[1]),g[0],len(g[1]),g[2])
    if not want[1] : print("note: base finds nothing in",k)
H={"self-contained objstm":pdf(mode="stream",selfstm=True),"empty":b"","junk":b"%PDF"+bytes(range(256))*50,
 "kids loop":pdf().replace(b"/Contents 11 0 R",b"/Kids[2 0 R]    "),
 "huge size":b"%PDF\n1 0 obj<</Type/XRef/Size 99999999999999999999/W[8 8 8]/Index[18446744073709551615 9]/Root 1 0 R/Length 48>>stream\n"+b"\xff"*48+b"\nendstream startxref 5",
 "huge table":b"%PDF\nxref\n18446744073709551615 18446744073709551615\n0000000000 00000 n \ntrailer<</Root 1 0 R>>startxref 5"}
for k,d in H.items():
    open(P,"wb").write(d); w=run(BASE)
    for t in "0","1","16":
        g=run(DBG,"-t",t); 
        if g[0] not in (0,1): bad+=1; print("CRASH",k,t,g[0],g[2],"base:",w[0])
random.seed(5); src=[pdf(60),pdf(60,mode="stream"),pdf(60,mode="stream",pred="up"),open("corpus/1601.03642v1.pdf","rb").read()]
n=diff=0; seen=collections.Counter()
for i in range(int(sys.argv[4])):
    d=bytearray(src[i%4]); j=random.randrange(4)
    tail=random.random()<.5
    for _ in range(random.choice((1,3,20))):
        p=random.randrange(max(0,len(d)-6000),len(d)) if tail else random.randrange(len(d))
        if j==0:d[p]=random.randrange(256)
        elif j==1:d[p]=random.choice(b"0123456789<>[]/ R")
        elif j==2:del d[p:p+random.randrange(1,40)]
        else:d[p:p]=d[max(0,p-50):p]
    open(P,"wb").write(d)
    w=run(BASE,"-t","1"); a=run(DBG,"-t","5"); b=run(NEW,"-t","1"); n+=1
    if a[0] not in (0,1) or b[0] not in (0,1):
        same=w[0] not in (0,1); seen["also base" if same else "NEW ONLY"]+=1
        if not same: bad+=1; print("CRASH",i,a[0],b[0],a[2],"base",w[0]); open(f"target/h/crash{i}.pdf","wb").write(d)
    elif a[:2]!=b[:2]: bad+=1; print("THREADS DISAGREE",i); open(f"target/h/dis{i}.pdf","wb").write(d)
    elif a[1]!=w[1]: diff+=1; open(f"target/h/diff{i}.pdf","wb").write(d)
print("mutants",n,"output unlike base",diff,"crashes",dict(seen),"BAD",bad)
