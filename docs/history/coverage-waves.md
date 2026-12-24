# M5: coverage slices and waves

What each slice and wave of card coverage added and measured, oldest
first, moved from `design.md` §11 and its end. Counts are of their dates;
section numbers refer to `design.md`. How a wave is run is in
[`scripts/coverage/README.md`](../../scripts/coverage/README.md), and what
is still missing in the [coverage backlog](../coverage-backlog.md).

Status 2026-11-18, slice 1 (mana symbols and tokens) done: hybrid
(`{R/G}`), monocolored hybrid (`{2/W}`), and Phyrexian (`{R/P}`) symbols
in costs; the payment planner tries each way to pay them in a canonical
order and pays 2 life for a Phyrexian symbol only when mana can't cover
it (the player's choice of life over mana is not yet offered). Treasure,
Food, and Clue tokens; `mana any, sacrifice this` mana abilities
(Treasure, Lotus Petal), tapped after every other source; and generated
creature tokens: the author files "create two 1/1 white Soldier creature
tokens with flying" under a key naming the description, writes the
token's block (`name "Soldier"` gives its in-game name) to
`cards/tokens/`, and the printer names predefined tokens ("a Treasure
token"). Fuzzing the new cards found flashback casts offered without
their additional costs (Laughing Mad with an empty hand), fixed. Corpus
4,458 cards: 3,170 Pauper (29.6%), 3,391 Modern (15.6%); 839
scenarios pass (1 skipped); fuzz 0 panics, 0 unfinished; throughput
within 2% of M4.

Status 2026-11-18, slice 2 (conditions and protection) done:
conditional static abilities (CR 611.3a) for threshold, delirium,
metalcraft, "you control an Island", and "during your turn", judged as
the layers are applied (the turn change now bumps the characteristics
cache); ability words as labels (`label "Landfall" ...`); protection
from a color (no damage, enchanting or equipping, blocking, or targeting
by that color; a spell is now its own target source); devoid; changeling
(every creature type, with land, artifact, enchantment, and spell
subtypes interned first so a subtype knows whether it is a creature
type); and investigate. Corpus 4,740 cards: 3,346 Pauper (31.2%), 3,588
Modern (16.5%); 855 scenarios pass (16 new), 1 skipped; fuzz 0 panics,
0 unfinished; throughput within 2% of slice 1.

Status 2026-11-18, slice 3 (mana abilities, search, keywords) done:
activated abilities that only add mana are mana abilities (CR 605) that
resolve as they are activated, into the mana pool, with a color choice
for "one mana of any color" (Signets, Talismans, Prophetic Prism);
library search (CR 701.19) to hand, battlefield, or top, and
typecycling; shroud, fear, intimidate, shadow, horsemanship, skulk,
wither, infect with poison counters (CR 704.5c), exalted ("attacks
alone": attack events are now emitted after all attackers are
declared), persist, and undying. The keyword set is 64 bits; power and
toughness are stored as `i16` so `Characteristics` stays 72 bytes. Also
"another target <filter>" and spells' cycling lines printed after their
text. Corpus 5,169 cards: 3,614 Pauper (33.7%), 3,878 Modern (17.9%);
877 scenarios pass (22 new), 1 skipped; fuzz 0 panics, 0 unfinished;
throughput within 1% of slice 2.

Status 2026-11-18, slice 4 (multi-face cards) done: `layout` and `face`
blocks in the DSL, gated face by face against the snapshot's
`card_faces`; each face its own definition in the pool. Adventurers and
omens (CR 715): the spell face cast from the hand, the card exiled on an
adventure (or shuffled away, for an omen) as it resolves and the
creature castable from exile; split cards' halves (CR 709); transforming
double-faced cards (CR 712, 701.27) with werewolves' "no spells / two or
more spells last turn" conditions. The template author covers each
face; coverage now counts every layout (Pauper: 10,881 cards). Filters
gained positive supertypes ("basic land": the search templates had been
failing on it). Model-author batch 3 (500 of the shortest remaining
Pauper cards): 23 accepted; the 472 unsupported reasons are the next
slice's list (filter and target generality, "its controller", N targets
for any verb, edicts, X counts, blocking restrictions). Not yet: day/night
(daybound), disturb, Rooms, prepare, sagas. Corpus 5,321 cards: 3,714
Pauper (34.1%), 4,014 Modern (17.7%); 966 scenarios pass (10 new in
scenarios/m5/faces.scn, the rest batch 3's), 1 skipped; fuzz 0 panics, 0 unfinished; throughput 2% below
slice 3 (about 5% below M4 over the four slices, mostly priority-option
and mana-source enumeration: a perf pass is due).

Status 2026-11-18, slice 5 (DSL generality, from batch 3's reasons)
done: filters gained power, toughness, and mana-value comparisons, color
and type disjunctions, multicolored/colorless, and tapped, attacking,
and blocking status (checked by `GameState::status_ok`; combat changes
refresh the characteristics cache only when a permanent's static looks
at combat status); targets for typed spells ("target instant spell")
and graveyard cards ("target card from a graveyard"), and filters after
any target spec ("target creature with flying", "target artifact
creature"); "its controller" / "its owner"; several targets for exile
and return; edicts, top/bottom of library, "loses flying", hand reveals,
random and caster-chosen discards (Duress); blocking restrictions
("can't be blocked by Walls", "except by", "more than one", "can block
only"); "becomes blocked" and "blocks or becomes blocked" triggers.
Corpus 5,825 cards: 3,999 Pauper (36.8%), 4,367 Modern (19.2%); 979
scenarios pass (13 new in scenarios/m5/generality.scn), 1 skipped; fuzz
0 panics, 0 unfinished; throughput 2% below slice 4.

Status 2026-11-18, slice 6 (IS-MCTS agent) done; the M5 accept item "the
IS-MCTS agent beats the greedy agent" is met. `antikythera-agents::MctsAgent`
(`--agent1 mcts`, `mcts:N` for N iterations) is single-observer IS-MCTS
(Cowling, Powley & Whitehouse 2012): each iteration determinizes what
the searcher can't see, descends a tree of the searcher's own decisions
by UCB1 with availability counts, models the opponent with the greedy
policy, expands one node, plays the game out greedily for up to 400
decisions, and scores win/loss or a life-and-board estimate. It searches
priority, attack, block, target, and mode decisions (64 iterations by
default) and defers the rest to greedy. `scripts/mcts-vs-greedy.sh`,
six matchups of the built-in decks with the agents in both seats, 100
games each: MCTS won 744 of 1,200 (62%); the same script with greedy
against itself gives 615 of 1,200 (51%). Searching found an engine bug:
the count of block assignments overflowed with many blockers and
wrapped, so the engine enumerated an astronomically large set (24 GB);
the count now saturates. Agents get `choose_in(&Engine, ...)`, which the
simulator calls.

Status 2026-11-18, slice 7 (benchmark harness) done; the M5 accept item
"the benchmark harness published" is met: `antikythera-bench` and
[BENCHMARK.md](../../BENCHMARK.md). Tracks per §9.5: rated games against the
agent ladder in mirrored pairs (same seed and decks, controllers
swapped), the free agent ladder that anchors the ratings, and
win-this-turn puzzles (`scenarios/puzzles/`, whose scripted solutions
the scenario suite checks). One stateless Messages API request per model
decision with the fixed auto-pass policy (single-option decisions and
keeping the opening hand are automatic), up to two retries after an
illegal reply, then a counted greedy fallback; each decision's reply,
tokens, and latency go into the `GameRecord` (`notes`). `report` fits
Bradley–Terry Elo anchored on greedy at 1500 with a one-draw prior and
95% intervals, and shows cost only from prices given on the command
line. First results: greedy 1500, MCTS 1568 ± 41, random 1218 ± 49
(1,200 ladder games); a live pair of Claude Haiku against greedy won
both games with no invalid replies (87 decisions, about 18,500 output
tokens per game). M5's remaining accept item is coverage.

Status 2026-11-18, slice 8 (variable amounts) done: `Num::Count`
indexes a count table on the source card's definition (permanents
matching a filter, domain, cards in hand or graveyard, power, life),
evaluated as the effect happens, and printed in Oracle's three styles
("where X is the number of ...", "equal to the number of ...", "for each
..."); scaled pumps, and static "gets +1/+1 for each ..." in layer 7c
(a static counting cards in hand or life refreshes the characteristics
cache on hand moves and life changes). Corpus 5,931 cards: 4,053 Pauper
(37.2%), 4,449 Modern (19.6%); 988 scenarios pass (5 new in
scenarios/m5/counts.scn), 1 skipped; fuzz 0 panics, 0 unfinished;
throughput within 1% of slice 6.

Status 2026-11-18, slice 9 (batch 3's remaining reasons) done. The
target is now the whole 95% (the user set it on 2026-11-18, with a model
budget of $100 for this push). Optional targets ("up to two target
creatures", `TargetSpec::UpTo`; one "target" word names different
objects, CR 115.3); cost changes from statics and from the spell itself
(affinity, "costs {1} less for each", CR 601.2f), counted per battlefield
source so listing options costs nothing without one; protection from a
quality other than a color (`AbilityDef::Protection`); "can't attack or
block alone"; three-way and scaled mana ("Add {G} for each Elf");
maximum hand size statics; static conditions on the source (attacking,
enchanted, equipped) and on life totals; "you may pay {2}. If you do,
..." and "... unless you pay {1}". Fuzz found that a flashback spell
could target its own card in the graveyard (fixed, CR 601.2a). Corpus
6,236 cards: 4,231 Pauper (38.9%), 4,596 Modern (20.2%); 1,007
scenarios pass (19 new in scenarios/m5/slice9.scn), 1 skipped; fuzz 0
panics, 0 unfinished; throughput within 1% of slice 8.

Status 2026-11-18, slice 10 (keyword mechanics) done, with model-author
batch 4. Keyword abilities with a parameter compile to what they stand
for: bushido, soulshift, afflict, ward (a trigger on an opponent's spell
or ability targeting it), echo (a per-object "came under your control"
flag), unearth (abilities activated from the graveyard), buyback (a
cast flag and decision, like kicker), outlast, flanking (a keyword
trigger with a new "blocked by" trigger), and toxic (poison with combat
damage). Keyword actions proliferate, explore, and amass; "Exile this
card from your graveyard" costs; channel-style hand abilities with
targets; "Activate only as a sorcery." printed. Batch 4 (500 of the
shortest remaining Pauper cards, 105 accepted, about $20) is the first
since slice 5 and its 382 unsupported reasons are the slice 11 list.
Corpus 6,599 cards: 4,587 Pauper (42.2%), 4,881 Modern (21.5%); 1,369
scenarios pass (16 new in scenarios/m5/mechanics.scn, the rest from
batch 4), 1 skipped; fuzz 0 panics, 0 unfinished; throughput 1% below
slice 8.

Status 2026-11-18, slice 11 (batch 4's reasons) done. A pool table of
static conditions (`CardPool::intern_condition`) serves conditional
"enters tapped unless ..." (`Replacement::EnterTappedUnless`), "can't
attack/block unless ..." (`AbilityDef::AttackUnless`, checked as
attackers and blockers are listed), and intervening "if" clauses
(`Condition::Static`), evaluated by `GameState::condition_now`; new
conditions: a player's life, what defending player controls, controlling
none, raid and morbid (tracked per turn), cards in hand. Triggers:
becomes tapped/untapped (a new watch bit, so the watch mask is 16 bits),
is dealt damage, deals damage to a creature/player/opponent, cast
triggers with any filter. Modal triggered abilities (the mode is chosen
as the ability goes on the stack, `Effect::Modes`) and "choose one or
both" (a third, synthesized mode whose second half sees its own
targets). Effects: switch power and toughness, a land from the hand onto
the battlefield, "doesn't untap during its controller's (next) untap
step", "target opponent or planeswalker", "enchanted creature" as a
recipient. Events no trigger can watch now skip trigger detection.
Corpus 6,863 cards: 4,850 Pauper (44.6%), 5,099 Modern (22.4%); 1,388
scenarios pass (19 new in scenarios/m5/slice11.scn), 1 skipped; fuzz 0
panics, 0 unfinished; throughput 1% below slice 8.

Status 2026-11-18, slice 12 (quoted abilities) done, with model-author
batch 5 (500 cards, 110 accepted, about $19). Granted abilities are
registered in the pool and added in layer 6 (`Modification::AddAbility`,
`Effect::GrantAbility`); while a permanent with such a static is on the
battlefield, or an effect granted one this turn, activation listing and
trigger detection look at every permanent's current abilities rather
than at definitions alone. The template author authors the quoted
ability on its own. Target filters: type disjunctions and lists
("artifact, enchantment, or land"), listed negations ("nonartifact,
nonblack"), "that was dealt damage this turn"; "target creature an
opponent controls" after any verb. Fuzz found a cast whose target stopped
being legal as the card left the hand (a power counting cards in hand):
such a cast is now undone (CR 726) and not offered again until the state
changes. Corpus 7,094 cards: 5,081 Pauper (46.7%), 5,309 Modern
(23.4%); 1,756 scenarios pass (8 new in scenarios/m5/granted.scn, the
rest with batch 5's cards), 1 skipped; fuzz 0 panics, 0 unfinished.
Throughput not measured: the machine was loaded by other work.

Status 2026-11-18, slice 13 done: convoke and improvise (creatures and
artifacts as extra payment sources, used after mana sources),
"at the beginning of the next turn's upkeep" delays, "If that creature
would die this turn, exile it instead" (`Replaces::Dies`, locked to the
target), Aura-granted restrictions ("Enchanted creature can't attack or
block."); the template author tries every matching rule rather than the
first. Corpus 7,306 cards: 5,291 Pauper (48.6%), 5,472 Modern (24.1%);
1,761 scenarios pass (5 new in scenarios/m5/slice13.scn), 1 skipped;
fuzz 0 panics, 0 unfinished. Throughput: slice 12 within 1% of slice 11;
slice 13 3% below slice 12, 5.6% below slice 8 (no new hot function in
the profile; a perf pass is due). The pass found casting and resolution
deep-copying card definitions; borrowing through a clone of the pool's
`Arc` brought throughput back to slice 8's level (+4.7%).

Status 2026-11-18, slice 14 (face-down permanents) done. A face-down
object's definition is one of two built-in face-down definitions (a
nameless colorless 2/2 creature, the second with ward {2} for disguise,
CR 708.2a) while its `card` stays the physical card, so every
characteristic lookup, copy effect, and zone change already does the
right thing; casting face down sets the spell's definition (as casting
an adventure's face does) and costs {3}; turning face up is a special
action at priority (`Choice::TurnFaceUp`, CR 116.2b) that restores the
card's definition, adds megamorph's counter, and emits a TurnedFaceUp
event for "When this creature is turned face up" triggers; manifest
turns the library's top card face down before it moves. A count of
face-down permanents keeps the check off the hot path. Corpus 7,374
cards: 5,359 Pauper (49.3%), 5,511 Modern (24.3%); 1,766 scenarios pass
(5 new in scenarios/m5/face-down.scn), 1 skipped; fuzz 0 panics, 0
unfinished; throughput within 1% of the perf pass.

Status 2026-11-18, slice 15 done, with model-author batch 6 (500 cards,
63 accepted; this list included cards blocked on keywords, about $17,
about $56 of the $100 so far). Digging through the library (`Effect::Dig`:
look at or reveal the top N, take one or all matching cards, the rest to
the bottom or the graveyard), crew (a "tap creatures with total power N"
cost; the engine chooses which), costs and effects that return or tap a
chosen permanent ("Return a land you control to its owner's hand"),
"this Vehicle" / "this Equipment" as the self noun. Corpus 7,569 cards:
5,554 Pauper (51.0%), 5,683 Modern (25.0%); 1,977 scenarios pass (6 new
in scenarios/m5/slice15.scn, the rest with batch 6's cards), 1 skipped;
fuzz 0 panics, 0 unfinished; throughput within 1% of the perf pass.

Status 2026-11-18, slice 16 done: named counter kinds (stun, with its
untap replacement; charge, oil, spore, time, and the rest; keyword
counters granting their keyword in layer 6) and "Remove a charge
counter from this artifact" costs; evoke (an alternative cost and a
built-in "sacrifice it if evoked" trigger, kept on the permanent in its
cast flags); bloodthirst (players dealt damage are tracked per turn);
adapt; connive. Corpus 7,641 cards: 5,625 Pauper (51.7%), 5,749 Modern
(25.3%); 1,985 scenarios pass (8 new in scenarios/m5/slice16.scn), 1
skipped; fuzz 0 panics, 0 unfinished; throughput within 1% of the perf
pass.

Status 2026-11-18, slice 17 done: template mismatch fixes ("another
target" kept through formatting and graveyard targets, attaching to a
created token, kicker before keywords) and model-author batch 7 (49 of
500 accepted; batches pause at about $75 of the $100 as the yield
falls). Corpus 7,728 cards: 5,709 Pauper (52.5%), 5,822 Modern (25.6%);
2,149 scenarios pass, 1 skipped; fuzz 0 panics, 0 unfinished;
throughput within 1% of the perf pass.

Status 2026-11-18, slice 18 done: casting from exile. An object's
`AltCast` says how a spell was cast (from hand, for its madness or
foretell cost, free, by suspend) or what an exiled card waits for.
"You may cast it" asks mid-resolution; a yes queues the card, and the
cast begins as the resolution finishes, before anything else. Madness
replaces the discard; suspend and foretell are special actions at
priority; suspend's upkeep trigger, rebound's delayed trigger, and
cascade's cast trigger are built-in abilities of the pool. Corpus 7,802
cards: 5,782 Pauper (53.1%), 5,886 Modern (25.9%); 2,157 scenarios pass
(8 new in scenarios/m5/exile-cast.scn), 1 skipped; fuzz 0 panics, 0
unfinished; throughput 0.8% below slice 17 and 2% below the perf pass.

Status 2026-11-18, slice 19 done: energy (a player counter, "you get
{E}{E}", "Pay {E}" costs and payments) and filters with an alternative
(`ObjFilter::or`: either side matches whole, characteristics and state;
qualifiers printed once are shared by both sides). Corpus 7,874 cards:
5,853 Pauper (53.8%), 5,955 Modern (26.2%); 2,167 scenarios pass (10 new
in scenarios/m5/slice19.scn), 1 skipped; fuzz 0 panics, 0 unfinished;
throughput 0.7% below slice 18, about 2.5% below the perf pass (a perf
pass is due).

Status 2026-11-18, slice 20 done: entwine (the synthesized all-modes
mode costs the entwine cost on top), discover (cascade with a mana value
limit, else to hand), escape (cast from the graveyard, exiling the
oldest other cards; "escapes with" counters), exploit (a keyword
trigger; "when this exploits a creature" abilities are queued by it, so
a creature that exploits itself still triggers). The exile-cast lists
moved out of `GameState` into a box. Corpus 7,906 cards: 5,886 Pauper
(54.1%), 5,988 Modern (26.4%); 2,174 scenarios pass (7 new in
scenarios/m5/slice20.scn), 1 skipped; fuzz 0 panics, 0 unfinished;
throughput 0.5% above slice 19, 2.1% below the perf pass.

Status 2026-11-18, slice 21 done: delve (graveyard cards as payment
helpers, exiled when used), modular, cumulative upkeep, exert (an
attack trigger), "target spell that targets ...", groups of targets as
one subject ("up to two target creatures each get"), and comma lists of
alternatives in filters; model-author batch 8 (56 of 500; batches end at
about $93 of the $100). Corpus 8,025 cards: 6,005 Pauper (55.2%), 6,092
Modern (26.8%); 2,362 scenarios pass, 1 skipped; fuzz 0 panics, 0
unfinished; throughput 0.5% below slice 20, 2.4% below the perf pass.

Status 2026-11-18, card-authoring agents: with the API budget spent,
Claude Code subagents author cards. Each takes 40 skipped Pauper cards,
drafts in a private directory against a frozen release binary
(`MTG_CARDS_DIR=drafts:cards` reads card files at run time and skips
unparsable ones), keeps a card only if it gates `Match` and its
scenarios pass, and reports what was missing for the rest. Those
reports drive engine fixes, after which the unsupported cards are
retried: new batches accept about 10%, retries about 45%. Four waves:
the corpus is 8,229 cards, 57.0% of Pauper; scenarios written by agents
are in scenarios/agents/.

Status 2026-11-18, later: feature agents in their own worktrees add
whole features (core, DSL, render, cards, scenarios) that are merged
into main: bite ("deals damage equal to its power to"), blocking
requirements and allowances (lure, must be blocked, blocks if able,
blocking several attackers with divided damage), and choices made as a
permanent enters or an effect resolves (chosen-color mana, "of your
choice" effects). Smaller additions: conditional and target-dependent
self cost reductions, "that much", activation limits, leaves-the-
battlefield / attacks-or-blocks / second-card-drawn triggers, main-phase
steps, "If <condition>, ..." clauses, and fixes the agents found ("that
creature" in spells, tapped-land conditions, "if you do" after a
mandatory action, enchanted-creature triggers). A per-player mana source
cache brought throughput back to the last perf pass (5.4% fewer cycles
per game). Corpus 8,431 cards: 58.7% of Pauper, 28.1% of Modern; 2,908
scenarios pass; fuzz 0 panics, 0 unfinished.

Status 2026-11-18, night: a census of the uncovered Pauper backlog
(bucketed by missing feature, with "sole blocker" counts) showed a flat
tail: about 180 cards were already expressible, and no feature unlocks
more than about 50 cards. Work since has been parallel feature agents in
worktrees, each taking two to four census buckets: conditions and
activation restrictions, same-name references, "instead" upgrades and
kicker counters, counter kinds and predefined tokens, cycling / cast /
batch enter triggers, boast / exhaust / power-up and named modes, and
self-reference wording (legendary short names, clause lists). Card agents
wrote the census's expressible cards (136 of 180 accepted). The engine
fixes from their reports: a spell's "each other creature" excludes its
targets, "if you do" after a failed condition, a sacrificed Equipment
still finds its creature, "exile then return it", and target-dependent
cost increases. A merge that scanned the battlefield on every step was
gated on a battlefield count (`turn_static_sources`); per-game
instructions are back below the pre-merge level. Pauper coverage 65.2%;
3,546 scenarios pass; fuzz clean.

Status 2026-11-19, early morning: two more waves of feature agents
(attack/block counts and conditional restrictions, Aura and Equipment
mechanics, optional actions and "this way" results, counterspell variants
and library placement, delayed and reflexive triggers with scaled counts,
ninjutsu / scavenge / dash / embalm / eternalize / backup / offspring /
bargain / saddle, automatic payment through activated mana abilities,
compound triggers, filter status words, spent-mana riders). Each merge was
checked for per-game cost by instruction count on a fixed seed: two
regressions (a per-step battlefield scan, per-set combat rule checks) were
found by bisecting merges and gated on battlefield counts
(`turn_static_sources`, `attack_rule_sources`); the engine ends level
with before the waves. Fuzz found one bug (free casts ignored additional
costs). Corpus 9,667 cards: 69.5% of Pauper, 32.4% of Modern; 3,900
scenarios pass.

Status 2026-11-19, later: two more waves of feature agents (graveyard
counts and deaths this turn, other players' step triggers and untap
restrictions, choose-a-source prevention and redirection, amounts from
characteristics and damage dealt, Equipment variants and animation,
impulse draw and library digs, removal variants and alternative costs,
heroic / valiant and counter filters; then dice / coins / votes, type and
colour changes, turn-history and cast-from conditions, triggered mana
abilities and storage lands, a choice of additional costs and multi-tap /
graveyard-exile costs, player-relative targets and punishers). Random
outcomes use the seeded game RNG; `determinize` reseeds it so search can't
see future rolls. Per-game cost by instruction count rose about 1.8% over
the fourteen merges. Corpus 10,109 cards: 75.1% of Pauper, 34.5% of
Modern; 4,367 scenarios pass.

Status 2026-11-19, evening: two final waves (scaled P/T and CDAs,
graveyard-zone triggers and library moves, combat triggers and
restrictions, snow mana and "until this leaves" exile, clash and
non-mana keyword costs, monarch / initiative / dungeons / the Ring /
speed / day-night, Role and Spawn tokens, optional and "then if"
follow-ups; then bestow and splice, cost reductions and multi-target
damage, revealed-hand knowledge kept through determinization, counters on
groups and sacrifice triggers, ability loss / protection / Slivers, and a
sweep of one-off phrasings including cast triggers, strive and
"Otherwise"). Fuzzing found two mid-event snapshot gaps (a mana-boost
color choice inside any payment; a legendary token meeting the legend
rule), both fixed with regression tests. Per-game cost rose about 2.6%
over the two waves. Corpus 10,711 cards: 80.6% of Pauper, 36.7% of
Modern; 4,982 scenarios pass.

Status 2026-11-20, overnight: three more waves of feature agents (small
keyword mechanics, overload / goad / conspire / banding / learn, mass and
per-player effects, reveal-and-branch, historic / devotion / same-name,
trigger variants, battles / Rooms / station, mana riders and blocking
allowances; then afterlife / extort / riot / living weapon / monstrosity /
jump-start / retrace / surge / spectacle / ingest / reinforce, counter
costs and kicker targets, library and hand effects with skip steps,
damage riders and excess damage, decayed / phasing / umbra armor / blight
/ cipher / manifest dread, a second one-offs sweep with {X} in activated
abilities; then casualty / teamwork / warp / ripple and "if you don't" /
turn-long delayed triggers). The keyword set grew past 64 bits
(`KeywordSet([u64; 2])`, `Characteristics` 80 bytes), `CastInfo` grew to
32 bits after two flags shared a bit, and three object marks were packed
into one byte to keep `GameObject` at 136. Per-game cost by instruction
count rose about 2% over the three waves. Corpus 11,347 cards: 86.3% of
Pauper, 38.9% of Modern; 5,578 scenarios pass.

Then a last small wave (encore / awaken / enlist / detain / storm /
replicate / assist / dredge; turning permanents face up or down and
looking at face-down creatures; entered-this-turn conditions, "that
player may pay", second-spell cost reductions). Corpus 11,423 cards:
87.0% of Pauper, 31.0% of Standard, 39.1% of Modern; 5,665 scenarios
pass; per-game cost flat.

Status 2026-11-20, later: the first wave under the efficiency review
(M5 above). The template author, run over Standard and Modern for the
first time, wrote 1,452 cards with no model. Eight feature agents then
ran with a partition of primitives: sagas / classes / cases; the prepare
layout and modal double-faced cards; plot / sneak / spree / gift /
freerunning; earthbend / waterbend / firebending / double; max speed /
station levels / empower Jace / behold / vivid / mobilize / repartee /
mayhem; converge / collect evidence / rooms / manifest dread / suspect /
blight / craft, with an optional additional cost; graft / vanishing /
multikicker / sunburst / transmute / daybound / disturb / soulbond; and a
catch-up of the template author to the card language, which wrote about
1,100 more cards. The seven feature branches added 498 cards. Merging
found three places where two branches had taken the same free bit (an
object mark, and `CastInfo` flags twice); a test now fails if two
`CastInfo` flags overlap. One primitive was still built twice: behold's
"you may behold" and the optional additional cost for collect evidence
and blight are separate paths. Open from the agents' reports: template
cards written before the catch-up may read "it" as the source where the
text means another object (the gate cannot tell); several new mechanics
have the engine choose where the player should. Per-game throughput fell
about 2.8% (mono-red mirror, pinned best of five). Coverage: 88.9% of
Pauper, 46.6% of Standard, 52.5% of Modern; gate 14,479 match; 6,010
scenarios pass.

Status 2026-11-20, evening: card agents and a second feature wave. A
matched trial of 40 uncovered Standard cards had an Opus card agent
accept 18 for 192k tokens and a Sonnet agent 11 for 200k; with Opus at
twice the price per token the cost per accepted card is about equal, so
all agents stay on Opus. Twenty batches of 40 Standard cards accepted
214 (about 27%, 18k tokens per accepted card); their `unsupported`
reasons chose the second wave's features: "triggers only once each
turn" (34 cards), back-references to a group ("those creatures",
"them"; 11), copying spells, tokens with exceptions, and abilities (56),
and two agents on renderer wording near-misses (76). The template author
then wrote 28 more. Agents also found forms that pass the gate with the
wrong meaning: `it` in a spell bound to the spell and not its target, a
modal spell compiled as a spell with one effect, a lost target on Fiery
Justice, chosen-type mana restrictions that never matched, and spell
copies of buyback or Adventure spells leaving the stack to hand or
exile. All are fixed. Two accepted cards broke the format/parse round
trip, which was not run before their commit; the whole test suite is now
run before every card commit. Open: a count in an ability granted to
another permanent reads the wrong card (Galuf's Final Act, Food Fight);
X in a permanent's enters trigger is 0 (Morlun is held back for it); a
scenario cannot choose a mode for a triggered or activated ability.
Coverage: 89.1% of Pauper, 53.7% of Standard, 54.5% of Modern; gate
14,926 match; 6,751 scenarios pass; random-deck fuzz clean over 30,000
games. The bench was not run.

Status 2026-11-21: the third wave. Ten more card batches accepted 112 of
400 Standard cards (28%), their scenarios now checking amounts and
targets. Seven feature agents, partitioned: land entry conditions,
additional land plays, opening-hand cards, hexproof from, and
player-level statics (84 cards); job select / harmonize / endure /
web-slinging / forage / impending (42); recruit / increment / storied /
airbend / fathomless descent / paradigm / cloak / pawprint modes (42);
commit a crime, finality counters, additional combat phases, extra
turns, counter-placement and damage-batch triggers, "the second time
this ability has resolved" (81); effects on the top of a library,
playing from it, discard-then-draw, granted flashback (117); renderer
wording near-misses (123); and the open bug list from the second wave.
Bugs fixed that changed cards already accepted: counts in granted
abilities read the granting card; X in a permanent's enters trigger is
the spell's X (Gadwick, Spiteful Banditry, Ajani's Anguish, and Dune
Drifter had run with 0); modal activated abilities always took the first
mode; graveyard abilities never paid a "sacrifice a ..." cost; "with
mana value X" on a group restricted nothing; a mode number above 7 was
truncated; an optional counter removal fired "when you do" with no
counter; greatest-mana-value and devotion counts read 0 in statics.
Scenarios can now choose the mode of a triggered or activated ability.
Merging found one more shared bit (two branches' `DefFlags`) and one
primitive built twice ("its mana value"; one version kept). Open: a
declined "up to N" target skips every later target
(`scenarios/m5/declined-up-to.scn`, skipped); a choose-two pair whose
modes share a target is not offered with one creature (Brigid's
Command); finality's exile is not offered as a replacement choice;
automatic payment may let a mana ability with a blight, evidence, or
behold cost through unpaid (unchecked); many counts still read 0 in a
static ability while the gate matches. Per-game throughput fell 4.0%
this wave (mono-red mirror, pinned best of five: 3,678 to 3,531
games/s). Coverage: 89.6% of Pauper, 60.3% of Standard, 57.1% of Modern;
gate 15,519 match; 7,556 scenarios pass; random-deck fuzz clean.

Status 2026-11-21, later: the fourth wave. Open issues now live in
`KNOWN-ISSUES.md` (wrong behaviour in accepted cards; forms that pass
the gate with the wrong meaning; missing features by cards reported),
which agents read, prune, and extend. Ten card batches accepted 96 of
400 (24%, down from 28%: the misses share few reasons now). Six feature
agents: the open bugs (declined "up to N" targets keep a slot; `it`
after a target in a trigger means the target, which corrected six
accepted cards; several wrong-meaning forms are compile errors now);
batched and new triggers, "triggers an additional time", tapped and
attacking (74 cards); replacement effects, "spell or permanent"
targets, end the turn, exchange control (54); "until your next turn"
and "for as long as" durations, free casts as an effect, keywords given
to spells (47); counts, joined conditions, and non-mana costs (80);
wording (36). The fuzz, run with a debug build for the first time,
found five older faults the release fuzz had not: a stale cache on a
draw-count static and on a token in a graveyard, phasing and unbestow
not recounting the board's sources, and a missing snapshot before a
spell copies a legendary creature. Debug builds now fail by name if the
layer pass is re-entered (the cause of two stack overflows). Per-game
throughput fell about 2% (3,615 to 3,560 games/s). Coverage: 89.8% of
Pauper, 65.6% of Standard, 58.8% of Modern; gate 15,915 match; 8,209
scenarios pass; fuzz clean in release and debug builds.

Status 2026-11-22: the fifth wave. Twelve card batches accepted 116 of
480: 32% of fresh Standard cards, 17% of Pauper cards (Pauper's tail had
not been through card agents before). Eight feature agents, each given
the still-uncovered cards whose earlier report named its area: missing
keywords and layouts (fading, annihilator, rampage, battle cry,
training, melee, dethrone, myriad, For Mirrodin!, level up, prototype,
blitz, forecast, split second, recover, escalate, prowl, miracle,
emerge; 140 cards); counts, conditions, and statics (71); wording (67);
named legendary tokens, X/X tokens, token copies with a count, giving
control to an opponent (47); modal heads, the Sieges, searching library
and/or graveyard (43); triggers, kept mana, other permanents entering
with counters (38); cards exiled with a permanent, cards you own in
exile, any permanent becoming a copy for a duration (23); and the open
bugs (14). The bug agent found that mass removal moved permanents one at
a time (a Wrath with three creatures gave a death-counting trigger two),
that mana value was ignored when choosing cards outside the battlefield,
and that a player gaining shroud or hexproof gained nothing; all fixed,
with "one or more" triggers now grouped by effect and "triggers an
additional time" looking back. Fixed on main: a static's condition on
power that gates an ability read the power before pump effects (a second
layer pass, taken only when such a condition is on the battlefield);
"put a stun counter on each of them" after a tap put none. A ward cost
that is a sacrifice was never enforced and is a compile error now (two
cards removed). The fuzz found emerge offering a cast it could not pay
for; the fuzz script had been hiding panicking runs behind a line limit.
Per-game throughput fell 3.4% (3,498 to 3,379 games/s), about 12% over
five waves, still not bisected. Coverage: 91.0% of Pauper, 70.7% of
Standard, 61.1% of Modern; gate 16,471 match; 9,087 scenarios pass; fuzz
clean in release and debug builds.

Status 2026-11-22: the sixth wave. Before it, binaries built at each
wave boundary put the throughput drop at 7.5% over five waves (about 2%
a wave, not the 12% the per-wave figures summed to), spread across the
hot paths with no single cause; a feature agent given only that
recovered it by profiling (a flag for cards with no alternative cast, a
slot-indexed characteristics cache, walking only the set keyword bits,
cheaper clones), with identical game outcomes on every seed compared.
Measured at the end with nothing else running: 3,770 games/s before the
first wave, 3,488 after the fifth, 3,685 now. Start-up had doubled
because sorting the parsed corpus moved whole cards; it sorts positions
now. Twelve card batches accepted 124 of 480: 34% of fresh Standard
cards, 14.5% of Pauper cards. Nine other feature agents: template drafts
that failed to parse (filter phrases rewritten into the card language,
filters comparing a characteristic with a count; 130 cards); keywords
(devour, amplify, tribute, haunt, reconfigure, cleave, champion, sweep,
grandeur, parley, voting, read ahead; 76); wording (49); counts and
statics (kicker with a non-mana cost, "Otherwise" after a conditional
static, damage assigned by toughness; 40); tokens, copies, and counters
(processors, "you may cast the copy", an X/X token's size as a copiable
value; 39); triggers and replacements (life loss as a replaceable
event; 38); layouts (aftermath, fuse, flip, meld; 34; mutate not
built); player choices (Curses, "choose one or more" heads, card names;
33); and the open bugs (12 cards, ward with a sacrifice cost, four
scenario-runner gaps). The bug agent found that "that creature" after a
target in an enters, attack, or cast trigger meant the source: about 28
accepted cards did the wrong thing and are right now without a file
change. Also fixed in accepted cards: a discard in the cost of a
graveyard ability was never paid; a card with no mana cost could be
cast from the hand for nothing; an edict ignored "other than enchanted
creature"; a delayed "return those cards" returned nothing. The template
author then wrote 24 cards (seven it offered were left out as wrong or
untestable). Coverage: 92.5% of Pauper, 74.7% of Standard, 63.6% of
Modern; gate 17,070 match; 10,120 scenarios pass; fuzz clean in release
and debug builds. Pauper needs 273 more cards for 95%; its card batches
yield less each wave (17%, then 14.5%), so the features its reports name
matter more than further batches.

Status 2026-11-22, later: the seventh wave, run to a cheaper procedure
after a review of the sixth (list and prompt generators in
`scripts/coverage/`, batch lists screened, six feature agents with a
30-card floor, agents keeping notes files and leaving shared files
alone, branches merged in turn and verified once, no Pauper card
batches). Agents used about 3.95M tokens against 7.4M for the sixth
wave. Four Standard card batches accepted 50 of 138; two ran on Opus
(26 of 70, 415k tokens) and two on Sonnet (24 of 68, 374k), so card
batches run on Sonnet from here. Six feature agents: the template author
and its phrases (118 cards; every wrong-meaning form then listed is
bound or rejected, and the author skips what had to be dropped by
hand); zones (112); mana (40; restricted mana kept per unit in the
pool, riders, mana-spent counts); counters and costs (40; 38 counter
kinds, tiered, pitch costs); transform (33); and rules text (66;
commander text in a game with no commanders, abilities any player may
activate, pack tactics). The template author then wrote 17 cards, all
accepted. Fixed in accepted cards: a dies trigger dealing "damage equal
to its power" dealt none; Loyal Cathar's return did not follow an exile;
a delayed trigger made by a copy. The fuzz afterwards found four older
engine bugs, each fixed with a scenario: an X cost counting the mana of
a source it also taps (Treasure Vault); "when enchanted creature leaves
the battlefield" firing for every creature, which beside a sacrifice
outlet never ended and held the fuzz for an hour and a half; evoke,
dash, warp, impending, sneak, and web-slinging offered without the
taxes the payment charged; and the legend rule arising from "becomes a
copy" with no snapshot. Since then a turn in which 1,000 spells and
abilities resolve is a draw (CR 104.4b; a loop a player could leave
draws too, the engine having no shortcuts), the baseline agents stop any
one ability at 50 activations a turn, and the fuzz scripts kill and
report a run that outlasts its limit. A debug `cargo test` overflowed
the test-thread stack loading the corpus; `.cargo/config.toml` gives it
16 MB. Coverage: 93.2% of Pauper, 76.8% of Standard, 65.5% of Modern;
gate 17,535 match; 10,858 scenarios pass; fuzz clean in release and
debug builds; 3,660 games/s (3,724 for the pre-first-wave binary in the
same run). Pauper needs 197 more cards for 95%.

Status 2026-11-23: the eighth wave, and Pauper at 95% (10,337 of
10,881 cards), the first M5 coverage target, with the acceptance bar
unchanged. Every agent worked its Pauper lines first. Eight feature
agents on Opus (about 3.6M tokens): graveyard and exile (69 cards;
graveyard casts, linked chosen exile, "can't be the targets" for cards
in graveyards); the template author (49); wording near-misses and wrong
bindings from earlier reports (42, 31 of them Pauper); transform and
mana (42; restricted mana by ability kind and spell property, Cavern of
Souls, mana abilities from the hand); counters and costs (37;
reveal-from-hand costs, {Q}, "remove X counters"); library (23; dig
splits, hand reveals); rules text (21); triggers (18). Eight Sonnet
card batches over the 253 Pauper cards no batch had tried accepted 59
(23%, against the 14.5% that stopped Pauper batches two waves ago:
those were retries of hard cards, these were fresh), and two more
retried 72 of their misses after the merges for 7. The template author
then wrote 12. About 5.3M agent tokens in all. Fixed in accepted cards:
an unearthed creature that left the battlefield was not exiled; an
emblem's triggered abilities never triggered; "a card of that color"
in a hand reveal matched nothing; a mana-value filter in a mana
restriction was ignored; a kicker check in a cast trigger read the
wrong spell; and a filter `named "X"` stood for no card when X was
compiled later, so Power Plant Worker's bonus never came (the pool now
reserves the later card's slot). Two branches built "Exile this card
from your hand" as a cost; they share one field. The fuzz found two
more faults, both fixed with scenarios: a face cast from exile did not
record where it was cast from, so restricted mana was offered and then
refused; and a static whose subject depends on being tapped (Saryth,
the Viper's Fang) was not re-read when a permanent tapped. Coverage:
95.0% of Pauper, 77.8% of Standard, 66.9% of Modern; gate 17,909 match;
11,521 scenarios pass in release and debug builds; fuzz clean in both;
3,661 games/s (3,778 for the pre-first-wave binary in the same run).
Standard is the next target: no Standard card is left untried, so it
moves by features and by retries of the cards its reports name.

Status 2026-11-23, later: the ninth wave, the first aimed at Standard.
No Standard card was left untried, so ten Sonnet batches retried 360
cards with old reports, each with its report as a hint: 22 accepted
(6%) for about 1.8M tokens. That does not pay and is recorded so in the
procedure; what is left in Standard needs a rule of its own per card or
small group. Six feature agents on Opus (about 3.0M tokens): the
template author (166 cards, almost all Modern: activated costs the
language had and the author skipped, `exert:` with targets, flickers);
zones (52; reveal lands, counted searches, partial hand reveals,
opening-hand reveals); triggers (40; "until end of combat", "the damage
prevented this way"); mana and costs (35; attack and block taxes,
Doubling Season, storage lands); rules text (35; changing a target,
"any player may", "becomes blocked"); wording (30). The template author
then wrote 6. The wording, zones, triggers and template agents were
also given the wrong-meaning forms in KNOWN-ISSUES.md: the seventh
wave's list is gone and most of the eighth's, each bound correctly or
made a compile error. Fixed in accepted cards: "token" was ignored in a
static's condition (Druid of the Spade had its bonus with no token); a
delayed trigger about a player did nothing; a mana ability removing X
counters took X as 0; a prevention's follow-up saw the whole damage;
"Cycling—Sacrifice a land" sacrificed nothing. Two pairs of branches
built the same form again (a no-duration grant; a counted search) and
were joined by hand. The fuzz was clean at the first run. Coverage:
95.3% of Pauper, 79.4% of Standard (4,099 of 5,164), 68.5% of Modern;
gate 18,288 match; 12,074 scenarios pass in release and debug builds;
3,598 games/s against 3,791 for the pre-first-wave binary in the same
run, 5% lower (3% after the eighth wave): due a profiling pass.

Status 2026-11-23, last of the usage period: the tenth wave, a small
one. A keyword census of the 1,065 uncovered Standard cards' latest
reports named conditions and counts, renderer near-misses, and
permissions to cast or play as the largest groups; three Opus agents
took those (counts and conditions 21 cards; permissions 9, Omniscience
among them; wording 7, with five more wrong-meaning forms bound
correctly, Through the Breach's among them), and three narrower ones
followed, one feature each: a granted ability that names the Equipment
granting it (9; Blazing Torch), ward with any cost (7; Emrakul, the
Exigent Doom), and choices about other players (13; Vines of Vastwood,
the Flagbearer rule, "controlled by the same player"). About 250k
tokens an agent, 2.0M in all with the profiling agent. That agent found
that waves seven to nine had added no instructions (callgrind counts
flat since before the first wave): the 5% loss was cache misses and
branch mispredicts from hot functions carrying more rarely used code.
It cut allocations and instructions on the paths every game runs (17%
fewer on the mono-red mirror), and the mirror is now 4,216 games/s
against 3,812 for the pre-first-wave binary in the same run. The fuzz
found three older faults, fixed with scenarios: a spree spell cast free
was offered with no mode payable; an Aura that enchants only a tapped
creature stayed on after it untapped; a Saga whose last chapter was
removed for want of a target was sacrificed without the state-based
check being marked. Coverage: 95.5% of Pauper, 80.2% of Standard
(4,142 of 5,164), 68.8% of Modern; gate 18,354 match; 12,223 scenarios
pass in release and debug builds; fuzz clean in both. Afterwards, with
what was left of the period: one more narrow agent (conditions on a
spell's X, "proliferate X times"; 8 cards) and a fix for two copies of
a granted triggered ability, which triggered once (two Snake Umbras):
Standard 4,143, gate 18,362, 12,247 scenarios, fuzz clean.

Status 2026-11-23, after a usage reset: two refactorings, then the
eleventh wave. A review of the code named the cost of ten waves of
narrow additions: each feature written in six places, families of
near-duplicate variants, twelve hand-rolled ways to offer a cast, and
caches invalidated by hand. Two no-behaviour-change agents took the
first steps. One gave every way of casting a single cost function for
offer and payment and a single way to begin a cast
(`engine/casting/ways.rs`, `engine/cast_way.rs`), finding about ten
casts that were offered and could not be paid. The other replaced the
per-event "this turn" conditions with one tally (`StaticCondition` 133
to 96 variants, `TurnLog` 25 fields to 3), with no card file changed.
The per-wave fuzz plays ten deck pairs, about 3% of the corpus, which
is why every wave met old faults; a sweep of 400 pairs on the debug
build found faults in 23, all fixed (stale caches, state-based checks
not marked, mid-event questions with no snapshot), and random decks no
longer draw the engine's internal definitions. The sweep is now part of
every wave's verification. Then fourteen narrow Opus agents, one
feature each with its cards named (about 4.5M tokens; 5.4M with the
refactorings): the template author (133 cards, and its regexes compiled
once: a three-format run in under a minute, from twenty), rule statics
(33), redirection and prevention (29), piles and named choices (22),
search variants (20), player groups (20), legend wording (16), copy
exceptions (16), hideaway and companion (14), battles (11), ability
grants (9), zone grants (9), face-down exile (8), "if you cast it"
(7). Two branches built overlapping forms once (hiding an exiled card)
and one was sent back to unify them. Coverage: 95.6% of Pauper, 81.8%
of Standard (4,224 of 5,164), 70.3% of Modern; gate 18,707 match;
12,852 scenarios pass in release and debug builds; fuzz and sweep
clean; 3,926 games/s (3,817 for the pre-first-wave binary in the same
run; 4,250 before this period: due another profiling pass).

Status 2026-11-24, the twelfth wave: seventeen Opus agents from a
verified main (about 5.5M tokens). Fourteen built one feature each
from what the eleventh wave's branches had left, with their cards
named: the template author (55 cards), wording near-misses (21), hand
conditions (17), copies of cards that aren't permanents (16), piles
and card names (16), search leftovers (15), bans and cost changes on
activated abilities (14), prevention follow-ups (14), the top of the
library as state (14), any-mana riders on play permissions (11),
grants outside the battlefield (11), per-player choices (11),
Equipment follow-ups (8), face-down exile (7), compleated (2). A
bug-fix agent took the open faults in accepted cards (a granted static
not applied, "can't attack alone" offered, evoke timing, a mana-source
choice that made payable casts unpayable, and others; two entries
turned out to be the rules). A profiling agent measured the previous
period merge by merge and took back 8.2% of a mirror game's
instructions and 36% of a random-deck game's: one linked exile had
made every action snapshot the whole state. Seven of the last eight
merges conflicted, each in a few lines; two branches took the same
`DefFlags` bit, of which one is now free. The sweep after the merges
failed in 12 of 400 pairs, from five faults: two were the wave's own
(the perf branch's battlefield view against the library-top cache key;
a granted static that reads tapped state), three were old and met by
new decks (an attack tax payable only with the attacker's own mana,
harmonize's tapped creature counted as mana, a destruction replaced by
umbra armor not counted as an action). After the fixes the release and
debug fuzz are clean and the sweep is clean in 399 pairs; the last is
one 94-turn game that the debug build does not finish in five minutes
and the release build plays in a second (which debug check is slow is
not found). Coverage: 95.8% of Pauper, 82.6% of Standard (4,267 of
5,164), 71.3% of Modern (16,197 of 22,718); 19,327 card files, gate
18,938 match; 13,339 scenarios pass in release and debug builds; 4,159
games/s on the mono-red mirror (3,921 at the wave's start, 4,265 at
the earlier peak), random decks 613 a core from 529.

Status 2026-11-25, the thirteenth wave: twenty Opus agents from a
partition made by reading the notes on all 892 uncovered Standard
cards, so every list was Standard first. Before launch `DefFlags`
became a u64 and `GameObject::marks` a u16 (`skip_untap` folded into
it, so the object stays 136 bytes) and each agent was given its own
bits; fourteen agents started at once and six as disk space freed (a
build tree is 8 to 10 GB). 467 cards by the gate (484 card files
with tokens; the agents' own counts overlap): the template author 133 (flavor
words before a dash, and an index of accepted cards' lines that writes
any card printing the same line, 17 of them Standard), wording 38,
put and return 29, counts 28, spell grants 25, set mechanics 25,
crossover-set mechanics 24, costs and mana 22, turn tallies 20,
conditions on "it" 20, relative filters 20, dig variants 19, copies
and becomes 16, transform and phases 16, players 15, casting from
exile 12, triggers 10, linked exile 6, graveyard permissions 6, and a
bug-fix agent 3 cards and thirteen faults. Most agents left more than
half their list: what remains in Standard needs a rule a card. Two
pairs of agents built the same thing ("three times that many tokens";
"no maximum hand size for the rest of the game") and two cards were
written twice. A debug-only panic from before the wave (a regeneration
shield spent on an indestructible creature) failed every agent's debug
test run and was fixed twice; the lead's test runs had been release
only and now include a debug run. Sixteen of twenty merges conflicted,
all keep-both except the last two (21 and 6 hunks); a word-level
three-way merge resolves SYNTAX.md's long table lines. The first
verification found two faults, both old: a legend that the legend rule
and another state-based action remove at once was moved twice, and a
"tap another artifact" cost was offered with the artifact whose
activated mana ability the cost's mana needed. After the fixes:
release and debug tests, 14,234 scenarios in both builds, both fuzzes
and all 400 sweep pairs are clean. Coverage: 96.0% of Pauper (10,441
of 10,881), 89.2% of Standard (4,608 of 5,164), 73.3% of Modern
(16,660 of 22,718); 19,811 card files, gate 19,405 match. Throughput
fell: 3,967 games/s on the mono-red mirror against 4,148 at the wave's
start, and about 15% a decision on random decks; not profiled.

Status 2026-11-25, the fourteenth wave: seventeen Opus agents, each
given one group of the thirteenth wave's "left" list in
KNOWN-ISSUES.md as its card list, plus a profiling agent and a bug-fix
agent. 282 cards by the gate (286 card files): the template author 83
(its line index now swaps colors, types, subtypes, keywords and
counter kinds one to one), event triggers 32, mana 21, targets and
filters 19, wording 18, players and turns 18, counts and tallies 16,
attack and delayed triggers 16, digs 15, put and other effects 13,
casting from exile and graveyards 12, linked exile 12, conditions 11,
copies and names 11, costs 7, bugs 1. The profiling agent measured the
thirteenth wave merge by merge in instructions per game: it had cost
the mirror 2.5%, two merges most of it (a red-mana loop at every step
end, a characteristics bump on every first damage), and random decks
far more through checks that were on for every game because a pool
flag is set by any card in the corpus; after its changes the mirror
runs 2.0% fewer instructions than after the thirteenth wave (0.5% more
than before it) and random:3 v random:4 29.7% fewer. The bug-fix agent
collapsed the two duplicates the thirteenth wave left and made the
compiler refuse the wrong-meaning forms it had recorded. Three merges
needed more than keep-both: a mana rider giving a spell haste, which
one branch built while another made the compiler refuse it; "those
creatures" in a delayed trigger, given two meanings by two branches;
and a card on the removed duplicate spelling. Three cards were written
by two agents (my assignment lists overlapped). The verification after
the merges was clean at the first run: release and debug tests, 14,788
scenarios in both builds, both fuzzes, all 400 sweep pairs. Coverage:
96.1% of Pauper (10,456 of 10,881), 91.8% of Standard (4,742 of
5,164), 74.6% of Modern (16,938 of 22,718); 20,097 card files, gate
19,687 match. Throughput: 4,037 games/s on the mono-red mirror (3,985
after the thirteenth wave, 4,158 before it); random decks 680 a core.

Status 2026-11-25, the fifteenth wave: card batches again, on cards no
agent had tried. Modern had 5,770 uncovered cards and reports for 513
of them, so 32 Sonnet agents took about 1,230 never-tried cards (127
Pauper and Standard, the rest Modern) against frozen binaries: 385
accepted (31%; the Pauper and Standard leftovers 14 of 127, the Modern
batches 10 to 19 of 40), at roughly a third of a feature agent's cost
a card. Six were held back at integration (three gate mismatches,
three format round trips) and fixed by a wording agent. A fifth of the
cards tried were wording near-misses (the language says the card, the
renderer prints it slightly wrong) and thirty lines reported a form
that gates Match and does the wrong thing, so a second phase ran
while the last batches finished: five Opus wording agents on the
near-miss lines (143 cards, 114 left), a bug-fix agent on the
wrong-meaning lines (thirteen faults: shield counters did nothing, "as
long as defending player controls" never held, a granted attack
restriction was not enforced, pronouns after puts and attack
triggers), the template author (62 cards after seven the batches had
also written; its line index now checks every candidate statement),
and a profiling agent (the fourteenth wave had cost the mirror 1.3%,
most of it one per-target check; 1.7% fewer instructions on the mirror
and 6.0% on frozen random decks, snapshots halved again). The wording
agents fixed a dozen more engine faults on the way (a kicker's X never
asked, a second "costs less if" line dropped, a block rule compared
with an unfilled count). The sweep after the merges failed in two
pairs, both old: a life condition inside "and" did not refresh the
characteristics cache, and a spree spell's mode list judged plain mana
sources only and then offered every mode. After the fixes: release
and debug tests, 16,008 scenarios in both builds, both fuzzes and all
400 sweep pairs are clean. Coverage: 96.3% of Pauper (10,476 of
10,881), 92.0% of Standard (4,752 of 5,164), 77.1% of Modern (17,524
of 22,718); 20,720 card files, gate 20,282 match. Throughput: 4,120
games/s on the mono-red mirror (4,046 at the wave's start).

Status 2026-11-25, the sixteenth wave: card batches and feature
agents together. 32 Sonnet agents took 1,280 more never-tried Modern
cards: 400 accepted (31%, 6 to 18 a batch); four were held back at
integration (two wrong meanings, two format round trips), one of them
fixed and added later. Eight Opus agents worked from the fifteenth
wave's missing-rule list: trigger events (keyword actions, damage by
a filtered source, becoming a target, attacks on you; 61 cards),
player effects ("your life total becomes N", "you win the game",
graveyard locks, cast bans; 42), conditions and tallies (the Theros
Gods' "isn't a creature", life lost with an amount; 36), targets and
filters (31), costs (21), counts (13), the template author (99
written, 91 after eight the batches also wrote; it now recombines one
accepted line's trigger with another's effect), and a profiling agent
(four changes, 5.1% fewer instructions per decision on frozen random
decks, the mirror flat). Four wording agents took 177 near-miss lines
from the first 23 batches and added 111 cards; a bug-fix agent took
the wrong-meaning lines (17 faults fixed, five forms now refused by
the compiler). The wording and bug-fix agents found a dozen engine
faults behind forms that gated Match (a "when you cast this spell"
trigger saw X as 0, a planeswalker that became a creature stopped
being a planeswalker, an alternative cost of life and several
permanents paid the life once a permanent, Guilty Conscience dealt
its damage to the wrong object). Two pairs of branches built the same
form under two names and three merges changed the wording of cards
the branch had not seen; each was settled at the merge. The sweep
after the merges failed in seven of 400 pairs, five faults: a spell
that makes permanents legendary (Leyline of Singularity), a
replacement created as a spell resolves meeting a static one, and a
dredge card discarded and drawn over by one effect each asked a
question with no snapshot; a count of untapped permanents did not
refresh as permanents tapped; a card cast as an ability resolved was
screened with that ability as its target. After the fixes: release
and debug tests (109), 17,634 scenarios in both builds, both fuzzes
and all 400 sweep pairs are clean. Coverage: 96.4% of Pauper (10,485
of 10,881), 92.1% of Standard (4,755 of 5,164), 80.7% of Modern
(18,323 of 22,718); 21,552 card files, gate 21,082 match. Throughput:
4,050 games/s on the mono-red mirror (4,065 at the wave's start).

Status 2026-11-26, the seventeenth wave: a short one, sized to the last
few points of a week's allowance. The template author wrote 22 Modern
cards. Twelve Sonnet agents took 467 never-tried Modern cards: 158
accepted (34%, 7 to 20 a batch); two needed a correction at integration
(Mutavault's "with all creature types" did not parse back; Ugin's
Insight). Three Opus wording agents with 90 near-miss lines and about
280k tokens each added 33 cards and reached about 50 lines: a renderer
change costs a rebuild and a full gate, so a short wording branch does
little, and the batches gave five times the cards for the same tokens.
No feature, bug-fix or profiling agent ran; the engine bugs and
wrong-meaning forms the batches reported are in KNOWN-ISSUES, not
fixed. Verification was clean at the first run: release and debug
tests (109), 18,034 scenarios in both builds, both fuzzes and all 400
sweep pairs. Coverage: 96.6% of Pauper (10,507 of 10,881), 92.1% of
Standard (4,756 of 5,164), 81.5% of Modern (18,525 of 22,718); gate
21,293 match. Throughput: 4,024 games/s on the mono-red mirror (4,002
for the wave's starting binary in the same run).

Status 2026-11-27, the eighteenth wave: Standard only, and the target
for Standard is now every card, not 95%. The template author had
nothing waiting and all but four of the 408 open Standard cards had
been tried, so the wave was feature agents alone: the 408 cards were
read and split into eighteen groups by the kind of rule each lacks
(counters, transform, costs, "this way" results, ...), one Opus agent
a group, each card on one list, with a bug-fix agent on KNOWN-ISSUES
sections 1 and 2 and a profiling agent. Twenty agents building and
testing at once ran the 28 GB machine out of memory: the kernel killed
the lead's process twice, and the agents were resumed from their
worktrees, the second time three at a time and only to commit and
write their notes. The branches added 282 Standard cards (11 to 22
each); the bug-fix branch closed seventeen entries. Five pairs of
branches had built the same form, each found at merge. Because the
agents had been told to leave `cargo test` to the lead, twelve cards
failed the format round trip after the merges; one agent fixed them.
Verification after that: release and debug tests (114), 18,880
scenarios in both builds, both fuzzes and all 400 sweep pairs clean at
the first run. Coverage: 96.7% of Pauper (10,520 of 10,881), 97.6% of
Standard (5,038 of 5,164), 82.8% of Modern (18,816 of 22,718); gate
21,584 match. The 126 Standard cards left are listed with what each
needs in KNOWN-ISSUES section 3. Throughput, quiet machine, pinned,
best of five: 3,901 games/s on the mono-red mirror (3,938 for the
wave's starting binary in the same run); the frozen random decks 711
games/s a core (684).

Status 2026-11-27, the nineteenth wave: the 126 Standard cards left,
split six ways by kind of rule, one Opus agent a list, six being what
the machine holds (four build jobs each, release tests and one debug
scenario run in the agent, everything heavier once by the lead). Each
branch was merged as it came back. The six added 58 cards (6 to 12
each). Two forms were built twice again (an effect named `Repeat` in
two branches, one renamed `RepeatEach`; "put that card from graveyard
into hand"), both found at merge; this time no card failed the round
trip, the agents having run that test themselves. Verification:
release and debug tests (114), 19,068 scenarios in both builds, both
fuzzes clean, 399 of 400 sweep pairs clean; the other timed out on one
game that takes seconds, an older fault the wave did not cause
(KNOWN-ISSUES section 4). Coverage: 96.7% of Pauper (10,521 of
10,881), 98.7% of Standard (5,096 of 5,164), 83.1% of Modern (18,874
of 22,718); gate 21,642 match. The 68 Standard cards left are listed
in KNOWN-ISSUES section 3. Throughput: 3,868 games/s on the mono-red
mirror (3,943 for the eighteenth wave's starting binary in the same
run); the frozen random decks 744 games/s a core (704).

Status 2026-11-28, the twentieth wave: the 68 Standard cards left,
split six ways again, same limits, each card taken one at a time,
cheapest first. The six added 32 cards (4 to 7 each). No form was
built twice. Three branches each added a `TurnEvent` and each set
`COUNT` to 47; it is 49. One branch found that an ability granting
more than one ability lost every grant after the first, and fixed it
for granted abilities (the other nested builders are unchecked:
KNOWN-ISSUES section 1). Verification: release and debug tests (114),
19,188 scenarios in both builds, both fuzzes and all 400 sweep pairs
clean. Coverage: 96.7% of Pauper, 99.3% of Standard (5,128 of 5,164),
83.2% of Modern; gate 21,674 match. The 36 Standard cards left are in
KNOWN-ISSUES section 3 by the mechanism each needs: eight shared
mechanisms cover 22, and 14 need one of their own. Throughput: 3,950
games/s on the mono-red mirror (3,960 for the eighteenth wave's
starting binary in the same run); the frozen random decks 711 games/s
a core (676).

Status 2026-11-28, the twenty-first wave: the 36 Standard cards left,
six agents again, each given mechanisms to build instead of a list to
sweep (durations, per-player choices and batched exile triggers,
copies, tallies and mana statics, target groups, digs and new kinds of
permanent). The six added 27 cards (3 to 5 each); one finished its
whole list, meld and the Equipment planeswalker among it. Agents also
closed the twentieth wave's open compiler question (every nested
ability builder now goes through `Compiler::nested`; no corpus card
compiled differently) and fixed five engine faults met on the way.
Verification: release and debug tests (116), 19,368 scenarios in both
builds, both fuzzes clean, 399 of 400 sweep pairs clean; the other is
a debug assertion (a choice between two replacement effects asked
without a snapshot) that the previous wave's binary also hits on the
same decks, so older than the wave (KNOWN-ISSUES section 1). Coverage:
96.7% of Pauper, 99.8% of Standard (5,155 of 5,164), 83.3% of Modern
(18,933 of 22,718); gate 21,701 match. The nine Standard cards left
are in KNOWN-ISSUES section 3. Throughput: 3,858 games/s on the
mono-red mirror against 4,026 for the eighteenth wave's starting
binary in the same run, 4% down and not yet attributed; the frozen
random decks level (696 against 698 games/s a core).

Status 2026-11-28, the twenty-second wave: Standard is complete, 5,164
of 5,164. Four agents took the nine cards left by mechanism (a counted
colored cost reduction, an Aura-attached trigger and duration, crafted
abilities; per-player targets and a lasting change into Treasure; one
target per card type and X in a disguise cost; one accessor for an
object's mana value, `GameState::mana_value`, which also gave melded
and transformed permanents their right mana values), a fifth traced
the two faults earlier sweeps had found (a shield counter not counted
by the snapshot gate; a quartic block declaration), and a sixth,
afterwards, built the last card, Leyline of Transformation: a static
ending `same off battlefield` adds its types in `base_characteristics`
for spells and cards off the battlefield, gated on a count of sources.
Verification on the final tree: release and debug tests (117 and 116),
19,457 scenarios in both builds, both fuzzes clean, 398 of 400 sweep
pairs clean. Both failures are older than the wave (the twenty-first
wave's binary fails the same way on the same decks): a layer-pass
re-entry from a battle's protector, fixed, and a stale characteristics
cache, not traced (two such are in KNOWN-ISSUES section 1). Coverage:
96.7% of Pauper, 100% of Standard, 83.4% of Modern (18,942 of 22,718);
gate 21,710 match. Throughput: 3,931 games/s on the mono-red mirror
against 4,036 for the eighteenth wave's starting binary in the same
run, 2.6% down; the frozen random decks 699 games/s a core against
683.

Status 2026-11-29, fixes after the twenty-second wave: three agents on
the faults that could come up in a real game. Fixed: Eriette's "that
Aura" follows the Aura that triggered (a second triggering object,
kept in `GameState::trigger_others`); Locus of Enlightenment's
once-each-turn limit holds for mana abilities; spells cast this turn
are judged as they were cast (`casts_this_turn`, `cast_as`); an
entering permanent is judged as it would exist on the battlefield (CR
614.12, `entering_characteristics`); three stale characteristics
caches (reads of exile, of a library's size, a card wished into a
hand). Found not to be faults: a Leyline of Transformation that has
lost its abilities still gives its type (layer 4 before layer 6), and
the snapshot gate already covers a stored replacement made in the same
resolution. Verification: release and debug tests (117 and 116),
19,479 scenarios in both builds, both fuzzes clean, all 400 sweep
pairs clean. Throughput: 3,836 games/s on the mono-red mirror against
4,043 for the eighteenth wave's starting binary in the same run, 5.1%
down (2.6% before these fixes), not attributed; the frozen random
decks 678 games/s a core against 668.

Status 2026-12-01, a new set (Star Trek): the snapshot of 2026-10-29
predated the set's release (2026-11-13), so its 294 new cards were
legal nowhere and no coverage figure counted them. With the snapshot of
2026-12-01 Standard is 5,460 cards and stood at 5,167 (94.6%). The
template author wrote 168 cards (97.0%); six Opus agents, one per group
of mechanics, wrote 156 of the 162 left in one round, and two more the
last six. New in the engine: beam me up (flashback's casting with a
creature returned to hand), face a dilemma (a trigger and a turn count
on choosing modes), assimilate, the New Planet land token and the count
of differently named lands, the Federation count (creature types among
non-Borg creatures), counter replacements limited to one kind, triggers
that trigger again, "enters tapped and attacking", "Permanents can't
phase in", a permanent card played from outside the game (sideboard
cards are objects in the command zone when the pool has The Holodeck),
an activated ability granted to a card in exile, and abilities that
apply to a player granted by an effect. Six older Spacecraft had the
abilities after their keyword level written as unconditional lines and
are station lines now. The sweep and the fuzz found three older faults
in casting: a delve spell cast from the graveyard counted itself as
payment (fixed), a permanent chosen for a cost could be sacrificed for
mana first (no longer panics; `KNOWN-ISSUES.md` section 1), and a cost
reduction that changes as the spell leaves the hand is offered a mana
short (open, same section). Standard 100.0% (5,460 of 5,460), Pioneer
86.1% (13,248 of 15,378), Modern 83.6% (19,247 of 23,010), Pauper 96.7%
(10,627 of 10,987); 22,548 card files, gate 22,036 match, 19,795
scenarios in both builds, release and debug tests, both fuzzes clean,
all 400 sweep pairs clean before the last fix. No bench was run.

Status 2026-12-02, a wave sized to 15% of a week's allowance: Modern
only. The template author found nothing before the wave. 24 Sonnet
agents each took 40 Modern cards no agent had tried and accepted 366
(38%, 11 to 21 a batch); 359 reached main (two did not gate there, five
fail the format round trip). Two Opus wording agents took the 282 older
near-miss lines and added 59 cards (nested quotes, "A or B creatures",
counter replacements that name their creature, two dozen wordings from
context); they also found that an emblem granting an ability did
nothing unless a permanent granted one too, and that a dig never took
"of the chosen type". The batches marked 14 accepted cards with an
engine bug and 12 forms that gate with the wrong meaning; an Opus agent
started mid-wave fixed the engine behind all 14 (a stack overflow in
the layer pass on "creatures with toxic have lifelink", "each other"
counted from the spell or Equipment instead of the creature pumped, no
last-known copy, a player's protection from everything, a searched Aura
entering unattached) and wrote six of the rejected cards. After the
wording branches the template author wrote eight more. Verification:
clippy, release and debug tests, 20,645 scenarios in both builds, both
fuzzes and all 400 sweep pairs clean; 3,790 games/s on the mono-red
mirror, the same as the wave's starting binary in the same run.
Coverage: Modern 85.5% (19,679 of 23,010; 19,247 before),
Pioneer 87.8% (13,500 of 15,378), Pauper 96.7%, Standard 100%; 23,013
card files, gate 22,468 match. 938 never-tried Modern cards are left.
