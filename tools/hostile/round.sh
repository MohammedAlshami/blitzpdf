#!/bin/bash
# round.sh SEED SECONDS KIND... : one campaign after the other, each with its own seeds; findings in tmp/found-KIND.
S=$1; T=$2; shift 2
for k in "$@"; do python3 tools/hostile/campaign.py tmp/fuzz-$k tmp/found-$k $T $S ${WORKERS:-3} 300; S=$((S + 1000000)); done
