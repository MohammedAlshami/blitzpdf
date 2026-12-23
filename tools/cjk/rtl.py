"""rtl.py BLITZ : right-to-left text in the ways producers store it; what each extractor makes of it."""
import sys
sys.path.insert(0,"tools/cjk"); from families import pdf,outs
from cases import st,tu,TU,T0
def doc(items): # [(x, visual string)] ; code = CID = position in the alphabet used
    al=sorted({c for _,s in items for c in s}); m={c:k+1 for k,c in enumerate(al)}
    body=b"BT /F1 10 Tf "; px=0
    for x,s in items: body+=b"%d 0 Td <"%(x-px) if px else b"%d 700 Td <"%x; px=x; body+=b"".join(b"%04x"%m[c] for c in s)+b"> Tj "
    t=b"%d beginbfchar "%len(al)+b"".join(b"<%04x> <%s> "%(m[c],c.encode("utf-16-be").hex().encode()) for c in al)+b"endbfchar"
    return pdf(body+b"ET",b"/Identity-H",b"Identity",b"/DW 500",{5:T0(b"/Identity-H",TU),12:tu(t,b"<0000> <ffff>")})
he="שלום עולם"; ar="السلام عليكم"
pf="ﺍﻟﺴﻼﻡ" # presentation forms, logical order
C=[("Hebrew, visual, one string",[(100,he[::-1])],he),("Hebrew, visual, word by word leftwards",[(150,he[:4][::-1]),(120,he[5:][::-1])],he),
 ("Hebrew, logical, glyph by glyph leftwards",[(300-5*k,c) for k,c in enumerate(he) if c!=" "],he),
 ("Arabic, visual, one string",[(100,ar[::-1])],ar),("Arabic forms, visual",[(100,pf[::-1])],"السلام"),
 ("Hebrew with number, visual",[(100,"2024 תנשב ןכ")],"כן בשנת 2024"),("Hebrew in English, visual",[(100,"the word םולש means peace")],"the word שלום means peace"),
 ("Hebrew, LOGICAL order drawn rightwards",[(100,he)],he),("brackets, visual",[(100,")םולש( ןכ")],"כן (שלום)")]
if __name__=="__main__":
    for n,i,want in C:
        g=outs(doc(i)); print(f"{n:42} logical text {want!r}"); [print(f"    {w:7}{'LOGICAL' if ' '.join(t.split())==want else 'as drawn' if ''.join(t.split())==''.join(''.join(s for _,s in sorted(i)).split()) else 'other':9}{t.strip()!r}") for w,t in zip(("blitz","pdfium","mupdf"),g)]
