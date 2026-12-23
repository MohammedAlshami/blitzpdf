#!/bin/bash
# Instructions A and B execute on one thread for each corpus file (whole process, text thrown away).
# Unlike times, these counts do not depend on what else the machine does. Needs valgrind (or VALGRIND=path).
# Usage: count.sh A_BIN B_BIN [name-filter]
V=${VALGRIND:-valgrind}
n() { $V --tool=callgrind --callgrind-out-file=/dev/null "$1" "$2" -t 1 2>&1 >/dev/null | awk '/Collected/{print $4}'; }
for f in corpus/*$3*.pdf; do
  a=$(n "$1" "$f"); b=$(n "$2" "$f")
  awk -v f="$(basename "$f")" -v a="$a" -v b="$b" 'BEGIN{printf "%-20s %10.2f M %10.2f M  %+.2f%%\n",f,a/1e6,b/1e6,(b/a-1)*100}'
done
