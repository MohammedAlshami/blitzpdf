# Everything that must hold before a change is kept. Usage: check.sh REFERENCE_BINARY TMPDIR
R=$1; T=$2; B=target/release/blitzpdf
cargo build --release 2>&1 | grep -E '^(error|warning)' -A9 && { echo ABORT; exit 1; }
RUSTFLAGS="-C target-cpu=x86-64-v3 --cfg tiny" cargo build --target-dir target/tiny 2>&1 | grep -E '^(error|warning)' -A9 && { echo ABORT; exit 1; }
cargo test --release 2>&1 | grep -E '^error|panicked|FAILED|result: ok. [1-9]'
bash race/dbg.sh; python3 race/windows.py $B target/tiny/debug/blitzpdf 40 $T
for f in corpus/*.pdf; do for t in 0 1 3 40; do cmp <($B $f -t $t) <($R $f) || echo "DIFF $f -t $t"; done; cmp <(target/tiny/debug/blitzpdf $f) <($R $f); done; echo check done
python3 race/lost.py $B 40 $T
