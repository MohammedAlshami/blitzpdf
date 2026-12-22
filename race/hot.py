"""hot.py FILE [runs] [threads]: hottest source lines, from the built-in sampler."""
import subprocess,sys,collections,os
B="target/prof/release/blitzpdf"
r=subprocess.run([B,sys.argv[1],"--bench",sys.argv[2] if len(sys.argv)>2 else "100","-t",sys.argv[3] if len(sys.argv)>3 else "1"],env={**os.environ,"BLITZ_SAMPLE":"1"},capture_output=True,text=True)
pcs=[x for x in r.stdout.split() if x.startswith("0x")]; c=collections.Counter(pcs)
u=list(c); o=subprocess.run(["addr2line","-Cfie",B,"-a",*u],capture_output=True,text=True).stdout.split("\n")
fn=collections.Counter(); inl=collections.Counter(); ln=collections.Counter(); cur=None; first=True
stack={}
for l in o:
    if l.startswith("0x"): cur=hex(int(l,16)); stack[cur]=[]
    elif cur: stack[cur].append(l)
for a,n in c.items():
    s=stack.get(a,[]); fr=[(s[i],s[i+1].split(" (")[0]) for i in range(0,len(s)-1,2)]
    mine=[(f,l) for f,l in fr if "pdf_reader/src" in l]
    if not mine: fn["(outside) "+(fr[0][0] if fr else "?")]+=n; continue
    fn[mine[-1][0]]+=n; inl[mine[0][0]]+=n; ln[mine[0][1].split("/src/")[-1]+"  <- "+(mine[1][1].split("/src/")[-1] if len(mine)>1 else "")]+=n
t=sum(c.values()); print("samples",t)
for f,n in fn.most_common(14): print(f"{100*n/t:5.1f}%  {f[:90]}")
print('-- innermost inlined function')
for f,n in inl.most_common(22): print(f"{100*n/t:5.1f}%  {f[:90]}")
print()
for f,n in ln.most_common(70): print(f"{100*n/t:5.1f}%  {f}")
