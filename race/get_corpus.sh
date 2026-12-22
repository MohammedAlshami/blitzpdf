#!/bin/bash
# Downloads the 9 public race PDFs into corpus/ (not kept in git). Then run: python3 race/baseline.py
mkdir -p corpus && cd corpus && printf '*\n' > .gitignore
get(){ [ -s "$1" ] || curl -sSL --fail --max-time 200 -o "$1" "$2" || echo "FAILED $1"; }
get source2e.pdf https://mirrors.ctan.org/macros/latex/base/source2e.pdf
get geotopo.pdf https://raw.githubusercontent.com/py-pdf/sample-files/main/009-pdflatex-geotopo/GeoTopo.pdf
get pdfspec.pdf https://opensource.adobe.com/dc-acrobat-sdk-docs/pdfstandards/PDF32000_2008.pdf
for i in 2201.00214v1 1707.09725v1 2201.00037v1 1602.06541v2 2201.00069v1 1601.03642v1; do get $i.pdf https://arxiv.org/pdf/$i; done
# source2e.pdf changes with each LaTeX release: numbers in docs/ belong to exactly these files.
sha256sum -c ../race/corpus.sha256
