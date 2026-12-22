# Debug build over the corpus: every debug_assert and overflow check armed.
cargo build 2>&1 | grep -E '^error'; for f in corpus/*.pdf; do timeout 100 target/debug/blitzpdf $f > /dev/null || echo "FAIL $f"; done; echo debug-run done
