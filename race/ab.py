"""ab.py A_BIN B_BIN [-t THREADS] [-n ROUNDS] [name-filter]
Interleaved A/B timing under a machine-wide lock; best-of is robust to noise from other jobs.
Also reports whether both binaries print identical bytes."""
import subprocess,glob,os,sys,fcntl,math
a=sys.argv[1:]; opt={"-t":"1","-n":"7"}
for k in list(opt):
    if k in a: i=a.index(k); opt[k]=a[i+1]; del a[i:i+2]
A,B=a[:2]; flt=a[2] if len(a)>2 else ""
def t(b,f):
    pin=["taskset","-c","6"] if opt["-t"]=="1" else []
    return float(subprocess.run([*pin,b,f,"-t",opt["-t"],"--bench","12"],capture_output=True,text=True).stdout.split()[0])
g=0;n=0
print(f"{'':20}{'A ms':>9}{'B ms':>9}  speedup  output")
for f in sorted(glob.glob("corpus/*.pdf")):
    if flt not in f: continue
    x=y=9e9
    for _ in range(int(opt["-n"])):
        with open("/tmp/romapdf_bench.lock","w") as l:
            fcntl.flock(l,fcntl.LOCK_EX); x=min(x,t(A,f)); y=min(y,t(B,f))
    same=subprocess.run([A,f],capture_output=True).stdout==subprocess.run([B,f],capture_output=True).stdout
    g+=math.log(x/y); n+=1
    print(f"{os.path.basename(f):20}{x:9.3f}{y:9.3f}   x{x/y:.3f}  {'same' if same else 'DIFFERENT'}",flush=True)
print(f"geomean speedup x{math.exp(g/n):.3f}")
