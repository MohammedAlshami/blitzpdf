"""A tiny network that names a glyph from its shape. train.py DATA.npz OUT.bin [epochs]
Tested on font families it has not seen. Weights are written as 8-bit integers for src/shape.rs."""
import sys,time,collections
import numpy as np, torch, torch.nn as nn, torch.nn.functional as F
torch.manual_seed(0); rng=np.random.default_rng(0)
z=np.load(sys.argv[1]); px,ex,ch,fam,agree=z["px"],z["ex"],z["ch"],z["fam"],z["agree"]
# Families per character: a class needs several, or it is a quirk of one font.
F1=collections.defaultdict(set); N=collections.Counter(ch.tolist())
for c,f in zip(ch.tolist(),fam.tolist()): F1[c].add(f)
cls=sorted(c for c in N if N[c]>=8 and len(F1[c])>=3); idx={c:i for i,c in enumerate(cls)}
keep=np.array([c in idx for c in ch.tolist()])&(agree>=.8); px,ex,ch,fam=px[keep],ex[keep],ch[keep],fam[keep]; y=np.array([idx[c] for c in ch.tolist()])
fams=sorted(set(fam.tolist())); rng.shuffle(fams); hold=set(fams[:len(fams)//6]); te=np.array([f in hold for f in fam.tolist()])
full="--all" in sys.argv
tr=np.ones(len(y),bool) if full else ~te
print(len(cls),"classes",tr.sum(),"train",te.sum(),"test shapes from",len(hold),"unseen families"); dev="cuda" if torch.cuda.is_available() else "cpu"
S=np.array([1,1,1,1,1,1],np.float32)
def tens(m): return torch.from_numpy(px[m].astype(np.float32)/255).view(-1,1,24,24).to(dev),torch.from_numpy(np.clip(ex[m],-2,2)*S).to(dev),torch.from_numpy(y[m]).to(dev)
class Net(nn.Module):
    def __init__(s,k):
        super().__init__(); s.a=nn.Conv2d(1,16,3,stride=2,padding=1); s.b=nn.Conv2d(16,32,3,stride=2,padding=1); s.c=nn.Conv2d(32,48,3,stride=2,padding=1); s.d=nn.Linear(48*9+6,160); s.e=nn.Linear(160,k); s.p=nn.Dropout(.2)
    def forward(s,x,e):
        x=F.relu(s.a(x)); x=F.relu(s.b(x)); x=F.relu(s.c(x)); return s.e(s.p(F.relu(s.d(torch.cat([x.flatten(1),e*4],1)))))
def fit(m,ep,quiet=False):
    X,E,Y=tens(m); net=Net(len(cls)).to(dev); w=1/np.sqrt(np.bincount(y[m],minlength=len(cls)).clip(1)); samp=torch.from_numpy(w[y[m]]).double()
    opt=torch.optim.AdamW(net.parameters(),2e-3,weight_decay=.02); B=512; steps=ep*len(Y)//B; sch=torch.optim.lr_scheduler.OneCycleLR(opt,4e-3,total_steps=steps+1); t=time.time()
    for s in range(steps):
        i=torch.multinomial(samp,B,replacement=True).to(dev); x,e=X[i],E[i]
        # Slightly slanted, moved or stretched versions of the same shape.
        n=len(i); th=torch.zeros(n,2,3,device=dev); th[:,0,0]=1+.12*(torch.rand(n,device=dev)-.5); th[:,1,1]=1+.12*(torch.rand(n,device=dev)-.5); th[:,0,1]=.35*(torch.rand(n,device=dev)-.5); th[:,:,2]=.06*(torch.rand(n,2,device=dev)-.5)
        x=F.grid_sample(x,F.affine_grid(th,x.shape,align_corners=False),align_corners=False); e=e+.012*torch.randn_like(e)
        l=F.cross_entropy(net(x,e),Y[i],label_smoothing=.03); opt.zero_grad(); l.backward(); opt.step(); sch.step()
        if not quiet and s%(max(1,steps//4))==0: print(f"step {s} loss {l.item():.3f} {time.time()-t:.0f}s",flush=True)
    return net.eval()
def prob(net,m):
    X,E,_=tens(m)
    with torch.no_grad(): return torch.cat([net(X[k:k+4096],E[k:k+4096]).softmax(1) for k in range(0,len(X),4096)]).cpu()
ep=int(sys.argv[3]) if len(sys.argv)>3 and sys.argv[3].isdigit() else 40
# Files lie, so some labels are wrong: drop those that networks which never saw the font family firmly contradict.
fold={f:i%4 for i,f in enumerate(fams)}; fo=np.array([fold[f] for f in fam.tolist()]); lie=np.zeros(len(y),bool)
for k in range(4):
    v=fo==k; p=prob(fit(~v,max(8,ep//3),True),v); c,g=p.max(1); mine=p[torch.arange(len(p)),torch.from_numpy(y[v])]; lie[v]=((c>.8)&(mine<.02)).numpy()
bad=collections.Counter(chr(cls[i]) for i in y[lie]); print("dropped as lies",lie.sum(),bad.most_common(25)); tr&=~lie
net=fit(tr,ep); print("parameters",sum(p.numel() for p in net.parameters())); XT,ET,YT=tens(te&~lie)
net.eval()
with torch.no_grad(): P=torch.cat([net(XT[k:k+4096],ET[k:k+4096]).softmax(1) for k in range(0,len(YT),4096)]) if len(YT) else None
c,g=P.max(1); ok=(g==YT); print(f"{'(seen)' if full else 'unseen families'}: right {100*ok.float().mean():.2f}%")
for q in(.5,.8,.9,.95,.99): m=c>=q; print(f"  sure >= {q}: {100*m.float().mean():.1f}% of glyphs, right {100*ok[m].float().mean():.3f}%")
bad=collections.Counter((chr(cls[a]),chr(cls[b])) for a,b,o in zip(YT.tolist(),g.tolist(),ok.tolist()) if not o); print("most confused",bad.most_common(40))
import struct
with open(sys.argv[2],"wb") as f:
    f.write(struct.pack("<H",len(cls))+b"".join(struct.pack("<I",c) for c in cls))
    for p in(net.a.weight,net.a.bias,net.b.weight,net.b.bias,net.c.weight,net.c.bias,net.d.weight,net.d.bias,net.e.weight,net.e.bias):
        v=p.detach().cpu().numpy().ravel(); s=max(abs(v).max(),1e-9)/127; f.write(struct.pack("<fI",s,v.size)+np.round(v/s).astype(np.int8).tobytes())
torch.save({"net":net.state_dict(),"cls":cls},sys.argv[2]+".pt")
if len(z["ufont"]):
    with torch.no_grad(): U=net(torch.from_numpy(z["upx"].astype(np.float32)/255).view(-1,1,24,24).to(dev),torch.from_numpy(np.clip(z["uex"],-2,2)*S).to(dev)).softmax(1)
    c,g=U.max(1); print("unknown glyphs named with >= .9:",(c>=.9).sum().item(),"of",len(c)); seen=set()
    for f,k,p,q in zip(z["ufont"],z["ucode"],c.tolist(),g.tolist()):
        if (f,k) in seen or len(seen)>60: continue
        seen.add((f,k)); print(f"{f}:{k}->{chr(cls[q])}({p:.2f})",end="  ")
    print()
