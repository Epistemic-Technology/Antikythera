# State copies, token scaling and search cost, 2026-12-24

Three Phase 4 items of the [engineering roadmap](../../engineering-roadmap.md):
state snapshots, mass token creation, and what a search adds to a playout.
Each was measured, changed, and measured again.

All figures are from the `iter` profile (release without LTO, 16 codegen
units), old and new binaries built the same way, on one pinned core
(`taskset -c 14`), best of five unless a table says otherwise, with the
binaries interleaved. They are not comparable with the release-profile
[baseline](2026-12-23-baseline.md). The machine is shared: load average was
1.4 to 4.5 during the runs. CPU: AMD Ryzen 7 7730U; rustc 1.100.0.

## Suite

`CORE=14 ROUNDS=5 scripts/bench-suite.sh` over four builds:

```
# 1: main at 28c8a108a, plus the snapshot counter
# 2: #1 with trigger detection over watching permanents only
# 3: #2 with narrower snapshot tests
# 4: #3 with search playouts borrowing the decision
workload             unit                   #1           #2           #3           #4  vs #1
load                 s                  1.757        1.738        1.763        1.768   1.01  1.00  0.99
mono-red             decisions/s      1275797      1271438      1268466      1277363   1.00  0.99  1.00
layers               decisions/s       635263       646473       642267       640877   1.02  1.01  1.01
triggers             decisions/s       414205       411932       425741       411843   0.99  1.03  0.99
replacement          decisions/s       196111       198128       219294       220425   1.01  1.12  1.12
copy                 decisions/s       484323       494209       495721       496243   1.02  1.02  1.02
standard-jund-uw     decisions/s        61289        61551        67707        68424   1.00  1.10  1.12
standard-naya-jund   decisions/s       207900       209249       230830       231657   1.01  1.11  1.11
random-201           decisions/s       254848       258476       254950       257677   1.01  1.00  1.01
random-204           decisions/s       198668       200568       233553       232560   1.01  1.18  1.17
random-207           decisions/s        61797        63057        62321        61377   1.02  1.01  0.99
mcts                 decisions/s          432          435          432          465   1.01  1.00  1.08
wide-board           s                  0.966        0.017        0.016        0.016   56.82  60.38  60.38
```

Differences under 3% are noise on this machine.

## State snapshots

The engine copies the whole state before an action that
`may_need_mid_decision` flags, and replays the action if a question comes
up. `perf_probe snapshots` counts the copies and how many were used.

One copy costs 3.2 to 6.2 µs, 11 to 35 allocations and 27 to 37 KB
(`perf_probe clone`); the objects are about half of it, last-known
information 2 to 15%, the derived cache and the players about 3% each.

| Games (random agents) | Decisions | Copies before | Copies after | Copies used | Allocations a decision | Bytes a decision |
|---|---|---|---|---|---|---|
| mono-red mirror, 200 | 66,889 | 0 | 0 | 0 | 2.7 | 236 |
| layers mirror, 100 | 31,623 | 0 | 0 | 0 | 6.7 | 2,003 |
| triggers mirror, 50 | 24,871 | 0 | 0 | 0 | 10.3 | 2,061 |
| replacement mirror, 40 | 16,423 | 12,895 | 10,162 | 74 | 17.7 → 15.7 | 23,392 → 18,749 |
| copy mirror, 50 | 22,296 | 811 | 811 | 268 | 5.8 | 2,754 |
| Standard Jund v UW, 20 | 12,300 | 9,041 | 6,556 | 380 | 41.5 → 37.7 | 29,723 → 23,341 |
| Standard Naya v Jund, 40 | 10,454 | 2,419 | 1,511 | 399 | 15.1 → 13.3 | 10,521 → 7,820 |
| random-201 v 251, 60 | 26,619 | 1,520 | 1,520 | 417 | 9.4 | 5,524 |
| random-204 v 254, 60 | 27,097 | 7,120 | 3,604 | 327 | 12.6 → 10.0 | 10,004 → 6,162 |
| random-207 v 257, 30 | 12,274 | 3,078 | 2,686 | 218 | 98.3 → 98.1 | 20,468 → 19,570 |

Before, most unused copies came from tests that read only what the card
pool contains, which is everything once the whole corpus is loaded: any
replacement effect in play then made every action copy. The change makes
those tests ask what is in play.

What still copies without being used, by the first test that fires:

