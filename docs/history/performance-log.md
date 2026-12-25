# Performance log, M1 to M3

Throughput measured after each slice from 2026-10-30 to 2026-11-17, moved
from `design.md` §8.1, with what was learned about the hot paths. Later
figures are in [the coverage waves](coverage-waves.md) and
[`benchmarks/`](benchmarks/). To measure now, see
[Benchmarking](../development/benchmarking.md).

**M1 baseline (2026-10-30, release build, random agents, 60-card
mono-colored decks, logging off):**

| Metric | Measured |
|---|---|
| Games/s, one thread (mono-red vs mono-green, 2,000 games) | 2,620 |
| Games/s, 16 threads (SMT) | 11,800 |
| Mean decisions per game | ~490 |
| Decisions/s, one thread | ~1.3 M |
| `GameState::clone()` after 200 decisions | 2.8 µs |
| 10,000 games across five deck pairs | 0 panics, 0 unfinished |

The games/s target is met before any optimization; characteristics are
recomputed on every query with no cache, so the first real cost will
appear when M2 adds continuous effects at scale.

**M2 slice 1 (2026-11-14, release build, random agents, one thread,
rustc 1.100).** Baseline for the same binary before the layer system was
2,965 games/s on mono-red vs mono-red.

| Matchup | games/s/core | Note |
|---|---|---|
| mono-red vs mono-red (no effects) | 2,830 | fast path: printed characteristics |
| mono-green vs mono-green (counters) | 1,950 | counters force the layer pass |
| mono-white vs mono-black (anthems, auras) | 850 | |
| layers vs mono-green | 1,130 | |
| layers vs layers (Humility, Opalescence, Blood Moon...) | 770 | O(n²) dependency checks per layer |
| `GameState::clone`, 200 decisions in | 3.1 µs | was 2.0 µs; counters and attachment fields |

**M2 slice 2 (2026-11-15, release build, random agents, one thread, 3,000
games, seed 11).** Same binary measured against the slice 1 commit on the
same morning: mono-red vs mono-red 2,842 → 2,758 (−3%), layers vs layers
767 → 740, mono-white vs mono-black 845 → 832.

| Matchup | games/s/core | Note |
|---|---|---|
| mono-red vs mono-red (no effects, no triggers) | 2,758 | detection gated off by the trigger-source count |
| mono-green vs mono-green (counters) | 1,899 | |
| mono-white vs mono-black (anthems, auras) | 832 | |
| layers vs layers | 740 | |
| triggers vs mono-red | 802 | |
| triggers vs triggers (every trigger card at once) | 351 | 691 decisions/game; counters and Rancor force a layer pass per event |
| `GameState::clone`, 200 decisions in | 3.0 µs | |

**M2 slice 3 (2026-11-15, release build, random agents, one thread pinned
with `taskset`, best of five runs of 2,000 games, seed 11).** The machine
was shared with an unrelated eight-core job, hence best-of-five rather
than one run. Same method on the slice 2 binary: mono-red vs mono-red
2,679.

| Matchup | games/s/core | Note |
|---|---|---|
| mono-red vs mono-red (no effects) | 2,579 | −3.7% against slice 2 |
| mono-green vs mono-green (counters) | 1,820 | |
| mono-white vs mono-black (anthems, auras) | 806 | |
| layers vs layers | 723 | |
| triggers vs triggers | 349 | |
| replacement vs mono-red | 852 | |
| replacement vs replacement (every replacement card at once) | 487 | 518 decisions/game; snapshots on most steps |

**M2 slice 4 (2026-11-15, same method as slice 3, measured against the
slice 3 binary built the same evening).** Enumerating activated abilities
at every priority decision first cost 4–6% on effect-free boards (the
stub build without it ran faster than slice 3); gating the enumeration
and the mana-source ordering behind a maintained count of permanents
with activated abilities brought the cost back to noise.

| Matchup | games/s/core | slice 3 binary | Note |
|---|---|---|---|
| mono-red vs mono-red (no effects) | 2,595 | 2,606 | −0.4% |
| mono-green vs mono-green (counters) | 1,840 | 1,853 | |
| mono-white vs mono-black (anthems, auras) | 808 | | |
| layers vs layers | 736 | | |
| triggers vs triggers | 344 | 348 | |
| replacement vs replacement | 487 | 495 | |
| activated vs mono-red | 933 | | |
| activated vs activated (every slice 4 card at once) | 267 | | 1,023 decisions/game; tokens, Equipment, Pestilence |

