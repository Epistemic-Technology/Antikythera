# Shared by fuzz.sh and fuzz-random.sh: run one simulation and check it.
# Expects B (the binary) and T (the timeout in seconds). Counts failures in
# FAILED; end the script with fuzz_finish.
FAILED=0

# VERIFY_CACHE=1: every game also checks each use of the characteristics
# cache against a fresh layer pass (`aky --verify-cache`); a difference is a
# panic. Slower, so play fewer games.
if [ -n "${VERIFY_CACHE:-}" ] && [ "$VERIFY_CACHE" != 0 ]; then export AKY_VERIFY_CACHE=1; fi

# A run passes only if it exits 0 and prints one well-formed `wins` line
# with "unfinished 0" and "panics 0". Anything else, a timeout or a crash
# with no output included, is a failure. The full output of a failed run is
# kept under $FUZZ_LOGS (default target/fuzz).
fuzz_run() {
  local out status why="" wins
  out=$(timeout "$T" "$B" sim "$@" 2>&1); status=$?
  wins=$(grep -E '^wins: .*unfinished [0-9]+ +panics [0-9]+$' <<<"$out")
  grep -E '^wins|^panic \(' <<<"$out" | head -4
  if [ "$status" = 124 ]; then why="TIMEOUT after ${T}s"
  elif [ -z "$wins" ]; then why="no result (exit $status)"
  elif ! grep -qE 'panics 0$' <<<"$wins"; then why="panics"
  elif ! grep -qE 'unfinished 0 ' <<<"$wins"; then why="unfinished games"
  elif [ "$status" != 0 ]; then why="exit $status"
  fi
  [ -z "$why" ] && return 0
  FAILED=$((FAILED + 1))
  local dir=${FUZZ_LOGS:-target/fuzz}
  mkdir -p "$dir"
  local log; log=$(mktemp "$dir/failure-XXXXXX.log")
  { echo "$why: $B sim $*"; echo "$out"; } > "$log"
  echo "FAIL $why: sim $* (output in $log)"
}

fuzz_finish() {
  if [ "$FAILED" != 0 ]; then echo "$FAILED run(s) failed"; exit 1; fi
  echo "all runs passed"
}
