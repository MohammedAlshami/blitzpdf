#!/bin/bash
# build.sh KIND... : the `fuzz` example, and the unit tests, in builds that notice bad memory accesses. They go to tmp/fuzz-KIND and tmp/test-KIND.
#   asan   AddressSanitizer, overflow checks, debug assertions (nightly compiler)
#   debug  overflow checks and debug assertions
#   guard, front   the code as released, every allocation with unreadable pages around it (guard.rs)
#   plain  as released          base  as released, for processors without AVX2
set -e
cd "$(dirname "$0")/../.."; mkdir -p tmp
V3="-Ctarget-cpu=x86-64-v3"; CHECKS="-Cdebug-assertions=on -Coverflow-checks=on"
for k in "$@"; do
    case $k in
        asan) F="-Zsanitizer=address $V3 $CHECKS";;
        debug) F="$V3 $CHECKS -Ctarget-feature=+crt-static";;
        guard) F="$V3 --cfg guard -Ctarget-feature=+crt-static";;
        front) F="$V3 --cfg guard --cfg guard=\"front\" -Ctarget-feature=+crt-static";;
        plain) F="$V3 -Ctarget-feature=+crt-static";;
        base) F="-Ctarget-cpu=x86-64 $CHECKS";;
        *) echo "unknown: $k"; exit 2;;
    esac
    N=; [ $k = asan ] && [ -z "$NIGHTLY" ] && N=+nightly
    T="--release --target x86_64-unknown-linux-gnu --target-dir target/$k --message-format=json-render-diagnostics"
    exe() { python3 -c 'import sys, json
for l in sys.stdin:
    m = json.loads(l)
    if m.get("executable") and m["target"]["name"] == sys.argv[1]: print(m["executable"])' $1; }
    P=$PATH; [ $k = asan ] && P=${NIGHTLY:-.}:$PATH
    cp "$(PATH=$P RUSTFLAGS=$F cargo $N build $T --example fuzz | exe fuzz)" tmp/fuzz-$k
    cp "$(PATH=$P RUSTFLAGS=$F cargo $N test $T --lib --no-run | exe blitzpdf)" tmp/test-$k
    # Is somebody watching at all? A read out of bounds must end the program.
    for side in $(case $k in asan) echo behind before;; guard) echo behind;; front) echo before;; esac); do
        if tmp/fuzz-$k probe $side 2>/dev/null; then echo "$k does not notice a read $side the data"; exit 1; fi
    done
    echo "built $k"
done