The effect-free cost was chased with stub builds: removing the pipeline
gate entirely, or the engine's snapshot bookkeeping, each recovered under
1%, so most of the 3.7% is code layout (the crate grew by 700 lines under
thin LTO with one codegen unit) rather than work done. One real cost was
found and fixed on the way: an inline `Option<GameState>` snapshot field
made `Option::take` copy 1.5 KB on every step; it is boxed.

The trigger-heavy board is slow for the known reason: each event that a
trigger could see asks for current characteristics, and with counters or
statics on the board that is a full layer pass per event. Pre-filtering
watchers by event kind (a `Tapped` event never wakes an enters trigger)
took that matchup from 266 to 351 games/s; incremental recomputation of
characteristics is still the real fix. Two cheaper lessons: a per-event
scan of the battlefield for "does anything here have a trigger" cost 13%
on trigger-free boards and was replaced by a maintained count, and boxing
the new `GameObject::ability` field to shrink the struct made no
measurable difference, so it stays inline. Variation between builds from
code layout alone was about ±3% on this benchmark, which bounds what
single-run comparisons can show.

**M2 slice 5 (2026-11-16, same method, measured against the slice 4
binary built the same evening).** The characteristics cache is now keyed
on `cversion`, bumped only by changes that can alter derived
characteristics, instead of on `version`, which every tap and mana
payment bumped; that is the "incremental recomputation" the slice 4 note
asked for, in its cheapest form, and it roughly doubles throughput on
every board with statics, counters, or triggers. The effect-free board
first lost 14%: `characteristics()` had started returning
`base_characteristics(obj)`, which merges a copy's `except` abilities into
the printed values, and although the merge never ran on these boards its
presence (growable vectors, a drop path) kept the common case from being
the plain 72-byte copy it was before. Stub builds found it (bypassing the
call recovered 13 of the 14 points; fat LTO changed nothing, so it was not
layout), and the fix was structural: the cached `Printed` result is only
derived when no battlefield object has an `except`, so that arm copies the
printed values directly, and the merge lives in a `#[cold]` function. The
lesson from slice 1 holds in a sharper form: a hot accessor must not even
*contain* a slow path.

| Matchup | games/s/core | slice 4 binary | Note |
|---|---|---|---|
| mono-red vs mono-red (no effects) | 2,605 | 2,625 | −0.8%, within run-to-run noise |
| mono-green vs mono-green (counters) | 2,232 | 1,838 | +21% |
| mono-white vs mono-black (anthems, auras) | 1,216 | 812 | +50% |
| layers vs layers | 1,328 | 729 | +82% |
| triggers vs triggers | 604 | 340 | +78% |
| replacement vs replacement | 560 | 482 | +16% |
| activated vs mono-red | 1,281 | 933 | +37% |
| activated vs activated | 424 | 262 | +62% |
| copy vs mono-red | 1,437 | | |
| copy vs copy (every slice 5 card at once) | 891 | | 609 decisions/game |

