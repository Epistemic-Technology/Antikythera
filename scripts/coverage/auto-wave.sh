#!/usr/bin/env bash
# Unattended coverage wave, sized from the weekly usage meter.
#
#   auto-wave.sh usage      print the meter (weekly %, five-hour %, reset times)
#   auto-wave.sh plan       print what a run would do now, launch nothing
#   auto-wave.sh run        check the meter and, if there is room, run a wave
#
# To end a running wave early, `touch` the file `stop` in the state
# directory (~/.local/state/coverage-wave/stop): `usage` then reports the
# week as spent, so the lead launches nothing more, lets its running
# agents finish, integrates and reports. `run` starts nothing while the
# file is there; remove it to allow the next wave.
#
# Run by the systemd user timer coverage-wave.timer. It launches nothing
# unless it can read the meter, so every failure ends without spending.
#
# The meter comes from the endpoint behind Claude Code's /usage screen,
# called with the login token in ~/.claude/.credentials.json. The endpoint
# is not documented and may change; when the reply is not what is expected
# the run stops.
#
# Environment:
#   AUTO_WAVE_USAGE_JSON   use this JSON as the meter reply (for testing)
#   AUTO_WAVE_NOW          use this epoch second as the current time (testing)
#   AUTO_WAVE_MIN_HEADROOM least weekly points left to bother (default 3)
#   AUTO_WAVE_MARGIN       weekly points to leave unspent (default 1)
#   AUTO_WAVE_MIN_HOURS    shortest start before the reset (default 5)
#   AUTO_WAVE_MAX_HOURS    longest start before the reset (default 17)
#   AUTO_WAVE_RATE         weekly points a wave spends an hour (default 2)
#   AUTO_WAVE_MODEL        model of the lead session (default opus)

set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TREE="$REPO/.claude/worktrees/auto-wave"
STATE="${XDG_STATE_HOME:-$HOME/.local/state}/coverage-wave"
CREDS="$HOME/.claude/.credentials.json"
USAGE_URL="https://api.anthropic.com/api/oauth/usage"

MIN_HEADROOM="${AUTO_WAVE_MIN_HEADROOM:-3}"
MARGIN="${AUTO_WAVE_MARGIN:-1}"
MIN_HOURS="${AUTO_WAVE_MIN_HOURS:-5}"
MAX_HOURS="${AUTO_WAVE_MAX_HOURS:-17}"
RATE="${AUTO_WAVE_RATE:-2}"
MODEL="${AUTO_WAVE_MODEL:-opus}"

export PATH="$HOME/.local/bin:$HOME/.cargo/bin:$PATH"

say() { printf '%s %s\n' "$(date '+%F %T')" "$*"; }
stop() { say "no wave: $*"; exit 0; }
now() { echo "${AUTO_WAVE_NOW:-$(date +%s)}"; }

# The stored access token lasts a few hours and Claude Code renews it when
# it runs, so when it is about to lapse one small headless call renews it.
fresh_token() {
  local expires
  expires="$(jq -r '.claudeAiOauth.expiresAt // 0' "$CREDS")"
  if (( expires / 1000 < $(date +%s) + 300 )); then
    env -u CLAUDECODE claude -p --model haiku "Reply with the word ok." >/dev/null 2>&1 || true
  fi
  jq -er '.claudeAiOauth.accessToken' "$CREDS"
}

fetch_usage() {
  if [[ -n "${AUTO_WAVE_USAGE_JSON:-}" ]]; then
    printf '%s' "$AUTO_WAVE_USAGE_JSON"
    return
  fi
  local token
  token="$(fresh_token)" || { echo "cannot read the login token" >&2; return 1; }
  curl -sS -m 30 --fail "$USAGE_URL" \
    -H "Authorization: Bearer $token" \
    -H "anthropic-beta: oauth-2025-04-20"
}

