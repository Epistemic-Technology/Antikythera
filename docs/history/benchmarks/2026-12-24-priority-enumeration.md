# Priority enumeration profile, 2026-12-24

Where the time goes when a player gets priority, what was fixed, and what is
left, for the last item of roadmap Phase 4. "Listing" below means one call
of `priority_options`.

In short:

- Listing took 4 to 38% of play before and takes 4 to 34% now. Five fixes
  cut instructions per game by 17% on the mono-red mirror, 5 to 14% on the
  stress decks, 2 to 8% on the Standard and random decks and 7% under MCTS
  (release build), with the same games played.
- The 1 to 4% mono-red slowdown reported after the timing and permission
  predicates were unified is real as work done (1.5% more instructions,
  2.0% with the commits after it) but hardly shows in wall time. It was one
  lookup made at every listing, and the first fix removes it.
- The largest costs left were not in listing: choosing a card name (about 69%
  of one random deck's play, fixed since: item 1 of the list at the end),
  and the state copies made for snapshots.

## Method

- Builds: the `iter` profile with debug info (`CARGO_PROFILE_ITER_DEBUG=1`)
  for profiles and per-commit counts; `--release` for the suite figures.
- Workloads: the games of `scripts/bench-suite.sh` as `aky sim` runs with
  seed 11, one thread, pinned with `taskset`, plus `fast` (mono-red against
  mono-green, random agents). The stress, Standard and random decks play
  with greedy agents, `mcts` with two MCTS agents.
- Call graphs: `perf record --call-graph fp` on a build with
  `-C force-frame-pointers=yes`, inlined frames restored with
  `addr2line -i`, samples under card loading left out. DWARF unwinding
  completed only about a tenth of the stacks on this binary.
- Instruction counts: `perf stat -e instructions:u` for N+1 games less the
  same for one game, which removes the 1.7 s of card loading. The counts
  repeat to within 0.02%, so they show changes that timing on this shared
  machine can't.
- Counts of listings and allocations: a counting global allocator and
  counters around the listing call, in a patch that was not committed.
- "Before" is `b056d7441`; "after" is that commit with the five fixes.

The Standard workloads read `decks/std-*.txt`, which are local files that
git ignores: a fresh checkout or worktree has to be given them before the
suite's `standard-*` rows run.

## How often, and how much is repeated

Per game; where two figures are given they are before → after.

| Workload | Decisions | Listings | Pass alone | Options per listing | Same as the last | Same, more than Pass | Allocations per listing | Listings that allocate nothing | Allocations per game |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| fast | 501 | 467 | 89% | 1.22 | 81% | 0.5% | 0.02 | 98% | 856 |
| mono-red | 526 | 490 | 89% | 1.22 | 81% | 0.5% | 0.03 | 98% | 676 |
| layers | 311 | 295 | 93% | 1.15 | 89% | 0.0% | 0.01 | 99% | 1,862 |
| triggers | 461 | 420 | 93% | 1.21 | 88% | 0.0% | 0.02 | 99% | 4,319 |
| replacement | 407 | 386 | 93% | 1.11 | 89% | 0.4% | 0.01 | 99% | 7,691 |
| copy | 421 | 394 | 86% | 1.21 | 89% | 7.5% | 0.01 | 99% | 2,290 |
| jund-uw | 624 | 569 | 35% | 4.13 | 77% | 44.7% | 6.40 → 3.12 | 37% → 64% | 27,531 → 25,641 |
| naya-jund | 279 | 250 | 57% | 2.23 | 83% | 29.5% | 2.32 → 1.19 | 59% → 80% | 4,519 → 4,238 |
| random-201 | 449 | 413 | 65% | 1.90 | 80% | 20.1% | 1.44 → 0.46 | 67% → 87% | 4,266 → 3,860 |
| random-204 | 462 | 425 | 59% | 1.90 | 81% | 26.6% | 1.79 → 0.67 | 62% → 83% | 5,975 → 5,495 |
| random-207 | 412 | 381 | 80% | 1.39 | 84% | 9.2% | 0.55 → 0.17 | 83% → 95% | 38,197 → 38,048 |
| mcts | 447 | 653,808 | 91% | 1.16 | 86% | 0.8% | 0.01 | 99% | 6,387,697 |

- There is a little under one listing per decision. Under MCTS the rollouts
  make 1,460 listings for each decision of the real game.
- "Same as the last" compares a listing with the last one made for the same
  player. Four in five are the same, but on the simple decks nearly all of
  those are Pass alone, which already costs little. A repeat with something
  to do is common only on the Standard and random decks (9 to 45% of
  listings).
- Listing was never the main allocator: 13 to 14% of a game's allocations on
  jund-uw, naya-jund, random-201 and random-204 before, 5 to 7% after, and
  2% or less elsewhere.

## Profile before the fixes

Share of play (card loading excluded), in percent. "Priority enumeration" is
everything under `priority_options`; the other rows count only time outside
it. Memory copies are counted with allocation, so a state copy's `memmove`
is in that row and the rest of the copy under cloning.

| | fast | mono-red | layers | triggers | replacement | copy | jund-uw | naya-jund | random-201 | random-204 | random-207 | mcts |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| priority enumeration | 30.5 | 30.5 | 19.9 | 12.9 | 10.4 | 27.8 | 37.6 | 24.7 | 30.1 | 31.3 | 4.5 | 14.4 |
| allocation and memory copies | 12.3 | 10.4 | 17.1 | 14.2 | 40.6 | 18.3 | 20.2 | 26.8 | 16.2 | 22.4 | 23.1 | 19.8 |
| turn structure / untap / zones | 26.9 | 29.9 | 17.3 | 16.3 | 12.1 | 16.1 | 7.3 | 12.2 | 12.3 | 12.2 | 4.2 | 19.0 |
| characteristics/layers | 8.3 | 5.9 | 24.5 | 18.4 | 2.4 | 14.5 | 4.5 | 9.0 | 12.0 | 7.6 | 2.5 | 16.7 |
| resolution/effects | 1.0 | 1.2 | 0.3 | 1.7 | 0.6 | 1.4 | 11.4 | 1.9 | 2.0 | 1.5 | 57.7 | 0.9 |
| cloning (state/engine copies) | 0.4 | 0.4 | 0.1 | 0.1 | 23.6 | 2.9 | 7.7 | 9.1 | 3.4 | 8.8 | 2.3 | 1.6 |
| agent (choice, rollouts) | 2.0 | 2.5 | 3.8 | 14.4 | 1.6 | 3.8 | 1.6 | 2.6 | 3.5 | 2.7 | 1.1 | 10.6 |
| combat | 5.7 | 5.2 | 3.7 | 5.7 | 0.9 | 2.2 | 0.5 | 0.9 | 2.3 | 1.3 | 0.4 | 7.9 |
| triggers | 0.7 | 0.7 | 0.5 | 8.6 | 2.1 | 3.8 | 1.9 | 4.2 | 8.2 | 3.8 | 1.6 | 0.5 |
| state-based actions | 3.6 | 3.8 | 2.9 | 2.5 | 0.9 | 2.0 | 1.3 | 1.8 | 2.8 | 1.8 | 0.6 | 2.5 |
| events/replacement pipeline | 3.8 | 3.7 | 2.3 | 2.4 | 2.7 | 1.9 | 0.7 | 2.3 | 1.8 | 1.4 | 0.4 | 3.0 |
| target availability | 0.3 | 0.5 | 4.6 | 0.8 | 0.6 | 3.0 | 3.9 | 1.8 | 2.9 | 2.5 | 0.5 | 0.5 |
| payability / mana sources | 2.4 | 2.8 | 1.2 | 0.7 | 0.6 | 0.8 | 0.4 | 1.0 | 0.8 | 1.1 | 0.2 | 1.7 |
| sim harness / records | 1.0 | 1.3 | 0.9 | 0.6 | 0.6 | 0.6 | 0.3 | 0.7 | 0.7 | 0.6 | 0.6 | 0.4 |
| cost computation | 0.9 | 1.0 | 0.8 | 0.5 | 0.4 | 0.7 | 0.5 | 0.8 | 0.8 | 0.7 | 0.2 | 0.8 |
| permission/timing checks | 0.1 | 0.1 | 0.1 | 0.0 | 0.0 | 0.0 | 0.1 | 0.1 | 0.1 | 0.2 | 0.1 | 0.0 |
| the listing loop itself | 0.0 | 0.1 | 0.0 | 0.1 | 0.0 | 0.1 | 0.0 | 0.1 | 0.1 | 0.1 | 0.0 | 0.0 |

Inside priority enumeration, as a share of its own time:

| | fast | mono-red | layers | triggers | replacement | copy | jund-uw | naya-jund | random-201 | random-204 | random-207 | mcts |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| payability / mana sources | 54.3 | 50.2 | 56.1 | 52.5 | 59.8 | 61.3 | 27.7 | 34.1 | 45.0 | 41.0 | 48.2 | 49.8 |
| the listing loop itself | 19.9 | 22.2 | 20.8 | 21.7 | 18.9 | 15.1 | 10.2 | 23.8 | 21.1 | 16.7 | 20.1 | 21.3 |
| permission/timing checks | 10.4 | 11.2 | 10.4 | 11.6 | 6.9 | 6.7 | 27.8 | 9.4 | 5.6 | 11.9 | 7.8 | 12.2 |
| characteristics/layers | 3.5 | 3.4 | 3.8 | 4.2 | 5.3 | 4.6 | 10.5 | 8.8 | 9.5 | 10.3 | 9.2 | 3.3 |
| target availability | 3.2 | 3.8 | 1.6 | 1.4 | 2.2 | 4.9 | 12.2 | 11.0 | 7.8 | 8.8 | 5.0 | 3.5 |
| allocation and memory copies | 5.5 | 5.9 | 4.2 | 4.7 | 2.5 | 3.7 | 6.8 | 7.8 | 4.9 | 5.8 | 4.7 | 6.6 |
| cost computation | 2.9 | 2.8 | 2.9 | 3.4 | 4.0 | 3.5 | 4.5 | 4.7 | 5.3 | 5.0 | 4.8 | 2.7 |

Inclusive share of play by function (a function's own time and everything
it calls, so rows overlap):

| | fast | mono-red | layers | triggers | replacement | copy | jund-uw | naya-jund | random-201 | random-204 | random-207 | mcts |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `priority_options` | 30.5 | 30.5 | 19.9 | 13.0 | 10.4 | 27.8 | 37.6 | 24.7 | 30.1 | 31.3 | 4.5 | 14.4 |
| `activation_options` | 0.0 | 0.2 | 0.0 | 0.0 | 0.0 | 0.3 | 17.8 | 11.8 | 12.6 | 12.2 | 1.5 | 0.0 |
| `castable` | 15.6 | 14.0 | 10.0 | 5.9 | 6.1 | 18.5 | 12.0 | 7.0 | 10.3 | 10.5 | 1.6 | 6.2 |
| `payable` | 13.2 | 11.6 | 8.7 | 5.1 | 5.0 | 14.3 | 14.0 | 8.4 | 13.0 | 13.1 | 1.9 | 5.5 |
| `plain_payment_plan` | 12.8 | 11.5 | 8.5 | 4.8 | 4.6 | 13.2 | 5.3 | 3.8 | 8.6 | 6.9 | 1.2 | 5.6 |
| `mana_sources_ref` | 5.0 | 5.8 | 3.2 | 2.3 | 1.1 | 2.5 | 3.0 | 1.9 | 2.1 | 2.4 | 0.4 | 3.2 |
| `retain_permitted` | 1.9 | 2.2 | 1.3 | 0.8 | 0.5 | 1.2 | 1.9 | 0.6 | 0.6 | 1.3 | 0.0 | 1.2 |
| `ability_plan` | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 8.1 | 4.3 | 3.2 | 5.6 | 0.5 | 0.0 |
| `ability_mana` | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 7.0 | 2.4 | 2.5 | 3.3 | 0.3 | 0.0 |
| `mana_abilities_barred` | 0.0 | 0.2 | 0.0 | 0.0 | 0.0 | 0.0 | 5.0 | 0.0 | 0.0 | 0.6 | 0.0 | 0.0 |
| `activation_permitted` | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 6.5 | 3.2 | 0.4 | 2.7 | 0.0 | 0.0 |
| `condition_now` | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 3.9 | 2.6 | 0.0 | 1.9 | 0.0 | 0.0 |
| `targets_available` | 1.0 | 1.2 | 0.2 | 0.0 | 0.2 | 1.7 | 1.8 | 0.8 | 2.0 | 2.0 | 0.2 | 0.5 |
| `characteristics` | 4.6 | 3.7 | 13.5 | 12.8 | 1.6 | 13.6 | 5.9 | 8.8 | 12.7 | 8.5 | 2.4 | 9.7 |
| `layers::compute_battlefield` | 5.4 | 1.1 | 32.9 | 6.5 | 1.6 | 14.1 | 4.6 | 8.5 | 10.0 | 7.7 | 2.4 | 4.2 |
| `sba_loop` | 10.4 | 7.1 | 28.0 | 7.5 | 2.1 | 10.8 | 3.0 | 4.9 | 6.1 | 5.2 | 1.6 | 7.7 |
| `detect_triggers` | 0.0 | 0.0 | 0.0 | 11.8 | 2.6 | 7.9 | 4.8 | 8.9 | 17.6 | 6.9 | 3.3 | 0.0 |
| `Engine::snapshot` | 0.0 | 0.0 | 0.0 | 0.0 | 52.5 | 6.0 | 18.8 | 20.5 | 6.6 | 19.6 | 5.2 | 0.0 |
| `GameState::clone` | 0.0 | 0.0 | 0.0 | 0.0 | 46.8 | 5.4 | 16.6 | 18.2 | 5.8 | 17.4 | 4.7 | 2.4 |
| `resolve_top` | 3.5 | 3.5 | 1.1 | 7.6 | 2.5 | 6.9 | 16.1 | 9.5 | 11.0 | 5.8 | 72.4 | 2.6 |
| `choose_kind` | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 11.7 | 0.0 | 0.0 | 0.0 | 69.7 | 0.0 |

What this shows:

- On the simple decks half of listing was asking whether a cost could be
  paid, and nearly all of that was `plain_payment_plan`, called for every
  spell in hand at every listing whether or not the player had the mana.
- On the Standard and random decks `activation_options` is about half of
  listing. Payability there goes through the ability planner
  (`ability_plan`, `ability_mana`), and permission checks are a quarter of
  listing in jund-uw, whose boards hold cards with player-wide rules, so
  the scans for bans on activating run for every ability and mana source.
- Outside listing: state copies for snapshots are half of the replacement
  deck's play and a fifth of the Standard decks'; layers and state-based
  actions dominate the layers deck; `choose_kind` is 70% of random-207.

## The slowdown from unifying the predicates

Instructions for 1,500 mono-red mirror games, iter profile:

| Build | Instructions | | Games/s, best of 5 |
|---|---:|---:|---:|
| before the unification (`dc7e35b76`) | 4,870 M | | 2,426 |
| after it (`7081d1e3f`) | 4,943 M | +1.5% | 2,418 |
| `b056d7441` | 4,970 M | +2.1% | 2,388 |
| with the first fix | 4,893 M | +0.5% | 2,450 |

The unification itself cost 1.5% in instructions and 0.3% in time, which is
inside the noise of a timing run: a 1 to 4% reading is what that noise looks
like around a small real cost. The instruction profiles of the two builds
differ in one place: after the unification `prohibitions` is a function of
its own, which `retain_permitted` runs at every listing to gather ten facts
about what the player may not cast or play, and the listing's own code got
only slightly cheaper in exchange. Nine listings in ten on this deck hold
nothing it could forbid.

## Fixes

Each is one commit. Change in instructions per game against `b056d7441`, in
percent; the first five columns are the iter build, commit by commit.

1. Skip the prohibition lookup when nothing is listed.
2. Refuse a cost larger than the pool and sources before planning it.
3. List sources only for the colours a cost has.
4. Look for mana sources at the first cost that needs them.
5. Keep an ability's sacrifice and discard choices inline.

| Workload | 1 | 2 | 3 | 4 | 5 | All, iter | All, release |
|---|---:|---:|---:|---:|---:|---:|---:|
| fast | -1.3 | -11.8 | -3.9 | -2.6 | -0.0 | -19.7 | -17.7 |
| mono-red | -1.6 | -9.7 | -4.2 | -3.5 | -0.0 | -18.9 | -17.1 |
| layers | -0.8 | -5.5 | -3.2 | -1.3 | -0.0 | -10.8 | -9.7 |
| triggers | -0.4 | -1.7 | -2.2 | -1.1 | -0.0 | -5.4 | -5.3 |
| replacement | -0.3 | -3.2 | +6.7 | -0.9 | +0.7 | +3.0 | -5.2 |
| copy | -0.6 | -8.3 | -6.5 | +0.1 | +0.0 | -15.2 | -14.1 |
| jund-uw | -0.3 | -1.1 | +0.8 | +0.0 | -0.2 | -0.8 | -3.2 |
| naya-jund | -0.2 | -2.3 | +2.5 | -0.0 | -0.3 | -0.3 | -3.3 |
| random-201 | -0.2 | -5.4 | -2.6 | +0.4 | -0.2 | -8.2 | -7.6 |
| random-204 | -0.4 | -4.0 | +0.2 | +0.1 | -0.3 | -4.5 | -6.3 |
| random-207 | -0.1 | -1.3 | +0.5 | -0.1 | -0.1 | -0.9 | -1.6 |
| mcts | -0.7 | -3.7 | -1.7 | -1.7 | -0.0 | -7.8 | -7.3 |

The rises at commit 3 are the iter build, not the change. In the
replacement workload the extra instructions are all in `memmove` under
`GameState::clone`: with 16 codegen units the copy was compiled differently
once the neighbouring code moved. The release build, one unit with LTO,
shows a fall on every workload. Treat an iter figure for a workload that
copies the state heavily as good to a few percent only.

A sixth change was measured and left out: hoisting the "can any activation
be forbidden" test out of the loop over mana sources changed instructions
by +0.1 to +0.2%. Decks with no such card already leave on a count, and the
deck with one still scans.

### Suite, before and after

`scripts/bench-suite.sh`, release builds of `b056d7441` and of the five
fixes, `CORE=14 ROUNDS=5`:

```
workload             unit                   #1           #2  vs #1
load                 s                  1.665        1.654   1.01
mono-red             decisions/s      1346580      1567914   1.16
layers               decisions/s       707464       765637   1.08
triggers             decisions/s       485523       519098   1.07
replacement          decisions/s       187162       192880   1.03
copy                 decisions/s       547690       598885   1.09
standard-jund-uw     decisions/s        64562        65986   1.02
standard-naya-jund   decisions/s       220467       225054   1.02
random-201           decisions/s       284110       299824   1.06
random-204           decisions/s       214461       225015   1.05
random-207           decisions/s        63873        65313   1.02
mcts                 decisions/s          499          544   1.09
wide-board           s                  0.521        0.521   1.00
# CPU: AMD Ryzen 7 7730U with Radeon Graphics
```

`scripts/bench.sh`, release, best of 5: mono-red mirror 2,590 → 2,986
games/s (+15%), mono-red against mono-green 2,334 → 2,722 (+17%).

The same suite on the iter builds gave mono-red 1.18, layers 1.09, triggers
1.02, replacement 0.90, copy 1.09, jund-uw 0.98, naya-jund 0.98, random-201
1.05, random-204 0.99, random-207 1.02, mcts 1.11: the workloads that copy
the state most are the ones the iter build's layout moved.

### Profile after

Share of play under `priority_options`, in percent:

| | fast | mono-red | layers | triggers | replacement | copy | jund-uw | naya-jund | random-201 | random-204 | random-207 | mcts |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| before | 30.5 | 30.5 | 19.9 | 13.0 | 10.4 | 27.8 | 37.6 | 24.7 | 30.1 | 31.3 | 4.5 | 14.4 |
| after | 21.7 | 21.8 | 13.4 | 9.2 | 6.1 | 20.8 | 33.9 | 20.9 | 26.8 | 26.3 | 3.7 | 9.2 |

Inside priority enumeration, as a share of its own time:

| | fast | mono-red | layers | triggers | replacement | copy | jund-uw | naya-jund | random-201 | random-204 | random-207 | mcts |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| payability / mana sources | 37.0 | 37.5 | 40.6 | 41.3 | 48.8 | 47.9 | 25.4 | 27.0 | 37.0 | 35.5 | 41.8 | 37.6 |
| the listing loop itself | 33.8 | 34.2 | 32.6 | 30.4 | 27.9 | 21.1 | 10.2 | 29.6 | 25.6 | 19.7 | 27.4 | 33.4 |
| permission/timing checks | 7.3 | 7.5 | 7.8 | 7.2 | 4.8 | 5.2 | 29.4 | 9.8 | 5.8 | 11.4 | 5.3 | 7.1 |
| characteristics/layers | 5.2 | 4.4 | 6.2 | 8.9 | 6.0 | 6.7 | 11.3 | 9.3 | 10.2 | 10.7 | 8.2 | 4.8 |
| target availability | 5.5 | 5.2 | 2.8 | 2.3 | 2.6 | 6.9 | 12.8 | 12.6 | 9.1 | 10.0 | 5.6 | 5.9 |
| allocation and memory copies | 6.6 | 6.1 | 4.4 | 5.2 | 3.9 | 6.2 | 6.2 | 7.2 | 5.8 | 6.3 | 4.4 | 6.3 |
| cost computation | 4.3 | 4.7 | 5.4 | 4.7 | 5.8 | 5.5 | 4.4 | 4.2 | 6.0 | 6.0 | 6.3 | 4.4 |
| turn structure / untap / zones | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 |

Inclusive share of play by function. Play as a whole is shorter now, so a
function that did not change has a larger share than before:

| | fast | mono-red | layers | triggers | replacement | copy | jund-uw | naya-jund | random-201 | random-204 | random-207 | mcts |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `priority_options` | 21.7 | 21.8 | 13.4 | 9.2 | 6.1 | 20.8 | 33.9 | 20.9 | 26.8 | 26.3 | 3.7 | 9.2 |
| `activation_options` | 0.0 | 0.3 | 0.0 | 0.0 | 0.0 | 0.3 | 16.4 | 11.3 | 12.2 | 10.9 | 1.4 | 0.0 |
| `castable` | 8.5 | 8.6 | 5.5 | 3.7 | 2.9 | 11.9 | 10.6 | 4.9 | 7.8 | 8.3 | 1.2 | 3.6 |
| `payable` | 5.3 | 5.6 | 3.8 | 2.8 | 1.8 | 7.4 | 11.9 | 5.4 | 8.8 | 9.6 | 1.2 | 2.6 |
| `plain_payment_plan` | 5.1 | 5.5 | 3.6 | 2.6 | 1.6 | 6.5 | 3.4 | 1.3 | 4.2 | 3.3 | 0.5 | 2.6 |
| `mana_sources_ref` | 3.2 | 3.0 | 1.7 | 1.1 | 0.8 | 2.3 | 2.9 | 1.5 | 2.1 | 2.0 | 0.4 | 1.4 |
| `retain_permitted` | 0.5 | 0.6 | 0.0 | 0.0 | 0.0 | 0.3 | 1.5 | 0.4 | 0.3 | 0.8 | 0.0 | 0.0 |
| `ability_plan` | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 8.0 | 3.9 | 3.6 | 5.6 | 0.6 | 0.0 |
| `ability_mana` | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 6.9 | 2.1 | 2.8 | 3.3 | 0.4 | 0.0 |
| `mana_abilities_barred` | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 5.1 | 0.0 | 0.0 | 0.6 | 0.0 | 0.0 |
| `activation_permitted` | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 6.3 | 3.2 | 0.5 | 2.4 | 0.0 | 0.0 |
| `condition_now` | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 3.9 | 2.6 | 0.0 | 1.6 | 0.0 | 0.0 |
| `targets_available` | 1.1 | 1.1 | 0.3 | 0.0 | 0.1 | 1.8 | 1.7 | 0.9 | 2.0 | 2.0 | 0.2 | 0.5 |
| `characteristics` | 5.7 | 4.0 | 14.8 | 13.2 | 1.5 | 14.9 | 5.6 | 8.5 | 12.9 | 7.9 | 2.3 | 10.2 |
| `layers::compute_battlefield` | 6.4 | 1.3 | 35.3 | 6.4 | 1.2 | 15.4 | 4.2 | 8.2 | 10.0 | 7.2 | 2.4 | 4.6 |
| `sba_loop` | 11.9 | 8.3 | 30.0 | 7.6 | 1.4 | 11.9 | 2.9 | 4.5 | 5.7 | 5.3 | 1.6 | 8.3 |
| `detect_triggers` | 0.0 | 0.0 | 0.0 | 13.0 | 2.1 | 8.4 | 4.6 | 8.7 | 17.1 | 6.8 | 3.2 | 0.0 |
| `Engine::snapshot` | 0.0 | 0.0 | 0.0 | 0.0 | 62.7 | 8.7 | 25.1 | 26.7 | 8.9 | 25.8 | 6.9 | 0.0 |
| `GameState::clone` | 0.0 | 0.0 | 0.0 | 0.0 | 57.8 | 7.8 | 23.3 | 24.9 | 7.9 | 23.2 | 6.3 | 2.5 |
| `resolve_top` | 3.5 | 4.1 | 1.0 | 8.3 | 2.1 | 7.3 | 15.3 | 9.8 | 11.4 | 5.5 | 71.4 | 2.7 |
| `choose_kind` | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 11.2 | 0.0 | 0.0 | 0.0 | 68.5 | 0.0 |

## What is left, in order

1. **Choosing a card name** (`choose_kind`, the `CardName` branch in
   `engine/casting.rs`). Done on 2026-12-25. It was 69% of random-207's
   play and 11% of jund-uw's: each such choice hashed the name of every
   card in the pool into a set and sorted the result. The pool now keeps
   its nameable cards in name order (`CardPool::nameable`), and a choice
   filters that list and puts the names the chooser knows first. The
   options' labels are built only when the question is put to the player,
   not when the action is replayed with the answer. Instructions for 60
   more games, iter build: random-207 2,706 M to 1,067 M (-61%), jund-uw
   4,506 M to 4,152 M (-8%). The order of the options is part of a game
   record: 840 seeded games came out byte for byte the same. See the
   [performance log](../performance-log.md).
2. **State copies for snapshots** (`Engine::snapshot`, `GameState::clone`).
   63% of the replacement deck's play, 25 to 27% of jund-uw, naya-jund and
   random-204, 7 to 9% of copy, random-201 and random-207. Being worked on
   separately; ranked here for its size only.
3. **Ability mana worked out again for each cost** (`ability_plan` and
   `ability_mana` under `payable`). 8% of jund-uw, 5.6% of random-204, 3.6
   to 3.9% of naya-jund and random-201. Every cost the plain sources can't
   pay asks the planner, which finds the player's mana abilities afresh.
   Find them once per listing, on first use as the plain sources now are,
   and hand them to each call. Two to three days, mostly passing the value
   through `payable` and its callers. Expected 3 to 6% on decks with mana
   abilities. Risk low if it stays inside one listing, where the state
   can't change; the permanents a cost taps are excluded per call and must
   stay so.
4. **Permission checks per activated ability** (`activation_permitted`,
   `activation_allowed`, `condition_now`, and the name-ban and silence
   scans under `mana_abilities_barred`). 6.3% and 5.1% of jund-uw, 2 to 3%
   of naya-jund and random-204. Gather the activation bans once per
   listing, as `prohibitions` does for casting, and test an ability's
   cheap conditions before `condition_now`. One to two days. Expected 3 to
   5% on boards with such cards, nothing elsewhere. Risk medium: this is
   the code that decides legality, so the legality harness and the corpus
   are the check. Hoisting only the yes-or-no test gained nothing (above).
5. **Building a payment plan to answer yes or no** (`castable` →
   `payable` → `plain_payment_plan`). The planner is still 5 to 6.5% of
   play on the simple decks and copy, 1 to 4% on the others. A cost with no hybrid, Phyrexian or
   snow part could be decided by counting sources by colour. Two days.
   Expected 2 to 4%. Risk medium: it must agree with the planner exactly,
   which a debug assertion comparing the two on every call would show.
6. **Reusing a listing from one decision to the next.** 77 to 89% of
   listings repeat the last one, so the ceiling is high: about a quarter of
   jund-uw's play, a sixth of mono-red's (less in practice, since the
   repeats of Pass alone are the cheap listings). But a listing reads most of the
   state, there is no single counter that says none of it changed, and a
   stale listing offers an illegal action. Not before items 3 to 5, and
   then only with a state-wide change counter, a debug assertion comparing
   cached and fresh lists on every use, and the legality harness. A week or
   more; risk high.
7. **Small ones inside listing.** `mana_sources_ref` rebuilt after each
   change to the board (up to 3%); target availability (up to 2%); the loop
   over hand and battlefield itself, now a third of listing on the simple
   decks. No single change here is worth more than a point or two.

Outside listing and already owned elsewhere: characteristics and layers (13 to
15% of layers, copy and triggers, 10% under MCTS), `sba_loop` (30% of layers),
`detect_triggers` (17% of random-201), and allocation under MCTS (21%).

## Same behaviour

Compared between `b056d7441` and the five fixes, iter builds:

- Scenario corpus: 34,503 passed, 0 failed, 57 skipped in both, and the
  34,561 lines of output are identical.
- 24 seeded `aky sim --record-dir` batches over the suite's decks and
  agents, 634 record files: every file byte for byte the same.
- Legality harness (`aky legality`) on nine pairings, 53,661 priority
  decisions: the same output. Eight pairings have no disagreement in
  either build. `random:3` against `random:4` with greedy agents has two in
  both (seed 14, decisions 145 and 146, "cast Incriminate"), and the
  activated-against-copy run prints 71 caught panics in both ("modal cast
  offered without a mode with targets", `engine/mod.rs:2902`). Both were
  there before this work.
- `cargo test --profile iter -p antikythera-core -p antikythera-sim`,
  `cargo clippy -p antikythera-core --all-targets -- -D warnings` and
  `cargo fmt --all --check` pass.
