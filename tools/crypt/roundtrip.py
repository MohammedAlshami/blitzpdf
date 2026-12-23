"""roundtrip.py BIN DIR [KB] : corpus files encrypted by MuPDF in every way it
offers must give the text of the original; with a real password, an error."""
import pymupdf,subprocess,glob,os,sys
B,D=sys.argv[1:3]; big=int(sys.argv[3]) if len(sys.argv)>3 else 10**9
def run(f,*a):
    r=subprocess.run([B,f,*a],capture_output=True,timeout=300); return r.returncode,r.stdout,r.stderr
M={"rc4-40":pymupdf.PDF_ENCRYPT_RC4_40,"rc4-128":pymupdf.PDF_ENCRYPT_RC4_128,"aes-128":pymupdf.PDF_ENCRYPT_AES_128,"aes-256":pymupdf.PDF_ENCRYPT_AES_256}
bad=n=0
for f in sorted(glob.glob("corpus/*.pdf")):
    if os.path.getsize(f)>big*1024: continue
    want=run(f)[1]; assert want
    for m,e in M.items():
        for objs in (0,1):
            for user,owner,ok in (("","boss",1),("","",1),("secret","boss",0)):
                p=f"{D}/{os.path.basename(f)[:-4]}.{m}.{objs}.{'open' if ok else 'locked'}{len(owner)}.pdf"
                d=pymupdf.open(f)
                if d.needs_pass: sys.exit("locked input")
                d.save(p,encryption=e,user_pw=user,owner_pw=owner,use_objstms=objs); d.close()
                for t in "1","0":
                    g=run(p,"-t",t); n+=1
                    good=g[:2]==(0,want) if ok else g[0]==1 and g[1]==b"" and b"needs a password" in g[2]
                    if not good: bad+=1; print("BAD",p,t,g[0],len(g[1]),len(want),g[2][-100:])
                os.path.getsize(f)<1500000 or os.remove(p)
print("runs",n,"bad",bad)
