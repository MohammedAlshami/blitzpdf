#!/bin/bash
# Is the text still what it was on 2026-12-23? (Accuracy patches change it on purpose: then update the file.)
while read -r h f; do [ "$(target/release/blitzpdf corpus/$f | sha256sum | cut -d' ' -f1)" = "$h" ] && echo "same     $f" || echo "CHANGED  $f"; done < race/expected-output.sha256
