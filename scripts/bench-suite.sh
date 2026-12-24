#!/bin/bash
# Run `aky bench-suite` on one or more binaries: one thread, one pinned core,
# binaries interleaved, best of ROUNDS (default 3). With two or more, the
# last column compares each with the first (above 1.00 is faster).
# usage: scripts/bench-suite.sh <binary>...
#   scripts/bench-suite.sh /tmp/aky-before target/release/aky
# Compare binaries built with the same profile. A decision count marked `*`
# differs from the first binary's: the games changed, so read that row with
# care.
CORE=${CORE:-14}; ROUNDS=${ROUNDS:-3}
tmp=$(mktemp -d); trap 'rm -r "$tmp"' EXIT
for r in $(seq "$ROUNDS"); do
  n=0
  for b in "$@"; do
    n=$((n + 1))
    RAYON_NUM_THREADS=1 taskset -c "$CORE" "$b" bench-suite > "$tmp/$n.$r" || { echo "$b failed" >&2; exit 1; }
    awk -v n=$n -F'\t' 'NR > 1 { print n "\t" $0 }' "$tmp/$n.$r" >> "$tmp/all"
  done
done
i=0; for b in "$@"; do i=$((i + 1)); echo "# $i: $b"; done
awk -F'\t' '
  { k = $1 SUBSEP $2; if (!($2 in seen)) { seen[$2] = 1; order[++m] = $2 }
    if ($1 > bins) bins = $1
    unit[$2] = $4; dec[k] = $5
    if (!(k in best) || ($4 == "s" ? $3 < best[k] : $3 > best[k])) best[k] = $3 }
  END {
    printf "%-20s %-12s", "workload", "unit"
    for (b = 1; b <= bins; b++) printf " %12s", "#" b
    if (bins > 1) printf "  vs #1"
    print ""
    for (i = 1; i <= m; i++) {
      w = order[i]; printf "%-20s %-12s", w, unit[w]
      for (b = 1; b <= bins; b++) printf " %11s%s", best[b, w], (dec[b, w] != dec[1, w] ? "*" : " ")
      for (b = 2; b <= bins; b++) printf "  %.2f", (unit[w] == "s" ? best[1, w] / best[b, w] : best[b, w] / best[1, w])
      print ""
    } }' "$tmp/all"