| Test | Where | Copies | Used |
|---|---|---|---|
| A linked exile whose return may ask | Jund v UW | 4,771 | 143 |
| Counter-order test with an asking replacement in play | replacement | 5,886 | 46 |
| A creature may enter attacking (pool-wide, during combat) | replacement, Naya v Jund | 2,454, 493 | 7, 6 |
| A card with a chosen cost exists, and the action is a cast | random-204, 207, Jund v UW | 2,634, 1,194, 1,154 | 36, 0, 0 |
| Two replacements may meet on one event | replacement | 1,104 | 1 |
| A permanent was renamed this game (never cleared) | random-207 | 918 | 9 |
| Coin-flip ignorers (pool-wide) | replacement, Naya v Jund | 256, 149 | 20, 30 |

These were left: each needs its own proof that no question is lost, and a
missed copy takes the first option silently in a release build. The copy
itself was left too. Making it cheaper means sharing parts of the state
between copies, which is the architectural change the review advises
against for now. The remaining copies are still a large share of some
workloads: at 3.5 to 4.5 µs each, roughly 45% of the replacement mirror's
time and 14% of Jund against UW's, so narrowing the tests above is the next
thing to do here.

## Mass token creation

`perf_probe tokens`: one activated ability makes N 1/1 Human tokens beside
B vanilla creatures; with "anthem", a static +1/+1 for Humans is also in
play. Microseconds a token; "before" is one run, "after" the best of three.

| Board | Tokens | B = 0 | B = 4,000 | B = 16,000 | B = 64,000 |
|---|---|---|---|---|---|
| plain, before | 1,000 | 6.3 | 50 | 156 | 586 |
| | 4,000 | 60 | 95 | 196 | 658 |
| | 16,000 | 237 | 282 | 390 | 1,026 |
| plain, after | 1,000 | 0.82 | 1.10 | 2.08 | 8.47 |
| | 4,000 | 0.81 | 0.89 | 1.29 | 3.15 |
| | 16,000 | 1.01 | 1.15 | 1.07 | 1.96 |
| anthem, before | 1,000 | 14.5 | 49 | 162 | 594 |
| | 4,000 | 61 | 97 | 196 | 655 |
| | 16,000 | 249 | 289 | 393 | 1,085 |
| anthem, after | 1,000 | 1.04 | 2.14 | 4.67 | 20.5 |
| | 4,000 | 1.04 | 1.20 | 1.99 | 5.71 |
| | 16,000 | 1.07 | 1.26 | 1.34 | 2.91 |

Before, the time was 9 to 15 ns × N × (N + B): quadratic. Each token's
entering asked every permanent whether it watched for that event; a profile
put 41% of the run in that loop and 11% in the rest of trigger detection.
16,000 tokens beside 64,000 creatures took 16.4 s.

After, it is about 1 µs a token whatever the board holds, plus a cost for
each effect that grows with the board (about 8 ms at 64,000 creatures, 20 ms
with the anthem; not profiled further). That is
linear in N and in B. The same 16,000 beside 64,000 take 0.031 s.

Layer invalidation is not what made this slow, and `layers.rs` was not
touched.

## Search

`perf_probe mcts`: nine positions (three games of mono-red against
mono-green, at three depths), eight searches of 64 simulations at each.

| | Before | After |
|---|---|---|
| Time a simulation | 384 µs | 337 µs |
| Simulations a second | 2,605 | 2,967 |
| Allocations a simulation | 1,898 | 1,276 |
| Of which: copying the engine | 14 to 19, 3.6 µs | same |
| Of which: dealing hidden cards again | 20, 3.3 µs | same |

By position, allocations a simulation went from 497–4,108 to 354–2,782.

The copy and the resampling that start a simulation are 2% of its time and
2% of its allocations, so nothing was done to them. The rest is the playout
by two greedy agents, up to 400 decisions. The search's own addition there
was a copy of every decision, options included; it now borrows it. What
remains is the engine building each decision's options and the greedy
agent scoring them, which belongs to the priority-enumeration item.

All 72 searches choose the same option before and after.

## Equivalence

- Scenario corpus: 34,491 passed, 0 failed, 57 skipped, and every
  scenario's line, decision count included, is identical before and after.
- 975 recorded games (`aky sim --record-dir`: built-in decks, Standard
  decks, and 26 pairs of `random:<seed>` decks, with random, greedy and
  search agents) are byte for byte identical. `aky replay --check` accepts
  three of them.
- A build with debug assertions plays the corpus and the same 975 games
  without a panic. It checks the watching list against a fresh scan on
  every read, and panics on a question met without a snapshot.
