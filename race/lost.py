"""lost.py BINARY RUNS TMPDIR : heavy pages in documents of >64 pages must never go missing on many threads."""
import sys,subprocess,zlib,random
b,n,t=sys.argv[1],int(sys.argv[2]),sys.argv[3]; r=random.Random(1); bad=0
for d in range(4):
    N=[70,80,120,200][d]; o=[b"<</Type/Catalog/Pages 2 0 R>>",b"<</Type/Pages/Count %d/Kids[%s]/Resources<</Font<</F 3 0 R>>>>>>"%(N,b" ".join(b"%d 0 R"%(4+2*i) for i in range(N))),b"<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>"]
    for i in range(N):
        heavy=r.random()<.4; c=b"BT /F 9 Tf 9 9 Td (page%d) Tj ET\n"%i+(b"".join(b"%d %d m %d %d l S\n"%tuple(r.randrange(999) for _ in range(4)) for _ in range(20000)) if heavy else b"")
        z=zlib.compress(c,1); o+=[b"<</Type/Page/Parent 2 0 R/Contents %d 0 R>>"%(5+2*i),b"<</Filter/FlateDecode/Length %d>>stream\n"%len(z)+z+b"\nendstream"]
    f=b"%PDF-1.4\n"; x=[]
    for i,q in enumerate(o): x.append(len(f)); f+=b"%d 0 obj"%(i+1)+q+b"\nendobj\n"
    f+=b"xref\n0 %d\n0000000000 65535 f \n"%(len(o)+1)+b"".join(b"%010d 00000 n \n"%k for k in x)+b"trailer<</Size %d/Root 1 0 R>>startxref\n%d\n%%%%EOF"%(len(o)+1,len(f))
    p=f"{t}/lost{d}.pdf"; open(p,"wb").write(f); want=subprocess.run([b,p,"-t","1"],capture_output=True).stdout
    assert want.count(b"page")==N
    for k in range(n):
        g=subprocess.run([b,p,"-t",["0","4","8","16","40"][k%5]],capture_output=True).stdout
        bad+=g!=want
print(f"{4*n} runs, {bad} with missing or different text")
sys.exit(bad>0)
