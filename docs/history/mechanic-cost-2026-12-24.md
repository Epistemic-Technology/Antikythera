# What adding one counter effect took, 2026-12-24

The last item of Phase 3 of the [engineering roadmap](../engineering-roadmap.md) asks for the next mechanic like `RemoveCounters` to be added and counted against the Phase 1 baseline. This is the log of that. The comparison and the verdict are in [Adding a mechanic](../development/adding-a-mechanic.md#measured-2026-12-24).

**Snapshot:** `9977bca67`, with Phase 3's changes in.

## The effect

`RemoveCountersAmong`: "remove any number of +1/+1 counters from among creatures you control". The counters come from a group, and the controller chooses which permanent each one comes from (CR 608.2d). The engine had this only as a cost, where it chooses for the player.

```
remove any number +1/+1 counters from among creature you control
remove 3 quest counters from among permanent you control
remove up to 3 stun counters from among permanent
```

It is an entry under `same` in the counter family's table, with four fields: `kind`, `count`, `up_to`, `filter`.

| Card | Form |
|---|---|
| [Galloping Lizrog](../../cards/g/galloping-lizrog.card) | Any number, then "twice that many" |
| [Overseer of Vault 76](../../cards/o/overseer-of-vault-76.card) | Exactly three, under "you may ... when you do" |
| [Sensational Spider-Man](../../cards/s/sensational-spider-man.card) | Up to three, from any permanent, then "the number removed this way" |

A fourth card, Eventide's Shadow, uses the effect but its other sentence doesn't print as Oracle has it. It is in the [coverage backlog](../coverage-backlog.md).

## Every edit

"Forced by" is what would have told a contributor who forgot the edit. For the compiler it was checked by taking the edit out and building.

| # | Stage | Where | Lines | Forced by |
|---|---|---|---|---|
| 1 | Syntax tree | `ast/counters.rs`: the entry in the table | 14, 8 of them its comment | Nothing. It is where the effect starts |
| 2 | Parser | `parse/counters.rs`: a branch at the top of `remove_counters` | 6 | A card: without it the card doesn't parse |
| 3 | Parser | `parse/counters.rs`: the production `remove_counters_among` and the look-ahead it needs | 47 | The same |
| 4 | Formatter | `format/counters.rs`: an arm | 19 | The compiler: `E0004`, `CounterEffect::RemoveCountersAmong` not covered |
| 5 | Oracle text | `render/counters.rs`: an arm | 24 | The compiler: `E0004`, the same |
| 6 | Engine definition | `card.rs`: the variant | 13, 7 of them its comment | The compiler, once the table has the entry. With a field left off the engine's side: `E0063`, missing field `up_to` |
| 7 | Compiler | Nothing | 0 | |
| 8 | Facts | `card/analysis.rs`: one line in the group that asks | 1 | The compiler: `E0004` in `Effect::facts`. That it is in the right group: nothing, see below |
| 9 | Dispatch | `casting.rs`: an arm in `apply_effect_now` | 6 | The compiler: `E0004` |
| 10 | Handler | `effects/counters.rs`: `remove_counters_among_effect` and `counter_holders` | 91 | The dispatch arm needs a function. What it does: scenarios |
| 11 | "You may" | `effects/optional.rs`: not offered when it can't be done | 29 | Nothing. One scenario now covers it |
| 12 | Amounts in Oracle text | `render.rs`: a line in `nums_of` | 1 | Nothing. No card uses the effect with X or a count yet, so the gate can't notice |
| 13 | "Counters removed this way" | `compile.rs`: a line in the check at the top of `Compiler::card` | 5 | A card: Sensational Spider-Man didn't compile, "`counters removed this way` needs a `remove X ... counters` cost" |

Inside edits already counted:

| Where | What | Forced by |
|---|---|---|
| The production (3) | It clears the parser's `no_trigger_amount`, so `that much` may follow in a trigger whose event has no amount | A card: Galloping Lizrog would not parse, "`that much`: this trigger's event has no amount" |
| The Oracle arm (5) | "from among all permanents" for a filter that says nothing | A card: the gate's comparison for Sensational Spider-Man |
| The handler (10) | A helper first named `counters_among`, which the cost code already had | The compiler: `E0592`, duplicate definitions |

Not code:

| What | Lines | Forced by |
|---|---|---|
| Three card files | 23 | |
| `scenarios/m5/remove-counters-among.scn`, 11 scenarios | 150 | Nothing |
| `SYNTAX.md`, one entry | 1 long line | Nothing |
| `coverage-backlog.md`: two cards out of three entries, one entry gone, one added, four counts | 13 | Nothing |

Totals: 256 lines of Rust in 11 files, at 13 separate places. No list of the family's members was touched, and `format.rs`, `parse.rs` and `casting.rs` outside its one arm were not opened.

No test forced an edit. `tables`, `nested_effects`, `static_analysis` and the corpus round trip all passed at the first run, which is what they should do for an effect that holds no other effect, needs no flag and adds no mana.

## What the compiler was asked

Each was a build with one edit taken out.

| Taken out | Error |
|---|---|
| The line in `Effect::facts` | `E0004` at `card/analysis.rs`, naming the variant |
| The dispatch arm | `E0004` at `casting.rs`, naming the variant |
| The formatter's and the Oracle text's arms | `E0004` at each, naming the variant, in one build |
| A field from the engine's side (`up_to` marked `wording`) | `E0063`, "missing field `up_to`". It points into the macro, at `CoreEffect::$V { ... }`, and names the field but not the effect |
| The entry moved to `by_hand` | `E0004` at `compile/counters.rs`, `ByHand::RemoveCountersAmong` not covered. The arm it wants is 13 lines: compile the filter, then the engine's variant field by field |

The last one stands in for a second mechanic. No effect was found that the engine lacks, a real card needs, and that belongs under `by_hand`: every candidate looked at (moving all counters of a kind off a group for Spike Cannibal, moving any number of counters of any kind for Slippery Bogbonder) is, by a reading of `move_counters`, something the engine's `MoveCounters` already does and only the parser refuses, which is a wording and not a mechanic. Time travel is a new effect, but with no fields it belongs under `same`. So the `by_hand` path was measured on the same effect: one more forced edit, of 13 lines, that only copies fields.

## The wrong group in `Effect::facts`

The effect asks a question, so it belongs in the group that says so. Moved to "nothing here", it built, and all 11 scenarios passed in a debug build as well as an optimized one. All three cards have the effect under "you may", and `YouMay` is in the asking group whatever it holds, so the ability was marked as asking anyway.

A draft card with the effect alone (`spell: remove any number counters from among permanent`), read with `MTG_CARDS_DIR`, did meet the debug assertion: "mid-event decision without a snapshot: ChooseCard". With the effect in the right group the same scenario passes. It is also the only run of the form with no kind named; no card in the corpus uses that yet.

## Whether the scenarios can fail

Twelve breaks of the handler and the "you may" check, built once behind an environment variable and taken out again.

| Break | Noticed by |
|---|---|
| No limit on a fixed number or "up to" | 3 scenarios |
| "Any number" and "up to" can't stop | 5 |
| A fixed number can stop short | None at first. The scenario for a fixed number now has `illegal ... choose done` |
| Never asks | 4 |
| A named kind removed by the path for any kind | None: it asks which kind, and the first answer is the named one |
| `ctx.x` not set | 2 |
| `ctx.trigger_amount` not set | 3 |
| `ctx.did` always false | 5 |
| `ctx.did` always true | None: no card reads it after a removal that falls short |
| Permanents with any counter offered | 1, as a run that didn't end |
| The filter ignored | 1 |
| The "you may" check removed | 1 |

## Time

On a shared machine, where every cargo job waits its turn.

| Step | Wall clock | CPU |
|---|---|---|
| `cargo check` of the engine, cold | 6 min 21 s | 28 s |
| The same, after a rename | 3 min 44 s | 16 s |
| `cargo build --profile iter` of both binaries, the first in this tree | 7 min 33 s | 11 min 29 s |
| The same after a change to the compiler crate only | 1 min 19 s | 1 min 59 s |
| `aky-cards check --diff` on one card | Under 1 s | |
| The 11 scenarios | Under 2 s | |

From the first edit to Galloping Lizrog matching its Oracle text with six scenarios passing: 27 minutes. The first three rows above are the cargo runs that needed, 17 minutes 38 seconds together, of which under 3 was compiling and the rest waiting for a turn. Two ended in a compile error (the duplicate name, then the facts). Three builds with an edit taken out, run in between, took 8 minutes more. The card matched and the scenarios passed on the first build that finished. The other two cards took one more build.

## What the checks said afterwards

| Check | Before | After |
|---|---|---|
| `aky-cards gate` | 26,130 match | 26,133 match, nothing else reported |
| `aky-cards pool-digest` | `50b647cc…`, 28,045 definitions, 39,255 abilities | `41efb82b…`, 28,048 definitions, 39,260 abilities |
| The scenario corpus | 34,503 passed, 57 skipped | 34,514 passed, 57 skipped. The 34,560 lines of before are the same lines |

The two dumps differ on 45,000 lines, because a card added in the middle of the order renumbers every definition, ability and name after it. With each number replaced by what it names, the new dump is the old one with 3 definitions, 5 abilities and their entries in the pool's lists put in, and nothing else changed.

## What the walkthrough had wrong

All fixed in [Adding a mechanic](../development/adding-a-mechanic.md).

| It said | What happened |
|---|---|
| An arm in `verb_first` is always needed | `remove` already has one. A new form of a verb that has an arm is a branch inside that verb's production, where the order is precedence just the same |
| Nothing about what the parser allows after the effect | `that much` after it was refused until the production said the effect leaves an amount |
| Nothing about the check for "counters removed this way" | It lists by name the effects that leave a number removed |
| Nothing about costs | The same words as a cost are a separate path with its own helpers, one of which had the name the handler wanted |
| Nothing about how a scenario answers the handler | `Choice::Sacrifice(id)` is answered by `choose "Name"`, `Choice::Done` by `choose done` |
| Nothing about the cards and the backlog | The cards the effect unlocks come out of the backlog's entries and counts |
| The table's error for a differing field | It names the field, and points at the macro, not at the entry |
| How to find the places the build doesn't mention | The table of them had two of the three that applied here. Searching for the nearest effect's name outside the family's modules found the same two; the third showed as a card that didn't compile |