# Sets WEEK (percent used), WEEK_RESET (epoch), FIVE (percent used) and
# FIVE_RESET (epoch, 0 when no five-hour window is open).
read_meter() {
  local json fields
  json="$(fetch_usage)" || return 1
  fields="$(jq -er '
    def pct: if type == "number" and . >= 0 and . <= 100 then . else error("bad percentage") end;
    def at: if . == null then 0 else (sub("\\.[0-9]+"; "") | sub("\\+00:00$"; "Z") | fromdateiso8601) end;
    [ ((.seven_day.utilization_precise // .seven_day.utilization) | pct),
      (.seven_day.resets_at | at),
      ((.five_hour.utilization // 0) | pct),
      (.five_hour.resets_at | at) ] | @tsv' <<<"$json")" || {
    echo "the meter reply was not in the expected form:" >&2
    printf '%s\n' "$json" | head -c 600 >&2
    return 1
  }
  read -r WEEK WEEK_RESET FIVE FIVE_RESET <<<"$fields"
  # Limits on one model (a share of the week), for the reader; the wave's
  # agents run on Sonnet and Opus and are sized from the weekly figure.
  SCOPED="$(jq -r '[.limits[]? | select(.kind == "weekly_scoped")
    | "\(.scope.model.display_name // "scoped") \(.percent_precise // .percent)%"] | join(", ")' <<<"$json")"
  (( WEEK_RESET > 0 )) || { echo "the meter gave no weekly reset time" >&2; return 1; }
}

# Sets POINTS (weekly points the wave may spend), OPUS (Opus agents that
# fits), NEED_HOURS (how long before the reset the wave has to start to
# spend them) and DEADLINE (epoch second to be finished by).
#
# The wave is there to use the week up, so it is sized from everything
# left. Cost figures are the readings of 2026-12-08: an Opus wording or
# feature agent (310 to 565k tokens) is about 0.8 points all-in, a Sonnet
# batch of 40 cards about 0.21. One build agent runs at a time on this
# machine (CLAUDE.md: one cargo job at a time; six at once ran it out of
# memory), taking 30 to 60 minutes, with card batches and scenario
# testers beside it, so a wave spends about RATE points an hour (an
# estimate from the 2026-12-17 evening; recalibrate from a wave's
# report). The timer fires every hour on Thursday and the wave
# starts at the first firing close enough to the reset to need the time.
plan() {
  read_meter || return 1
  local t left
  t="$(now)"
  left=$(( WEEK_RESET - t ))
  SKIP=""
  POINTS="$(awk -v w="$WEEK" -v m="$MARGIN" 'BEGIN { printf "%.1f", 100 - w - m }')"
  read -r OPUS NEED_HOURS < <(awk -v p="$POINTS" -v r="$RATE" -v lo="$MIN_HOURS" -v hi="$MAX_HOURS" 'BEGIN {
    o = int((p - 3) / 0.8); if (o < 0) o = 0
    h = int(p / r + 2.999); if (h < lo) h = lo; if (h > hi) h = hi
    print o, h }')
  if (( left <= 3600 )); then
    SKIP="the weekly reset is under an hour away"
  elif (( left > NEED_HOURS * 3600 )); then
    SKIP="the weekly reset is $(( left / 3600 )) hours away; $POINTS points need a start $NEED_HOURS hours before it"
  elif awk -v p="$POINTS" -v n="$MIN_HEADROOM" 'BEGIN { exit !(p < n) }'; then
    SKIP="$WEEK% of the week is used; under $MIN_HEADROOM points are left after the margin"
  fi
  DEADLINE=$(( WEEK_RESET - 900 ))
}

show_meter() {
  if [[ -e "$STATE/stop" ]]; then
    echo "week: 100% used (a stop was requested: start nothing new, let running agents finish, then integrate and report)"
    return
  fi
  read_meter || exit 1
  printf 'week: %s%% used, resets %s\n' "$WEEK" "$(date -d "@$WEEK_RESET" '+%a %F %H:%M %Z')"
  if (( FIVE_RESET > 0 )); then
    printf 'five hours: %s%% used, resets %s\n' "$FIVE" "$(date -d "@$FIVE_RESET" '+%a %F %H:%M %Z')"
  else
    printf 'five hours: %s%% used\n' "$FIVE"
  fi
  [[ -z "$SCOPED" ]] || printf 'model limits: %s\n' "$SCOPED"
}

show_plan() {
  plan || exit 1
  show_meter
  if [[ -n "$SKIP" ]]; then
    echo "no wave: $SKIP"
  else
    printf 'wave: %s points to spend, about %s Opus agents, finished by %s\n' \
      "$POINTS" "$OPUS" "$(date -d "@$DEADLINE" '+%H:%M %Z')"
  fi
}

# The wave runs in its own worktree on a dated branch cut from main's HEAD,
# so uncommitted work in the main checkout is neither used nor touched.
prepare_tree() {
  local branch="$1"
  if [[ -d "$TREE" ]]; then
    # The data links made for the last wave (below) aren't work: a
    # branch's .gitignore from before 2026-12-18 matched those paths only
    # as directories, so the links showed as untracked files.
    [[ -z "$(git -C "$TREE" status --porcelain |
      grep -vxE '\?\? data/(games|mtgjson|scryfall|xmage)/?')" ]] ||
      { echo "the wave worktree has uncommitted changes: $TREE" >&2; return 1; }
    git -C "$TREE" checkout -q -B "$branch" main
  else
    git -C "$REPO" worktree add -q -B "$branch" "$TREE" main
  fi
  local d
  for d in scryfall mtgjson xmage; do
    [[ -e "$TREE/data/$d" || ! -e "$REPO/data/$d" ]] || ln -s "$REPO/data/$d" "$TREE/data/$d"
  done
}

run() {
  mkdir -p "$STATE"
  exec 9>"$STATE/lock"
  flock -n 9 || stop "another run holds the lock"

  [[ ! -e "$STATE/stop" ]] || stop "a stop was requested ($STATE/stop)"
  plan || { say "no wave: the meter could not be read"; exit 1; }
  say "week $WEEK% used, five hours $FIVE% used, reset $(date -d "@$WEEK_RESET" '+%a %H:%M %Z')"
  [[ -z "$SKIP" ]] || stop "$SKIP"

  # A lead already open (an interactive wave, say) would share the meter
  # and the machine.
  if pgrep -u "$USER" -x 'cargo|rustc' >/dev/null; then
    stop "a build is already running on this machine"
  fi
  local free_gb
  free_gb="$(df --output=avail -BG "$REPO" | tail -1 | tr -dc 0-9)"
  (( free_gb >= 60 )) || stop "only $free_gb GB of disk free"

  local day branch report prompt seconds
  day="$(date +%F)"
  branch="wave-auto-$day"
  # The timer fires every hour; one wave a day, and its branch is kept.
  ! git -C "$REPO" rev-parse -q --verify "refs/heads/$branch" >/dev/null ||
    stop "today's wave has already run (branch $branch)"
  report="$STATE/$day-report.md"
  prepare_tree "$branch" || { say "no wave: the worktree could not be prepared"; exit 1; }

  prompt="$(sed \
    -e "s|@OPUS@|$OPUS|g" -e "s|@POINTS@|$POINTS|g" \
    -e "s|@WEEK@|$WEEK|g" -e "s|@BRANCH@|$branch|g" -e "s|@REPORT@|$report|g" \
    -e "s|@DEADLINE@|$(date -d "@$DEADLINE" '+%H:%M %Z')|g" \
    -e "s|@METER@|$REPO/scripts/coverage/auto-wave.sh usage|g" \
    -e "s|@REPO@|$REPO|g" \
    "$REPO/scripts/coverage/auto-wave-prompt.md")"

  seconds=$(( DEADLINE - $(now) ))
  say "wave: about $OPUS Opus agents, $POINTS points, branch $branch, $(( seconds / 60 )) minutes"
  cd "$TREE"
  local status=0
  timeout --signal=INT --kill-after=120 "$seconds" \
    env -u CLAUDECODE claude -p --model "$MODEL" --permission-mode auto "$prompt" \
    >"$STATE/$day-lead.log" 2>&1 || status=$?
  say "lead ended with status $status; report $report; log $STATE/$day-lead.log"
  read_meter && say "week $WEEK% used at the end"
  exit 0
}

case "${1:-}" in
  usage) show_meter ;;
  plan) show_plan ;;
  run) run ;;
  *) echo "usage: auto-wave.sh usage|plan|run" >&2; exit 2 ;;
esac
