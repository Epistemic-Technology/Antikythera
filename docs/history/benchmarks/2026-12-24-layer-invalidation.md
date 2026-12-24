# Layer invalidation, 2026-12-24

Before and after the four changes that keep the [characteristics cache](../../architecture/game-state.md#the-cache) through events that are off the board (`off_board_bump`): the start of a turn, a move to or from a graveyard, a cleanup step in which no effect ends, and a card exiled with a permanent. The check of the cache against a fresh layer pass ([cache equivalence](../../development/testing.md#cache-equivalence)) is in both the "after" builds and costs nothing when it is off.

`ROUNDS=5 scripts/bench-suite.sh before before-copy after`, release profile, one pinned core, best of five, no other build running.

```
# 1: 31c5d3d6a, before
# 2: a copy of #1
# 3: dca387867, after
workload             unit                   #1           #2           #3  vs #1
load                 s                  1.664        1.667        1.652   1.00  1.01
mono-red             decisions/s      1381384      1382454      1386471   1.00  1.00
layers               decisions/s       707142       705566       818135   1.00  1.16
triggers             decisions/s       486416       480997       493100   0.99  1.01
replacement          decisions/s       189014       188028       173908   0.99  0.92
copy                 decisions/s       546262       547687       536230   1.00  0.98
standard-jund-uw     decisions/s        65291        66186        64823   1.01  0.99
standard-naya-jund   decisions/s       215736       217684       218648   1.01  1.01
random-201           decisions/s       281895       281286       284047   1.00  1.01
random-204           decisions/s       214207       215006       209109   1.00  0.98
random-207           decisions/s        64232        63626        62474   0.99  0.97
mcts                 decisions/s          496          496          503   1.00  1.01
wide-board           s                  0.518        0.518        0.524   1.00  0.99
# CPU: AMD Ryzen 7 7730U with Radeon Graphics
```

## Layer passes and instructions

Layer passes in each workload, counted by a build with a counter in the cache fill, and user-mode instructions in millions (`perf stat -e instructions:u`, the same games less a one-game run, release profile). Instruction counts repeat exactly from run to run.

| Workload | Passes before | Passes after | Instructions before | Instructions after | Change |
|---|---|---|---|---|---|
| mono-red | 133,644 | 55,272 | 4,625 | 4,558 | -1.4% |
| layers | 42,858 | 21,054 | 3,170 | 2,655 | -16.2% |
| triggers | 31,585 | 19,956 | 4,121 | 4,063 | -1.4% |
| replacement | 13,738 | 5,444 | 2,896 | 2,866 | -1.0% |
| copy | 30,658 | 19,936 | 2,448 | 2,411 | -1.5% |
| standard-jund-uw | 9,322 | 5,413 | 4,668 | 4,581 | -1.9% |
| standard-naya-jund | 13,695 | 8,864 | 1,817 | 1,761 | -3.1% |
| random-201 | 22,841 | 15,538 | 3,137 | 3,068 | -2.2% |
| random-204 | 20,573 | 14,584 | 3,089 | 3,051 | -1.2% |
| random-207 | 4,997 | 3,403 | 2,724 | 2,711 | -0.5% |
| mcts | 240,354 | 118,776 | | | |
| wide-board | | | 6,623 | 6,623 | 0.0% |

Instructions after each change, `iter` profile, in millions:

| Workload | Before | Check added | Turn | Graveyard | Cleanup | Exile link |
|---|---|---|---|---|---|---|
| mono-red | 4,870 | 4,860 | 4,837 | 4,829 | 4,807 | 4,808 |
| layers | 3,396 | 3,396 | 3,138 | 3,138 | 2,849 | 2,849 |
| triggers | 4,687 | 4,687 | 4,659 | 4,653 | 4,630 | 4,630 |
| replacement | 3,179 | 2,902 | 2,891 | 2,880 | 2,869 | 2,869 |
| copy | 2,697 | 2,676 | 2,667 | 2,659 | 2,640 | 2,640 |
| standard-jund-uw | 4,995 | 4,843 | 4,812 | 4,789 | 4,758 | 4,748 |
| standard-naya-jund | 1,934 | 1,858 | 1,835 | 1,817 | 1,795 | 1,795 |
| random-201 | 3,381 | 3,358 | 3,336 | 3,304 | 3,280 | 3,280 |
| random-204 | 3,331 | 3,226 | 3,212 | 3,203 | 3,190 | 3,188 |
| random-207 | 2,843 | 2,812 | 2,807 | 2,798 | 2,792 | 2,798 |
| wide-board | 12,681 | 12,680 | 12,681 | 12,681 | 12,681 | 12,681 |

What stands out:

- **Layer passes fell by 30% to 60%, and only the `layers` workload got much faster** (16% in both time and instructions). A pass is 41% of the instructions of `layers` and 17% of `copy`, about 10% of the Standard Naya matchup and two of the random ones, and 5% or less of the rest. Those shares were measured by making every pass twice.
- **The `replacement` workload is 8% slower in the release build with 1% fewer instructions.** The profile puts the difference in `GameObject::clone`, which none of this work touches: 16% of the cycles after against 4% before, nearly all on one store. The `iter` builds go the other way, with 12% fewer cycles after than before. This is how the compiler laid out the copy, not the cache; it is larger than the 3% the [benchmarking guide](../../development/benchmarking.md#noise) allows for.
- The column "Check added" changes no behaviour. Its differences are the compiler's as well, in the `iter` profile.
- Of the passes that remain, most still change nothing. They follow a permanent entering or leaving the battlefield, a counter, tapping and combat, which are on the board; telling which of those change a characteristic needs to know what each static ability reads.
