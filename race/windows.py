"""Window-edge test: long synthetic pages with awkward spacing must give the same text
from the normal build, a build with tiny windows, and a stream too filtered to be windowed."""
import random,zlib,subprocess,os,sys,tempfile
def pdf(content,filt):
    d=zlib.compress(content,random.choice([1,6,9])); f=b"/FlateDecode"
    if filt: d=d.hex().encode()+b">"; f=b"[/ASCIIHexDecode/FlateDecode]"
    objs=[b"<</Type/Catalog/Pages 2 0 R>>",b"<</Type/Pages/Kids[3 0 R]/Count 1>>",b"<</Type/Page/Parent 2 0 R/Contents 4 0 R/Resources<</Font<</F1 5 0 R/LongFontName99 5 0 R>>>>>>",b"<</Length %d/Filter%s>>stream\n"%(len(d),f)+d+b"\nendstream",b"<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>"]
    o=b"%PDF-1.4\n"; x=[]
    for i,b in enumerate(objs): x.append(len(o)); o+=b"%d 0 obj"%(i+1)+b+b"\nendobj\n"
    p=len(o); o+=b"xref\n0 6\n0000000000 65535 f \n"+b"".join(b"%010d 00000 n \n"%k for k in x)+b"trailer<</Size 6/Root 1 0 R>>\nstartxref\n%d\n%%%%EOF"%p
    return o
def gap(r): return b" "*(1 if r.random()<.6 else r.choice([3,9,40,90,700,3000])) if r.random()<.97 else b"%c omment ( [\n"
def content(r):
    o=[]; n=0; k=0
    while n<r.choice([200_000,700_000]):
        g=lambda:gap(r); k+=1; w=b"w%d"%k; t=r.random()
        if t<.25: s=b"BT"+g()+b"/F1"+g()+b"9"+g()+b"Tf"+g()+b"%d"%r.randint(-50,500)+g()+b"%d"%r.randint(0,800)+g()+b"Td"+g()+b"("+w+b")"+g()+b"Tj"+g()+b"ET"
        elif t<.45: s=b"BT /LongFontName99 8 Tf 1"+g()+b"0"+g()+b"0"+g()+b"1"+g()+b"%d"%r.randint(0,500)+g()+b"%d"%r.randint(0,800)+g()+b"Tm"+g()+b"["+g()+b"("+w+b")"+g()+b"-300"+g()+b"(a\\)b)"+b"]"+g()+b"TJ T* 1 0 (q"+w+b")"+g()+b'"'+g()+b"("+w+b")"+g()+b"'"+g()+b"ET"
        elif t<.6: s=b"q"+g()+b"1"+g()+b"0"+g()+b"0"+g()+b"1"+g()+b"%d"%r.randint(0,99)+g()+b"%d"%r.randint(0,99)+g()+b"cm"+g()+b"0 0 m 5 5 l S"+g()+b"Q"
        elif t<.7: s=b"q 1 0 0 1 %d 0 cm"%r.randint(0,9)
        elif t<.8: s=b"Q"
        elif t<.83: s=b"BI /W 9 /H 9 ID "+bytes(r.randrange(256) for _ in range(r.choice([20,5000]))).replace(b"EI",b"")+b"\nEI"
        else: s=b"1.5 2.25 m 3 4 l S "*r.randint(1,40)
        o.append(s+b"\n"); n+=len(s)
    return b"".join(o)
A,B,N=sys.argv[1],sys.argv[2],int(sys.argv[3]); bad=0; tot=0; W=G=0
d=tempfile.mkdtemp(dir=sys.argv[4])
for seed in range(N):
    r=random.Random(seed); random.seed(seed); c=content(r); outs=[]
    for filt in(0,1):
        p=f"{d}/{filt}.pdf"; open(p,"wb").write(pdf(c,filt))
        for b in(A,B): outs.append(subprocess.run([b,p],capture_output=True).stdout)
    tot+=len(outs[0]); import re; want=re.findall(rb'w\d+(?=\))',c); got=set(re.findall(rb'w\d+',outs[0])); W+=len(want); G+=sum(x in got for x in want)
    
    if len(set(outs))!=1: bad+=1; print("DIFF seed",seed,[len(x) for x in outs])
print(f"{N} files, {tot} bytes of text, {bad} different; {G}/{W} words found")
sys.exit(bad>0)
