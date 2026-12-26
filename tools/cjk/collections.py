"""collections.py BINARY MAPPING_RESOURCES_PDF_DIR : every CID of every collection, Identity-H and no ToUnicode, against Adobe's
file; and how often PDFium and MuPDF agree with it."""
import sys,re,subprocess,glob
sys.path.insert(0,"tools/cjk"); from families import pdf,B
import pymupdf,pypdfium2
for c in "Japan1","GB1","CNS1","Korea1","KR":
    s=re.sub(r"(?m)^%.*$","",open(f"{sys.argv[2]}/pdf2unicode/Adobe-{c}-UCS2",encoding="latin1").read()); m={}
    for k,blk in re.findall(r"beginbf(range|char)(.*?)endbf",s,re.S):
        for l in blk.strip().split("\n"):
            h=[bytes.fromhex(x) for x in re.findall(r"<(\w+)>",l)]
            a=int.from_bytes(h[0],"big"); b=int.from_bytes(h[-2],"big") if len(h)>2 else a
            for i in range(b-a+1): m[a+i]=(int.from_bytes(h[-1],"big")+i).to_bytes(len(h[-1]),"big").decode("utf-16-be")
    n=max(m)+1; ids=[k for k in range(1,n) if m.get(k,"\ufffd").strip()]
    # one line per CID
    t=b"BT /F1 8 Tf 10 9 Td 9 TL "+b" ".join(b"T* <%04x> Tj"%k for k in ids)+b" ET"
    P="target/cjk/c.pdf"; open(P,"wb").write(pdf(t,b"/Identity-H",c.encode()).replace(b"[0 0 612 792]",b"[0 -999999 612 792]"))
    g=subprocess.run([B,P],capture_output=True).stdout.decode().split("\n"); g=[x for x in g if x]
    assert len(g)==len(ids),(len(g),len(ids))
    bad=[(k,m.get(k),x) for k,x in zip(ids,g) if x!=m.get(k,"\ufffd")]
    print(c,len(ids),"cids; unlike Adobe:",len(bad),bad[:5],end=" ")
    d=pymupdf.open(P)[0].get_text("rawdict")["blocks"]; mu={}
    for b in d:
        for l in b.get("lines",[]):
            for sp in l["spans"]:
                for ch in sp["chars"]: mu.setdefault(round(-ch["origin"][1]/9),"") ; mu[round(-ch["origin"][1]/9)]+=ch["c"]
    ys=sorted(mu,reverse=True)
    if len(ys)==len(ids): diff=[(k,m.get(k),mu[y]) for k,y in zip(ids,ys) if mu[y]!=m.get(k,"\ufffd")]; print("mupdf differs:",len(diff),diff[:4])
    else: print("mupdf lines",len(ys))
