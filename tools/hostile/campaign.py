"""campaign.py BIN OUT SECONDS [FIRST_SEED] [WORKERS] [FILES_PER_PACK] : makes packs with mutate.py and lets the `fuzz` example read
them until the time is over. Files that crash or fail are kept in OUT as SEED.pdf with a line in OUT/log.txt; the last line counts
the files. A crash does not end it. AddressSanitizer and guard pages end the process, so those come out as crashes."""
import os, re, subprocess, sys, threading, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

BIN, OUT, SECONDS = os.path.abspath(sys.argv[1]), sys.argv[2], float(sys.argv[3])
FIRST, WORKERS, N = (int(sys.argv[k]) if len(sys.argv) > k else v for k, v in ((4, 0), (5, 3), (6, 400)))
os.makedirs(OUT, exist_ok=True)
END, LOCK, HERE = time.time() + SECONDS, threading.Lock(), os.path.dirname(os.path.abspath(__file__))
ENV = {"ASAN_OPTIONS": "quarantine_size_mb=8:hard_rss_limit_mb=700:detect_leaks=0:allocator_may_return_null=1", "RUST_BACKTRACE": "0", **os.environ}
total = {"files": 0, "bad": 0, "packs": 0}


def note(line):
    with LOCK, open(f"{OUT}/log.txt", "a") as f: f.write(line + "\n")
    print(line, flush=True)


def keep(pack, k, seed, why):
    b = open(pack, "rb").read(); at = 0
    for _ in range(k): at += 4 + int.from_bytes(b[at:at + 4], "little")
    open(f"{OUT}/{seed}.pdf", "wb").write(b[at + 4:at + 4 + int.from_bytes(b[at:at + 4], "little")]); note(f"{seed}: {why}")
    total["bad"] += 1


def work(w):
    pack, turn = f"{OUT}/w{w}.pack", 0
    while time.time() < END:
        seed = FIRST + (turn * WORKERS + w) * N; turn += 1; at = 0
        subprocess.run([sys.executable, f"{HERE}/mutate.py", pack, str(N), str(seed)], check=True)
        while at < N:
            try: p = subprocess.run([BIN, pack, "20", str(at)], capture_output=True, text=True, errors="replace", env=ENV, timeout=600); code, text = p.returncode, p.stdout + p.stderr
            except subprocess.TimeoutExpired: code, text = "hangs", ""
            for m in re.finditer(r"BAD \S+\.(\d+)\.pdf: (.*)", text):
                k = int(m[1]); where = re.findall(r"panicked at (\S+):\n(.*)", text)
                keep(pack, k, seed + k, m[2] + (" " + " | ".join(sorted({" ".join(x) for x in where})[:4]) if m[2] == "panic" else "")); os.path.exists(f := f"{pack}.{k}.pdf") and os.remove(f)
            if code in (0, 1): break
            now = open(pack + ".now").read()
            why = re.findall(r"(?:ERROR: AddressSanitizer|SUMMARY: |memory allocation|panicked|hard rss).*", text)
            if now == "batch": note(f"pack {seed}: exit {code} in a batch {why[:3]}"); os.rename(pack, f"{OUT}/{seed}.pack"); total["bad"] += 1; break
            keep(pack, int(now), seed + int(now), f"exit {code} {why[:3]}"); at = int(now) + 1
        with LOCK: total["files"] += N; total["packs"] += 1


t = [threading.Thread(target=work, args=(w,)) for w in range(WORKERS)]
start = time.time(); [x.start() for x in t]; [x.join() for x in t]
note(f"{os.path.basename(BIN)}: {total['files']} files from seed {FIRST} (each read in 5 ways and in 3 batches), {total['bad']} bad, {time.time() - start:.0f} s")
