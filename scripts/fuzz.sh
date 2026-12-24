#!/bin/bash
# Fuzz the engine with random and greedy agents over the built-in stress
# decks. usage: scripts/fuzz.sh [binary]   (default target/release/aky)
# Prints the wins/panics line of each matchup and exits 1 if any run panics,
# leaves a game unfinished, gives no result, or takes over FUZZ_TIMEOUT
# seconds (default 600) (design.md §6.3, gate 4).
# VERIFY_CACHE=1 also checks the characteristics cache (see fuzz-lib.sh).
B=${1:-target/release/aky}; T=${FUZZ_TIMEOUT:-600}
. "$(dirname "$0")/fuzz-lib.sh"
for args in "--deck1 copy --deck2 copy --games 3000 --seed 101" \
            "--deck1 copy --deck2 mono-red --games 3000 --seed 102" \
            "--deck1 copy --deck2 activated --games 3000 --seed 103" \
            "--deck1 copy --deck2 triggers --games 2000 --seed 104" \
            "--deck1 copy --deck2 copy --agent1 greedy --agent2 greedy --games 2000 --seed 105" \
            "--deck1 copy --deck2 copy --agent1 greedy --agent2 random --games 2000 --seed 106" \
            "--deck1 mono-white --deck2 copy --agent1 greedy --agent2 greedy --games 2000 --seed 107" \
            "--deck1 replacement --deck2 copy --games 3000 --seed 108" \
            "--deck1 replacement --deck2 copy --agent1 greedy --agent2 greedy --games 2000 --seed 109" \
            "--deck1 slice6 --deck2 slice6 --games 3000 --seed 110" \
            "--deck1 slice6 --deck2 mono-red --games 3000 --seed 111" \
            "--deck1 slice6 --deck2 copy --games 2000 --seed 112" \
            "--deck1 slice6 --deck2 replacement --games 2000 --seed 113" \
            "--deck1 slice6 --deck2 slice6 --agent1 greedy --agent2 greedy --games 2000 --seed 114" \
            "--deck1 slice6 --deck2 activated --agent1 greedy --agent2 random --games 2000 --seed 115"; do
  echo "== $args"
  fuzz_run $args
done
fuzz_finish
