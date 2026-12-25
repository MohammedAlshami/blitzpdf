"""Finds rare languages fast: reads with our own program, passes on what is not English or Arabic. more.py BINARY LIST OUT"""
import sys,subprocess,os,unicodedata
from concurrent.futures import ThreadPoolExecutor
from sample import language
def one(f):
    try:
        if not 2000<os.path.getsize(f)<12e6: return f,None
        t=subprocess.run([sys.argv[1],f,"-t","1"],capture_output=True,timeout=20).stdout.decode("utf-8","replace")
        return f,language(unicodedata.normalize("NFKC",t))
    except Exception: return f,None
with ThreadPoolExecutor(4) as ex, open(sys.argv[3],"w") as o:
    for f,l in ex.map(one,[x.strip() for x in open(sys.argv[2])]):
        if l and l not in("english","arabic","no_text"): o.write(f"{l}\t{f}\n"); o.flush()
