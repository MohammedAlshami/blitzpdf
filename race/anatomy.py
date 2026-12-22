import pymupdf,glob,re,zlib,time,collections,os
for f in sorted(glob.glob("corpus/*.pdf")):
    d=pymupdf.open(f); raw=dec=0; ops=collections.Counter(); T=0; bt=0; lines=0; seen=set()
    shapes=collections.Counter()
    for pg in d:
        for x in pg.get_contents():
            c=d.xref_stream_raw(x); s=d.xref_stream(x); raw+=len(c); dec+=len(s)
            try:
                t=time.perf_counter(); zlib.decompress(c); T+=time.perf_counter()-t
            except Exception: pass
            z=re.sub(rb'\((?:\\.|[^\\()])*\)|<[0-9A-Fa-f\s]*>',b'S',s)
            z=re.sub(rb'[-+]?\d*\.?\d+',b'N',z)
            ops.update(re.findall(rb"(?<![/\w])[A-Za-z'\"*]+(?![\w])",z))
            z=re.sub(rb'\[[NS\s]*\]',b'A',z)
            shapes.update(z.split(b'\n'))
    fonts=set()
    for i in range(1,d.xref_length()):
        if d.xref_get_key(i,"Type")[1]=="/Font": fonts.add((d.xref_get_key(i,"Subtype")[1],d.xref_get_key(i,"Encoding")[0],d.xref_get_key(i,"ToUnicode")[0]))
    print(f"\n{os.path.basename(f)} size={os.path.getsize(f)//1024}K content raw={raw//1024}K dec={dec//1024}K zlib={T*1e3:.1f}ms xref={d.xref_length()}")
    print("  ops",[(k.decode(),v) for k,v in ops.most_common(12)])
    tot=sum(shapes.values()); print("  lineshapes: top20 cover %.0f%% of %d; distinct %d"%(100*sum(v for _,v in shapes.most_common(20))/tot,tot,len(shapes)),shapes.most_common(3))
    print("  fonts",sorted(fonts))
