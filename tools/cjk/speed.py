"""speed.py BASE NEW : Identity-H text in hex, in literal strings and in short TJ pieces; and simple fonts in hex.
Interleaved runs under the machine-wide lock of race/ab.py; best of 9 x 12."""
import sys,subprocess,fcntl,random,zlib
sys.path.insert(0,"tools/cjk"); B=sys.argv[2]; sys.argv=[sys.argv[0],B]+[sys.argv[1]]
from families import pdf,lit
from cases import st,tu,TU,T0
r=random.Random(3); I=b"Identity"
words=[bytes(r.randrange(36,90) for _ in range(r.randrange(2,10))) for _ in range(400)]
w2=lambda w:b"".join(b"\0"+bytes([c]) for c in w)
def body(f,n=9000): return b"BT /F1 9 Tf 9 700 Td 11 TL "+b"\n".join(f([r.choice(words) for _ in range(12)])+b" T*" for _ in range(n))+b" ET"
line=lambda ws:b"\3".join(ws)
kinds={"hex, whole lines":(lambda ws:b"<"+w2(line(ws)).hex().encode()+b"> Tj",0),"hex, words in TJ":(lambda ws:b"["+b"-3".join(b"<"+w2(w+b"\3").hex().encode()+b">" for w in ws)+b"] TJ",0),
 "hex, 1-3 glyphs in TJ":(lambda ws:b"["+b"4".join(b"<"+w2(w[:3]).hex().encode()+b">" for w in ws*2)+b"] TJ",0),
 "literal, whole lines":(lambda ws:lit(w2(line(ws)))+b" Tj",0),"simple font, hex":(lambda ws:b"<"+b" ".join(ws).hex().encode()+b"> Tj",1),
 "90ms-RKSJ, Japanese":(lambda ws:lit("日本語の文字コード、カタカナ漢字".encode("cp932")*3)+b" Tj",2)}
W=b"/W[0["+b" ".join(b"%d"%r.randrange(200,900) for _ in range(100))+b"]]"
for k,(f,simple) in kinds.items():
    c=body(f)
    if simple==1: c=c.replace(b"/F1 ",b"/F2 ")
    x={5:T0(b"/Identity-H",TU),12:tu(b"1 beginbfrange <0003> <0061> <0020> endbfrange",b"<0000> <ffff>")} if simple<2 else {}
    P="target/cjk/s.pdf"; d=pdf(c,b"/90ms-RKSJ-H" if simple==2 else b"/Identity-H",b"Japan1" if simple==2 else I,W,x)
    z=zlib.compress(c); d=d.replace(b"<</Length %d>>stream\n"%len(c)+c,b"<</Filter/FlateDecode/Length %d>>stream\n"%len(z)+z); open(P,"wb").write(d) # the xref is off: repaired on opening
    from families import subprocess as sp
    t=[9e9,9e9]
    for _ in range(9):
        with open("/tmp/romapdf_bench.lock","w") as l:
            fcntl.flock(l,fcntl.LOCK_EX)
            for q,b in enumerate((sys.argv[2],sys.argv[1])): t[q]=min(t[q],float(sp.run(["taskset","-c","6",b,P,"-t","1","--bench","12"],capture_output=True,text=True).stdout.split()[0]))
    o=[sp.run([b,P],capture_output=True).stdout for b in(sys.argv[2],sys.argv[1])]
    print(f"{k:24} {len(c)>>10:6} KB  base {t[0]:7.3f} ms  new {t[1]:7.3f} ms  x{t[0]/t[1]:.2f}",f"{len(o[1])>>10} KB of text","same" if o[0]==o[1] else "DIFFERENT",flush=True)