**Perf pass after slice 5 (2026-11-16, same method, measured against the
slice 5 binary).** The first profile ever taken of the engine (`perf` was
enabled on the machine that evening) showed the state-based check at 44%
of an effect-free game: it ran after every action and walked every object
in the game, library cards included, collecting their keys into a vector
first. Two changes: it now walks the battlefield plus a list of tokens
that have left it (`stray_tokens`, filled by `move_object_now`), and it is
skipped unless `sba_dirty` is set, which `cbump`, damage, life changes,
and a draw from an empty library do and tapping and mana do not. In debug
builds a skipped check still runs and asserts it would have done nothing,
the same discipline as the characteristics cache. The effect-heavy
profiles then showed `SipHash` at 12–21% (the derived-characteristics map
and the layer pass's index are keyed by `ObjId`) and `CardDef::may_watch`
at 12% on triggers (a walk over abilities per watcher per event). Maps
keyed by `ObjId` now use a one-multiply hasher (`ids::IdMap`), and each
definition carries a bitmask of the event kinds its triggers can fire on,
so "could this care about this event" is one `&`. Throughput roughly
doubled everywhere:

| Matchup | games/s/core | slice 5 binary | Note |
|---|---|---|---|
| mono-red vs mono-red (no effects) | 5,119 | 2,600 | +97% |
| mono-green vs mono-green (counters) | 4,784 | 2,229 | +115% |
| mono-white vs mono-black (anthems, auras) | 2,813 | 1,217 | +131% |
| layers vs layers | 2,732 | 1,327 | +106% |
| triggers vs triggers | 1,166 | 603 | +93% |
| replacement vs replacement | 703 | 560 | +26% |
| activated vs mono-red | 2,522 | 1,274 | +98% |
| activated vs activated | 745 | 423 | +76% |
| copy vs mono-red | 2,723 | 1,432 | +90% |
| copy vs copy | 1,560 | 891 | +75% |

Fuzz after the pass: 72,000 release games across the deck pairs and
400 debug-assert games, 0 panics. What the profiles show now: the
effect-free game is spread thin (`run` 12%, `mana_sources` 12%,
`characteristics` 11%, malloc/free about 14%, mostly the per-decision
option and target vectors); the trigger and layer boards spend 18–21% in
`compute_battlefield`, the full layer pass that still runs once per
`cversion` change; and the replacement board spends 63% cloning the state
for the mid-decision snapshot, because the gate (§4.5) fires on every
action once two replacement sources are in play, whether or not the action
can cause a replaceable event. That snapshot is the next perf target: a
finer gate (does this action lead to an event the effects in play
replace?) or a cheaper snapshot (copy on write for the object arena).

**M2 slice 6 (2026-11-16, same method, measured against the perf-pass
binary built the same evening).** The slice's rules cost 2–4% on most
boards and nothing on the replacement board. The first build cost 5%: the
new `x` field pushed `GameObject` from 120 to 128 bytes, which the size
test allows but every object copy and battlefield scan paid for; X now
lives in a small list on the state keyed by the spell on the stack, and the
object is 120 bytes again. The rest is diffuse: a differential profile
(same games, absolute sample counts) shows no function grown by more than
1% of the total, small increases in `run`, `apply_choice`, `emit`, and
malloc against decreases in `mana_sources` and `characteristics`, which is
inlining and layout shifting under a crate that grew by 2,500 lines. The
size test now prints `Flow` and `Event` too (56 and 40 bytes).

| Matchup | games/s/core | perf-pass binary | Note |
|---|---|---|---|
| mono-red vs mono-red (no effects) | 4,894 | 5,079 | −3.6% |
| mono-green vs mono-green (counters) | 4,619 | 4,800 | −3.8% |
| layers vs layers | 2,684 | 2,742 | −2.1% |
| triggers vs triggers | 1,169 | 1,179 | −0.8% |
| replacement vs replacement | 719 | 709 | +1.4% |
| activated vs activated | 740 | 756 | −2.1% |
| copy vs copy | 1,494 | 1,561 | −4.3% |
| slice6 vs mono-red | 2,408 | | |
| slice6 vs slice6 (every slice 6 card at once) | 590 | | 801 decisions/game, 36 turns |

The first version of `characteristics()` returned a struct holding two
`SmallVec`s and cost 42% of throughput even on effect-free boards; making
`Characteristics` `Copy` (fixed-capacity lists) recovered all but 5%. The
lesson generalises: anything the engine returns per rules query must be
plain data. The slow path recomputes every battlefield object on each
state version; incremental recomputation and memoised dependency checks
are the obvious next steps once the effect model stops changing.

**M3 slice 1 (2026-11-17, same method, measured against the slice 6
binary).** The pool now comes from the DSL (`antikythera_dsl::builtin_pool`,
1.1 ms to build, once per process), card definitions are the same
structures as before, and no engine hot path changed except one new
`TargetSpec` arm, so throughput is unchanged where the cards are
unchanged: mono-red 4,892→4,898 games/s/core, copy deck 1,481→1,495.
The slice 6 deck went from 582 to 854 because its cards changed under
the gate (Regenerate costs {1}{G}, Ravenous Bloodseeker is 1/3, Mishra's
Factory has its pump): games are shorter (mean 31 turns and 673
decisions, from 37 and 823) and the per-decision rate is about 20%
higher, which the changed card mix explains well enough not to
profile. Fuzz: 36,000 release games over 15 matchups, 0 panics.

**M3 slice 2 (2026-11-17, same method, measured against the slice 1
binary).** The pool grew from 138 to 2,229 definitions and the agents
gained the free-activation guard; the stress decks are unchanged, so
throughput should be too, and is: mono-red 4,907→4,891 games/s/core,
copy deck 1,493→1,483, slice6 857→836. The guard's first version
allocated a `Vec` of allowed options per decision and cost 5% on the
effect-free deck (the random agent is part of the measured loop); it
now takes an allocation-free path when no activation is on offer. A new
baseline: two random decks drawn from the whole pool (`random:208` vs
`random:258`, 2,000 games) run at 945 games/s/core with 840 decisions
per game. Fuzz: 15,000 random-deck games (half with greedy agents) and
36,000 stress-deck games, 0 panics, 0 unfinished.

**M3 slice 3 (2026-11-17, same method, measured against the slice 2
binary).** New per-step checks (a blocker's "can't block", an attacker's
"attacks each combat if able", hand cards' cycling abilities, spells as
targets) cost 1–2% on every stress deck, inside the ±3% build-to-build
band: mono-red 4,821→4,716 then 4,818→4,764 on a repeat, copy
1,475→1,445, triggers 1,144→1,129, slice6 837→818. Random decks over the
2,717-card pool run at 1,195 games/s/core (737 decisions per game; the
slice 2 figure of 945 was over a 2,229-card pool, so the decks differ).
Fuzz: 15,000 random-deck games (half greedy) and 36,000 stress-deck
games, 0 panics, 0 unfinished; the random-deck run first caught the
greedy agent panicking on a mid-resolution discard whose options named
a card drawn by the same resolution, absent from the state the decision
is shown against (§4.9's self-describing-options rule), fixed by giving
`Choice::Discard` the card's definition.

**M3 slice 6 (2026-11-17, same method, measured against the slice 5
binary, which has slice 3's engine).** The first build carried the
kicked and flashback flags as two bools on `GameObject`, which grew it
from 120 to 128 bytes, and every stress deck lost 4–5% (mono-red
4,763→4,535, copy 1,440→1,389, slice6 831→792, triggers 1,136→1,116);
the profiles showed no new hot function, only `characteristics` and the
allocator up a point each, which is what a fatter object looks like.
Packing the mode and both flags into one byte (`CastInfo`) put the size
back to 120 and the numbers inside the band: mono-red 4,763→4,661
(−2.1%), copy 1,467→1,444, slice6 831→821. The per-step additions
(kicker check only for cards with one, graveyard scan only while a
flashback card is there, landwalk behind one bitmask test) cost nothing
measurable. The random-deck figure is not comparable across pools (the
decks differ), so it is not reported here. Fuzz: 36,000 stress-deck and
10,000 random-deck games, 0 panics, 0 unfinished.

**M3 slice 7 (2026-11-17, same method, measured against the slice 6
binary).** Group recipients add nothing to the hot path (a `Group`
recipient is matched only when such an effect resolves): mono-red
4,525→4,577, copy 1,388→1,399, slice6 813→812. Fuzz: 36,000 stress-deck
and 10,000 random-deck games over the 4,124-card pool, 0 panics, 0
unfinished.

**Phase 4 of the engineering roadmap (2026-12-24, iter profile, one pinned
core, best of five).** Trigger detection now looks only at permanents with
a triggered ability, which made mass token creation linear (16,000 tokens
beside 64,000 creatures: 16.4 s→0.03 s; the suite's wide-board 0.966
s→0.016 s). Snapshot tests that read only the card pool now ask what is in
play: replacement 196,111→220,425 decisions/s, standard-jund-uw
61,289→68,424, random-204 198,668→232,560. Search playouts stopped copying
each decision: 1,898→1,276 allocations and 384→337 µs a simulation. Tables
and what was left alone are in
[benchmarks/2026-12-24-snapshots-tokens-mcts.md](benchmarks/2026-12-24-snapshots-tokens-mcts.md).

**Card loading (2026-12-24, `iter` profile, `aky deck mono-red`, best of
five with old and new taking turns, 16-thread machine with other work
running).** Loading the built-in pool (26,839 files, 28,045 definitions)
had gone from 0.70 s to 2.6 s and 1.2 GB as the corpus and the syntax
tree grew. Boxing the rare parts of `ast::Card` and replacing the
compiler's searches of debug prints had brought it to 1.85 s and 542 MB
that morning. The phases then, on one pinned core: parse 0.54 s, sort
and split 0.03 s, compile 1.13 s (of which printing Oracle text about
0.45 s), freeing the tree and the pool 0.07 s. A profile put 14% of the
samples in `StrSearcher::new`: the printer's fix-ups ask several hundred
`contains`/`replace`/`split_once` questions of each ability's text, and
each built a two-way searcher for its phrase.

| Change | One core | All cores | Peak memory |
|---|---|---|---|
| Start | 1.85 s | 1.85 s | 542 MB |
| Phrase searches without a searcher (`text::Text`), string literals | 1.70 s | | 542 MB |
| Each ability printed once per card (`render::remember`) | 1.65 s | | 542 MB |
| The rest of the hot searches; the pool's name index no longer copied for each split card; `split_mana` leaves most cards alone | 1.56 s | 1.53 s | 542 MB |
| Files parsed on up to eight threads (`cores::each`) | 1.56 s | 1.19 s | 572 MB |
| Oracle text printed on the other threads ahead of compiling | 1.57 s | 0.88 s | 568 MB |

The phases at the end: parse 0.55 s on one core and 0.20 s on all;
compile 0.87 s and 0.59 s; freeing 0.07 s. By cores allowed (`taskset`):
1.56 s on one, 1.32 s on two, 1.05 s on four, 0.93 s on eight. The
scenario corpus runs in 2.2 s (was 3.1 s), the whole Oracle gate in
2.0 s (2.8 s), and a one-card gate in 1.24 s (1.91 s).

The pool is the same: `aky-cards pool-digest --dump` is byte for byte
what it was after each change, as are the gate's output (26,130 match)
and the corpus's (34,491 passed). Game throughput is unchanged, as
nothing the engine reads moved: mono-red against mono-green, 2,000
games, seed 11, pinned, best of five, 2,220 games/s before and 2,208
after.

What the remaining time is made of, on one core. Parsing (0.55 s) is a
cascade of word comparisons, many alternatives tried for each of 1.1
million tokens, and returns 1.4 KB effects and 2.3 KB abilities by
value. Compiling (0.6 s without the printing) is spread thin: no function of
the compiler's has 2% of the samples. The printer (0.28 s) is `format!`
and small strings. The
kernel has 0.32 s of the 1.57 s, nearly all page faults over 540 MB:
with `GLIBC_TUNABLES=glibc.malloc.hugetlb=1` the same binary loads in
1.23 to 1.41 s on one core. With more cores the threads' page faults
wait on each other, and system time doubles to 0.6 s. Not done: the
syntax tree is still 250 MB, because a filter is 640 bytes inline and a
count expression 1.3 KB; every ability is still stored in its card
and in the pool; and the whole corpus is compiled for a game that uses
twenty cards, which can't be made lazy while definitions, abilities and
filters are numbered in the order they are compiled.

**Priority enumeration (2026-12-24, iter and release builds, one pinned
core; [profile and ranked list](benchmarks/2026-12-24-priority-enumeration.md)).**
Listing a player's options was 30% of a mono-red game and 25 to 38% of a
Standard one. Half of it on simple decks was building a payment plan for
every spell in hand at every priority, including the nine in ten where the
player has nothing to pay with. Five changes, none of which alters what is
listed: return from the prohibition filter when the list is empty, refuse a
cost that exceeds the pool plus one mana per source before planning, list
sources only for the colours in the cost, fetch the source list at the first
cost that needs it, and keep an ability's sacrifice and discard choices off
the heap. Release build, decisions/s: mono-red 1,346,580 → 1,567,914 (+16%),
layers +8%, triggers +7%, copy +9%, MCTS +9%, random decks +2 to +6%,
Standard +2%; mono-red mirror 2,590 → 2,986 games/s. The unification of the
timing and permission predicates had cost 1.5% of a mono-red game's
instructions (0.3% of its time), all of it the prohibition lookup now
skipped. Two lessons: count instructions (`perf stat`, N+1 games less one)
when the effect is under 3%, since the counts repeat to 0.02% where timings
don't; and don't trust the iter build to a few percent on workloads that
copy the state, because its 16 codegen units compile `GameState::clone`
differently when nearby code moves (+6.7% instructions on the replacement
deck from a change that never runs there, none of it in the release build).
What is left is mostly outside listing: choosing a card name is 69% of one
random deck's play, and snapshot copies are a quarter of the Standard decks'.

**Choosing a card name (2026-12-25, iter build, greedy agents, one pinned
core).** "Choose a card name" allows any card in the pool, and each such
choice hashed every name in the pool into a set, sorted the result and wrote
a label for every option: 69% of the random-207 deck's play. The pool now
keeps its nameable cards in name order, worked out at the first such choice
and dropped when a definition is added; a choice filters that list by card
type and puts the names the chooser knows first. The labels are built only
when the question is put to the player, not when the action is replayed with
the answer.

| Workload | Instructions, 60 games | |
|---|---:|---:|
| random-207 vs random-257 | 2,706 M → 1,067 M | −61% |
| jund-sac vs uw-jace | 4,506 M → 4,152 M | −8% |

Timings were taken on a busy machine and are only a rough guide: random-207
went from 61 to 173 games/s (best of five), and jund-uw's readings were too
scattered to quote. The order of the options is part of a game record, so
the check was 840 seeded games from ten deck pairs, random and greedy
agents: every record is byte for byte the same, as is every result line of
the scenario corpus.
