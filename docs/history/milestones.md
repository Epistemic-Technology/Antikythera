# Milestones M0 to M4

The status notes written as each slice was finished, oldest first, moved
from `design.md` §11. They describe the code as it was on their dates;
section numbers refer to `design.md`. The milestones' goals are still
[there](../../design.md#11-roadmap). M5 is in
[Coverage waves](coverage-waves.md).

## M1: Core loop with vanilla cards (4–6 weeks; started 2026-10-30)

Status 2026-10-30: first cut complete and green. Zones, turn structure,
priority, stack, casting with targets and canonical mana payment, combat
(attack and block declaration as sets with incremental fallback,
first/double strike, trample divisions, menace, flying/reach, deathtouch,
lifelink, vigilance, haste, defender, indestructible, hexproof), SBAs,
London mulligan, decision interface, event log, `GameRecord` with replay,
`observe(viewer)`, random agent, parallel batch simulation, 28-card M1
pool with five 60-card decks. Not yet: `antikythera-cli replay` prints the log but
there is no human play mode; no scenario DSL (M3), so rules tests beyond
invariants are thin; no chance nodes; the engine source is one large
file and wants splitting.

Status 2026-11-14: scenario runner (§7.1) added with a 72-scenario corpus
covering combat keywords, the stack, timing, lands and mana, cleanup, and
game end; all pass. Authoring the corpus found no engine bugs; it found
three mis-authored tests (Murder is an instant; an instant scripted after
a response fires in response). `engine.rs` split into `engine/{mod,
objects, casting, sba, combat}.rs`. Greedy one-ply agent added
(`antikythera-agents`; beats random 95% of games with the stronger deck, 72% with
the weaker). `aky play` gives terminal play against a baseline agent.
Remaining for M1: chance nodes (deferred to M2, where the first random
effects appear).

## M2: Continuous effects and the event pipeline (6–8 weeks; started 2026-11-14)

Status 2026-11-14, slice 1 (layers) done: `antikythera-core/src/layers.rs`
implements CR 613 over all battlefield objects at once: effects apply in
timestamp order within a layer, with CR 613.8 dependency ordering (an
effect whose affected set would change, or whose ability would be removed,
applies after the effect that would do that; cycles fall back to
timestamps), CR 613.6 persistence (an effect that has started applying
keeps applying in later layers even if its ability is removed), and CR
305.7 for "is a Mountain" effects. Static abilities are derived from the
battlefield each computation (CR 611.3); spell effects are stored with
locked-in affected sets (CR 611.2c). Characteristics are cached per state
version and are a `Copy` type (fixed-capacity subtype and ability lists)
because the engine queries them dozens of times per decision. Also in
this slice: Auras (enchant targeting, attachment, CR 303.4f, CR 704.5m),
+1/+1 and -1/-1 counters (layer 7c, CR 704.5q), color indicators, land
subtypes as the source of intrinsic mana abilities (CR 305.6), and
sixteen cards for the puzzle suite (Humility, Opalescence, Blood Moon,
Urborg, Darksteel Citadel, Dryad Arbor, Glorious Anthem, Crusade,
Muraganda Petroglyphs, Levitation, Holy/Unholy Strength, Dead Weight,
Flight, Dromoka's Gift). The 37-scenario suite in `scenarios/m2/`
includes Humility+Opalescence in both timestamp orders and Blood Moon
beating Urborg in both orders. Not yet: triggered abilities and the event
pipeline (slice 2), replacement and prevention effects, copy effects,
CDAs, control-changing effects, tokens, planeswalkers, emblems, the
legend rule (slice 3). Performance: effect-free boards cost 5% against
M1; boards with static abilities run at 770–1,130 games/s (see §8), to be
optimized with incremental recomputation once slice 2 settles the shape.

Status 2026-11-15, slice 2 (triggered abilities and the event pipeline)
done: `antikythera-core/src/engine/triggers.rs` implements CR 603 as described in
§4.5: detection from every emitted event, look-back for leaves-the-
battlefield triggers including simultaneous deaths, APNAP placement with
an ordering decision, targets chosen on placement with CR 603.3d removal,
intervening "if" clauses, and ability objects on the stack that resolve
like spells. Seventeen trigger cards join the pool (Elvish Visionary, Wall
of Omens, Soul Warden, Flametongue Kavu, Ajani's Pridemate, Blood Artist,
Zulaport Cutthroat, Festering Goblin, Perilous Myr, Rancor, Phyrexian
Arena, Juzám Djinn, Howling Mine, Benalish Cavalry, Hellrider, Markov
Blademaster, Monastery Swiftspear), prowess is the first keyword
implemented as a triggered ability, and `Recipient` replaces positional
targets in `Effect` so abilities can act on "you", "each opponent", their
source, or the triggering object or player. The scenario DSL gained
`trigger "Source" [targeting ...]` for ordering and targeting triggers and
`assert stack top`. The 41-scenario suite in `scenarios/m2/triggers.scn`
covers Soul Warden + Pridemate chains, Flametongue Kavu forced to target
itself, Blood Artist seeing a simultaneous death, Rancor returning after
SBA 704.5m, Howling Mine's intervening if, prowess stack order against a
response, and APNAP ordering. Authoring found two mis-authored tests
(Boggart Brute has menace; a response resolves before a prowess trigger)
and no engine bugs. Fuzz: 9,000 trigger-deck games, 0 panics. Not yet:
replacement and prevention effects (stage 1 of §4.5), activated abilities,
delayed triggers, copy effects, CDAs, control-changing effects, tokens,
planeswalkers, emblems, the legend rule (slice 3).

Status 2026-11-15, slice 3 (replacement and prevention effects) done:
`antikythera-core/src/engine/replace.rs` implements CR 614–616 as stage 1 of the
pipeline described in §4.5: damage, life gain, draws, zone changes, and
counters are proposed, modified by every applicable effect once each, and
performed, with the affected player choosing the order when several apply
(a new `ChooseReplacement` decision, served by rolling the action back to
a snapshot and replaying it with the answer). Also in this slice: "can't"
effects (no life gain, damage can't be prevented), "enters tapped" and
"enters with counters", damage shields, and winning the game as an
effect. Seventeen cards join the pool (Fog, Holy Day, Safe Passage,
Mending Hands, Bandage, Skullcrack, Furnace of Rath, Gratuitous Violence,
Phantom Tiger, Sulfuric Vortex, Rhox Faithmender, Laboratory Maniac,
Thought Reflection, Rest in Peace, Leyline of the Void, Hardened Scales,
Azorius Guildgate), bringing it to 78. The scenario DSL gained `apply
"Source"` for the CR 616.1 choice and `with N +1/+1` in setup. The
47-scenario suite in `scenarios/m2/replacement.scn` covers shields used
up across several damage events, Phantom Tiger losing a counter to
unpreventable Skullcrack damage, two Furnaces quadrupling, the shield-
before-or-after-doubling choice from both sides, Thought Reflection
feeding Laboratory Maniac, Rest in Peace stopping dies triggers and
Rancor's return, and Hardened Scales on counters a creature enters with.
Authoring found one engine bug (both halves of "draw two instead" were
checked for replacement before either happened, against CR 614.11a; fixed)
and two mis-authored tests. Fuzz: 14,000 games with the replacement deck
(random and greedy agents), 0 panics; records of games with mid-event
decisions replay identically. Not yet: the CR 614.12 look-ahead for
"enters" effects under Humility, redirection and regeneration, CR 615.7's
choice of which simultaneous damage a shield prevents, activated
abilities, delayed triggers, copy effects, CDAs, control-changing
effects, tokens, planeswalkers, emblems, the legend rule (slice 4, see
above).

Status 2026-11-15, slice 4 (activated abilities, tokens, Equipment,
control changes, the legend rule) done. Activated abilities (CR 602) are
`AbilityDef::Activated` with a `Cost` of mana, {T}, and an optional
sacrifice ("sacrifice ~" or "sacrifice a Goblin", the latter offered once
per permanent that could be sacrificed, so the option list stays
exhaustive); they are announced like spells, choose targets through the
same `Flow::Casting`, then pay costs (source tapped first so it is not
also tapped for mana, sacrifices last) and resolve through the same path
as triggered abilities. A creature's {T} abilities and mana abilities
respect summoning sickness (CR 302.6). Tokens (CR 111) are definitions
flagged `token`, created in the command zone and put onto the battlefield
through the pipeline so "enters" effects and triggers see them; the
existing SBA removes them from other zones. Equipment (CR 301.5) reuses
the attachment machinery of Auras with equip as a sorcery-speed activated
ability and CR 704.5n unattaching instead of 704.5m's graveyard. Control
(layer 2) is written into `GameObject::controller` by `sync_control`
(§4.4) from "until end of turn" effects (Act of Treason) and static
abilities (Control Magic), with Glorious Anthem following the stolen
creature. The legend rule (CR 704.5j) is a state-based action that asks
its question through the mid-event mechanism of slice 3; its options carry
the card and the permanent's rank by age because the state shown is the
one before the action. Twenty-two cards and four token definitions join
the pool (Prodigal Sorcerer, Llanowar Elves, Mogg Fanatic, Bottle Gnomes,
Shivan Dragon, Rod of Ruin, Pestilence, Royal Assassin, Icy Manipulator,
Seal of Fire, Mishra's Factory, Bonesplitter, Loxodon Warhammer, Raise
the Alarm, Dragon Fodder, Siege-Gang Commander, Bitterblossom, Young
Pyromancer, Disenchant, Act of Treason, Control Magic, Isamaru, Hound of
Konda), bringing it to 104. The scenario DSL gained `activate` (with
`sacrificing` and `targeting`) and `keep oldest|newest`. The 56-scenario
suite in `scenarios/m2/activated.scn` covers Mogg Fanatic dying to its
own cost before Blood Artist's trigger, an ability resolving after its
source is Shocked away, Pestilence's intervening "if" at the end step, a
Mishra's Factory animated under Humility being 2/2 (and 1/1 when Humility
comes later), Equipment surviving its creature, tokens vanishing from the
graveyard but still seen by dies triggers, a stolen legend meeting the
legend rule from both choices, and Disenchant on Control Magic giving the
creature back. Authoring found no bugs in the slice's rules code; it
found that the canonical payment plan tapped Mishra's Factory to pay for
its own animation (plain lands are now tapped first), that the
legend-rule choice named objects that did not exist in the rolled-back
state (fixed by making the choice self-describing), and a latent greedy-
agent crash on attackers that had left the battlefield (CR 506.4 removal
from combat is now done by the engine too). Fuzz: 11,000 release games
on the new deck with random and greedy agents and 500 debug-assert games,
0 panics; records with legend-rule decisions replay identically. Not yet
(at the time): copy effects, CDAs, delayed triggers, "you may" and modal
choices, and the characteristics cache keyed on its own counter, all done
in slice 5; planeswalkers, emblems, costs other than mana/{T}/sacrifice,
X costs, and the CR 614.12 look-ahead remain.

Status 2026-11-16, slice 5 (copy effects, characteristic-defining
abilities, delayed triggers, modal spells, "you may") done. Copy effects
(CR 707) are not effects: `GameObject::def` is the definition whose
copiable values the object has, next to `card`, the physical card, and an
optional `except` definition whose `copy_except` (subtypes, keywords,
abilities) joins the copiable values (CR 707.9b) so a Clone copying a
Phantasmal Image is an Illusion that sacrifices itself when targeted.
Everything that reads a name, abilities, or hot-path flags reads `def`,
so a copy triggers, counts toward the per-kind source counts, and meets
the legend rule as what it copies; `move_object_now` keeps `(def,
except)` only when the object enters the battlefield and resets them
otherwise. "Enters as a copy" is chosen through the mid-event mechanism
before the permanent is put onto the battlefield; token copies and
"becomes a copy" (Cryptoplasm) adjust the source counts in place. CDAs
(CR 604.3) are static abilities with timestamp 0 in their layer (CR
613.2): `CdaPt` in layer 7a counts against the working characteristics
after layer 6 (Urborg's Swamps count for Nightmare), `CdaColors` in layer
5 (Transguild Courier stays all colors under Humility); tokens in
graveyards are not cards for Tarmogoyf and Lhurgoyf. Delayed triggered
abilities (CR 603.7) are a list on the state carrying their source's
definition, fired once from `detect_triggers` at the step they name, with
`Recipient::SameObject` meaning the object only while it is the same one
(CR 400.7) and `CreatedObject` the new object an exile or return made.
Modal spells (CR 700.2) choose a mode in a casting state before targets
(CR 601.2b); `GameObject::mode` selects the mode's targets and effects.
"You may" is `Effect::YouMay`, asked mid-resolution; the snapshot gate
judges abilities by themselves (`CardPool::ability_asks`), since a copy's
exception can ask when its definition cannot, and also snapshots when a
spell or ability about to resolve could put a permanent with its own
"enters with" replacement onto the battlefield while another replacement
effect is in play (Otherworldly Journey returning Phantom Tiger under
Hardened Scales). Derived characteristics are cached on `cversion`, a
counter bumped only by changes that can alter them (§4.3), with a
sampled from-scratch comparison in debug builds. Fourteen cards join the
pool (Clone, Phantasmal Image, Cryptoplasm, Kiki-Jiki, Mirror Breaker,
Tarmogoyf, Lhurgoyf, Nightmare, Transguild Courier, Flickerwisp,
Otherworldly Journey, Abrade, Boros Charm, Grixis Charm, Gravedigger),
bringing it to 118. The scenario DSL gained `cast ... mode N`,
`accept`/`decline`, `copy`, and `oldest`/`newest` object references with
a graveyard fallback. The 66-scenario suite in `scenarios/m2/copy.scn`
covers a Clone copying a Phantasmal Image and inheriting its exceptions,
Lightning Bolt saving a Tarmogoyf by landing in the graveyard, Kiki-Jiki
tokens that died before the end step, Flickerwisp returning a token that
is gone, Nightmare dying when its last Swamp leaves, modes with no legal
targets, and Boros Charm's indestructible mode in response to Murder.
Authoring found one rules bug (the mid-choice gate judged a copy's
trigger by the copied card) and the debug cache check found a missed
bump (Aura attachment) and a count that changed without one (a token
leaving a graveyard). Fuzzing the new deck found two more: the
state-based loop never ended once an indestructible creature had lethal
damage (CR 702.12b; Boros Charm made it reachable), and the gate above
did not anticipate a delayed trigger returning a permanent: Phantom
Tiger's own entering replacement meeting Hardened Scales, and a flickered
Kiki-Jiki meeting the one cast in the meantime. Fuzz: 32,000 release games on the new deck against itself, mono-red,
activated, triggers, and replacement, with random and greedy agents, and
400 debug-assert games with the sampled cache check, 0 panics; records
with copy choices replay identically. Perf (§8): the characteristics cache
keyed on `cversion` lifts every board with effects by 16–82%, and the
effect-free board is within noise of slice 4 after a 14% regression from
a slow path inside the hot accessor was found and removed. Not yet (at
the time): planeswalkers, emblems, costs other than mana/{T}/sacrifice, X
costs, the CR 614.12 look-ahead, regeneration, and damage redirection,
all done in slice 6.

Status 2026-11-16, perf pass after slice 5, done the evening `perf` became
usable on the development machine. The first profile put the state-based
check at 44% of an effect-free game (a walk over every object after every
action); it now walks the battlefield and a list of stray tokens and is
skipped unless something it checks has changed, with a debug-build check
that a skipped pass would have done nothing. Object-keyed maps use a cheap
hasher and trigger watching is a per-definition bitmask of event kinds.
Throughput roughly doubled on every board (§8): 5,119 games/s/core
effect-free, 2,732 on the layers deck, 1,166 on triggers, 1,560 on the
copy deck. Next perf target: the full-state clone the mid-decision
snapshot takes on replacement-heavy boards (63% of that profile).

Status 2026-11-16, slice 6 (X and non-mana costs, regeneration, damage
redirection, the CR 614.12 look-ahead, planeswalkers, emblems) done. X
(CR 107.3) is a casting decision (`Flow::ChoosingX`, options the player can
pay for) kept on the spell object; effect amounts are `Num::{N, X}`, and
Endless One's "enters with X counters" reads X from the spell as it
enters. `Cost` gained life, discard, and loyalty parts, and `CardDef` an
`additional` cost (CR 601.2h) whose sacrifice or discard is chosen after
targets and paid with the mana in `finish_cast`; activated abilities list
one `Choice::Activate` per way to pay (sacrifice × discard). Destruction
goes through the event pipeline (`Proposed::Destroy`), so regeneration
(CR 701.15) is a stored replacement used once that removes damage, taps,
and leaves combat, and "can't be regenerated" is a flag the shield does
not match; Pariah redirects damage by returning a new damage event, open
to further replacement (CR 616.2). The CR 614.12 look-ahead runs the layer
pass with the entering permanent included (`layers::compute_entering`), so
Phantom Tiger under Humility enters without counters and a Guildgate
under Blood Moon enters untapped. Planeswalkers (CR 306) have loyalty as a
counter kind put on them as they enter, removed by damage (CR 120.3c), and
checked by CR 704.5i; loyalty abilities are activated abilities with a
`loyalty` cost, sorcery speed and once per planeswalker per turn (CR
606.3), needing enough loyalty for −N (CR 606.5); "any target" and
"player or planeswalker" include them (CR 115.4); when the defender
controls one, each attacker chooses what it attacks (CR 508.1a,
`Flow::AttackTargets`), and an attacker whose planeswalker left deals no
combat damage. Emblems (CR 114) are command-zone objects the layer pass
takes as static sources and never as affected objects. Twenty definitions
join the pool (Blaze, Mind Spring, Endless One, Bone Splinters, Tormenting
Voice, Ravenous Bloodseeker, Souldrinker, Vampire Hexmage, Drudge
Skeletons, Regenerate, Wrath of God, Pariah, Ajani Goldmane, Jace Beleren,
Elspeth Knight-Errant, Garruk Wildspeaker, Hero's Downfall, Beast and
Avatar tokens, Elspeth's emblem), bringing it to 138. The scenario DSL
gained `cast ... x N`, `sacrificing`/`discarding` on casts and
activations, `attack ... at`, `activate ... ability N`, and `loyalty`
counters. Fifty-nine scenarios in `costs.scn`, `regen.scn`,
`lookahead.scn`, and `planeswalkers.scn` cover Bone Splinters' sacrifice
triggering Blood Artist before the spell resolves, paying exactly all your
life, a regenerated attacker leaving combat, Wrath ignoring a shield,
redirected damage then prevented, the Blood Moon Guildgate example,
Elspeth dying to her own ultimate while the emblem lives on, and a
planeswalker's attacker dealing no damage once it is gone. Authoring found
no rules bugs; fuzzing with the debug cache check found one: Ajani's
Avatar, whose power is its controller's life, went stale because life
changes do not bump `cversion` (fixed with a counted `LIFE_CDA` flag so
they do while such a CDA is in play). Fuzz: 51,000 release games on the slice 6 deck against itself, mono-red,
copy, replacement, and activated, with random and greedy agents, and 1,500
debug-assert games, 0 panics; records with attack-target choices replay
identically. Perf (§8): 2–4% on most boards, diffuse, after the one real
cost (an 8-byte growth of `GameObject`) was found by the size test and
removed. Not yet: battles,
X in activated-ability costs, "target player discards" (a decision for
another player mid-resolution), triggered abilities on emblems, and
distinct-target enforcement for multi-target spells (CR 115.3).

## M3: DSL, authoring pipeline, scenario DSL (6–8 weeks; started 2026-11-17)

Status 2026-11-17, slice 1 (the card DSL) done: `antikythera-dsl` parses,
compiles, prints Oracle text for, and formats card files; the 138
definitions of the M2 pool (131 cards, 6 tokens, 1 emblem) moved from
2,150 lines of Rust in `antikythera-core` to one file each under `cards/`, and
`antikythera_dsl::builtin_pool()` replaced `m1_pool()` everywhere (the engine
crate keeps a six-card pool for its own unit tests). The round-trip gate
(§6.3) is in `antikythera-cards`; it immediately found four cards whose
implementation did not match their Oracle text, which were replaced by
cards the engine does implement faithfully (Reckless Pangolin and Giant
Badger for Benalish Cavalry, Dragonscale Boon for Dromoka's Gift) or
corrected (Healing Salve is modal; Mishra's Factory gained its pump
ability and the engine a subtype-restricted creature target). Syntax
decided (§6.2, open question 4). Scenario corpus: 378 pass, with the
counter and life-gain numbers of a dozen scenarios updated for the
corrected cards. Not yet: gates 2–4, `aky-cards author`, the XMage
converter, any Pauper coverage beyond the M2 pool.

Status 2026-11-17, slice 2 (template authoring and fuzz participation)
done: `aky-cards author --format pauper --write` authored 2,090 Pauper
cards from the Scryfall snapshot through sentence templates, each
verified against its Oracle text before being written (§6.4); the corpus
is 2,229 definitions in `cards/<letter>/` (20.1% of Pauper, 8.1% of
Modern), and the gate matches 2,221 of 2,221 cards with one declared
exception. Random two-color decks drawn from the whole pool
(`aky sim --deck1 random:<seed>`, `aky deck random:<seed>`) are the fuzz
input; the first run found two things. A legendary land (Urborg) played
onto a battlefield holding its namesake hit the legend rule with no
snapshot: the mid-decision gate only looked at the stack, and a land play
has none; it now looks at the action too (a legendary land or one with
an "enters" replacement when a namesake or replacement source is out).
And Hyalopterous Lemure's "{0}: ..." let the random agent's stack of
activations random-walk for thousands of steps, each adding an
until-end-of-turn effect, so one game could run for minutes: not a rules
bug, a baseline-agent policy, fixed with an `ActivationGuard` in
`antikythera-agents` that stops repeating a free ability after four uses a turn.
`aky-cards coverage --scenarios` measures gate 2 (§6.3). The fuzz and
A/B scripts moved into `scripts/`. Fuzz: 15,000 random-deck games (half
greedy) and 36,000 stress-deck games, 0 panics, 0 unfinished. The
acceptance target of 500 Pauper cards through the gate is met for gate 1
and gate 4; the XMage converter and model-driven authoring remain.

Status 2026-11-17, slice 3 (engine primitives from the authoring
backlog) done: counterspells including "unless its controller pays",
scry and surveil, cycling, discard effects, fight, once-per-turn
activations, any-color mana, the four combat restrictions, and
filter-based targets (§6.4). The DSL gained `then` joins, `cycling`,
`mana any`, `once`, `discard this`, restriction keywords, and filter
targets. The author's templates follow, and the corpus is 2,717 cards
(24.7% of Pauper, 9.9% of Modern), 2,716 matching Oracle text. 15 new
scenarios in `scenarios/m3/primitives.scn` cover each primitive with
real Pauper cards (393 pass); the runner learned to name a spell on the
stack as a target and to send a creature that must attack. Fixed on the
way: multi-paragraph spells authored as two `spell` statements ran only
their first paragraph (68 cards regenerated; the compiler now rejects
it).

Status 2026-11-17, slice 4 (XMage converter) done, with the honest
result recorded in §7.1: the converter and its `wait`/`targeting auto`
runner support are in and 27 of 28 convertible tests pass as
`scenarios/xmage/`, but 5,895 of XMage's 6,802 tests name cards outside
the corpus, so the 1,000-scenario target is a coverage problem. Authoring
every format's template-coverable cards added 958 (corpus 3,675 cards,
2,649 Pauper, 2,801 Modern; gate 3,674 of 3,674). Scenarios: 421 (393
hand-written and primitive, 28 converted; 1 skipped for adjudication).

Status 2026-11-17, slice 5 (model-driven authoring) built: `antikythera-cards
model-author` with the prompt pack, the gate-and-feedback loop, and
verified-on-acceptance writing (§6.4). Not yet run against the API (a
spend the user makes); the `--prompt-only` pack is checked. With this,
every part of the M3 plan exists; what remains is running it to grow
coverage, which is where the 500-card and 1,000-scenario targets now
stand or fall.

Status 2026-11-17, slice 6 (the first run's backlog, then the model
author at scale) done: kicker, flashback, landwalk, attacking and
blocking targets, base power and toughness until end of turn, and
filtered discard costs are in the engine, the DSL, the scenario runner,
and the templates (§6.4); 17 scenarios in `scenarios/m3/primitives-2.scn`
cover them with real cards. Template authoring added 170 cards and the
first 240-card model-author batch 67 more (28% accepted, with the
unsupported reasons recorded as the next backlog: group recipients
first). Corpus 3,929 cards (2,848 Pauper, 26.6%; 2,949 Modern, 13.6%;
gate 3,921 of 3,921 matching, 1 allowed), 140 hand-written and 68
model-authored, all scenario-tested. Scenarios: 670 pass (410
hand-written and primitive, 231 model-authored, 29 converted from XMage
of which 28 pass; 1 skipped for adjudication). Fuzz: 36,000 stress-deck
and 10,000 random-deck games, 0 panics, 0 unfinished.

Status 2026-11-17, slice 7 (group recipients, then the second model
batch) done: `each <filter>` / `all <filter>` recipients, `without
<keyword>` filters, the imperative "Mill N cards", and the "All Sliver
creatures" static subject are in the engine, DSL, and templates (§6.4);
7 scenarios in `scenarios/m3/groups.scn`. Template authoring added 138
cards and the second model-author batch 45 (of 249). Corpus 4,124 cards
(2,959 Pauper, 27.6%; 3,083 Modern, 14.2%; gate 4,116 of 4,116 matching,
1 allowed), 147 hand-written and 112 model-authored, all
scenario-tested. Scenarios: 821 pass (1 skipped). The reasons the model
gives for the rest put filters over attacking and blocking creatures
next.

## M4: Python, MCP, and review (4–6 weeks)

Status 2026-11-17, M4 slice 1 (Python) done: `antikythera-py` with the thin
`Engine` binding, `simulate_batch` on rayon with the GIL released, the
tensor encoders, and the PettingZoo AEC environment (§9.1); 12 Python
tests including PettingZoo's `api_test`. The env runs a masked random
policy at 40,000 steps/s per process and 132,000 steps/s across 16
processes, so the ≥10k steps/s acceptance figure is met before any RL
code exists; the masked-PPO run itself is slice 4. `antikythera-core` gained
`determinize` and the labelled text view.

Status 2026-11-17, M4 slice 2 (MCP) done: `antikythera-mcp` on rmcp 3.11 with
the nine tools of §9.2 over stdio and streamable HTTP, a game table,
seat-filtered text and events, and option resolution by number, text,
or label; an in-process client plays a full game in the test, and
`.mcp.json` registers the server for Claude Code. `antikythera-agents::by_name`
now returns `Box<dyn Agent + Send>` so an agent can sit behind a mutex.

Status 2026-11-17, M4 slice 3 (review) done: `antikythera-review` with the
record store and SQLite index, re-simulated step snapshots with the
decision and options at each step, the JSON API, and the single-file
playback page (§9.4); `aky sim --record-dir` and `aky-mcp --record-dir` feed it. The event-text renderer moved into `antikythera-core`
(`event_text`) for both tools. Of the M4 acceptance items, the env
throughput and the review playback are met; the masked-PPO run and a
Claude Code game over MCP opened in the UI remain (slice 4).

Status 2026-11-17, M4 slice 4 (acceptance) done, which closes M4:
(1) `scripts/ppo_selfplay.py` is a masked-PPO self-play trainer on the
PettingZoo env (one policy for both seats, option-scoring network over
the per-option feature rows, one worker per core each stepping several
games in lockstep with batched inference, PPO update on the main
process, win rate against the greedy agent after each iteration). On
mono-red vs mono-green it trains without environment errors; rollout
collection including the policy's forward passes runs at 10,000
steps/s on 16 workers with eight games each (8,500 with four), which
meets the ≥10k figure, while the CPU-side PPO update (9–10 s per
32,768 samples, the option encoder over 64 slots) holds the end-to-end
rate to about 2,100 steps/s; a GPU or a smaller option budget is the
lever, and four short iterations show no learning yet (win rate
0.06–0.12 against greedy, the random-policy level), which is expected
and not the criterion. (2) A headless Claude Code session (`claude -p
--model haiku --mcp-config .mcp.json`) played a complete game through
the MCP server: new_game then 181 `act` calls, winning as mono-red on
turn 17 against the greedy agent, inside a $6 spend cap. The first
attempt timed out because `.mcp.json` launched the server through
`cargo run`, whose up-to-date check took 37 s against the client's 30 s
connect timeout; it now names `target/release/aky-mcp` (build it
first). (3) The server wrote the game's record to `data/games`, and
`aky-review serve` lists it (`mcp-…-g1`, source `antikythera-mcp`) and replays
its 361 actions into 362 snapshots, stepped through in the browser.
`.venv` carries torch (CPU) for the trainer; it is not a dependency of
the package.
