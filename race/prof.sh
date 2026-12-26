RUSTFLAGS="-C target-cpu=x86-64-v3 --cfg prof" cargo build --release --target-dir target/prof 2>&1 | grep -E '^error' -A9
for f in ${@:-source2e pdfspec geotopo 2201.00214v1 1601.03642v1}; do echo "== $f"; ROMAPDF_PROF=1 target/prof/release/romapdf corpus/$f.pdf -t 1 --bench 8 2>&1 | tail -9; done
