#!/bin/bash
# Fuzz with random two-color decks drawn from the whole card corpus, so
# every card gets played. usage: scripts/fuzz-random.sh [binary] [games]
# Exits 1 if any run panics, leaves a game unfinished, gives no result, or
# takes over FUZZ_TIMEOUT seconds (default 600): a run that long holds a
# game that does not end.
# VERIFY_CACHE=1 also checks the characteristics cache (see fuzz-lib.sh).
B=${1:-target/release/aky}; G=${2:-1000}; T=${FUZZ_TIMEOUT:-600}
. "$(dirname "$0")/fuzz-lib.sh"
for seed in 201 202 203 204 205 206 207 208 209 210; do
  echo "== random:$seed vs random:$((seed+50)) seed $seed"
  fuzz_run --deck1 random:$seed --deck2 random:$((seed+50)) --games $G --seed $seed
  fuzz_run --deck1 random:$seed --deck2 random:$((seed+50)) --agent1 greedy --agent2 greedy --games $((G/2)) --seed $((seed+1000))
done
fuzz_finish
