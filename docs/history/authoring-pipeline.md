# Card authoring and verification, M3

How the Oracle gate, the authoring tools and the XMage converter were
built in November 2026, with their first results, moved from `design.md`
§6 and §7. Section numbers refer to `design.md`. For how to add a card
now, see [Adding a card](../development/adding-a-card.md).

## The gate (§6.3)

Status 2026-11-17: gate 1 is implemented (`aky-cards gate [--diff]
[names]`, and a test that runs when the Scryfall snapshot is present).
The comparison normalizes both sides: reminder text in parentheses is
dropped and a keyword-only line is split one keyword per line (Oracle
prints "Flying, vigilance" on one card and "Flying\nDeathtouch" on
another). The first run over the ported M2 pool matched 111 of 131 and
exposed four cards the engine had been implementing as something other
than their Oracle text (Healing Salve is modal, Dromoka's Gift is
"Bolster 4", Benalish Cavalry has flanking, Mishra's Factory has a third
ability) and a dozen smaller divergences in costs, type lines, and
wording ("Human Wizard Sorcerer", Regenerate costs {1}{G}, Ravenous
Bloodseeker is 1/3); after fixes 131 of 131 match and one card carries an
`oracle_mismatch` tag (Leyline of the Void's opening-hand ability, not
implemented). Gate 4 (fuzz participation) is served by random decks
drawn from the whole pool (`aky sim --deck1 random:<seed>`,
`scripts/fuzz-random.sh`), so every card in the corpus gets played.
Gate 2 is measured, not enforced: `aky-cards coverage --scenarios`
reports which corpus cards no scenario names (2026-11-17, after slice 3:
145 of 2,717; 1,841 cards with abilities have none, nearly all
template-authored commons whose abilities are the same few primitives
the hand-written cards' and `scenarios/m3/primitives.scn` exercise). Gate 3 (rulings) is not started. The
corpus therefore has two support levels: the 131 hand-written cards are
*verified* (gates 1, 2, 4); the template-authored cards are *supported*
(gates 1 and 4). Deck loading does not yet distinguish them.

## Authoring (§6.4)

Status 2026-11-17 (M3 slice 2): the part of the pipeline that needs no
model is in. `aky-cards author --format <f> [--write]` reads the Scryfall
snapshot and, for every card of a normal layout legal in the format,
builds a card file from a fixed set of sentence templates (the inverse of
the printer's: "~ deals N damage to <target>", "Target creature gets
+N/+N until end of turn", "Enchanted creature gets ...", "{T}: Add ...",
"This land enters tapped.", "When this creature enters, ...", "<cost>:
<effects>", and so on), skipping any card with a keyword the engine does
not implement, a sentence no template matches, a quoted ability, or a
hybrid/Phyrexian mana symbol. Every candidate is parsed, rendered, and
compared to its Oracle text before it is accepted, so the written files
pass gate 1 by construction (the first run over Pauper found 54 that did
not, all printer wording: "-3/-0", "Untap it", cost order, a keyword
printed after "enters tapped"; fixed by making those part of the DSL).
The report's skip reasons, by count, are the backlog: Scry, Cycling,
Surveil, Kicker, Flashback, "Counter target spell", "Add one mana of any
color", "can't block", "Activate only once each turn". Hand-written files
are never overwritten. Result: 2,090 Pauper cards authored in one run,
every one matching its Oracle text; the corpus went from 138 definitions
to 2,229 (Pauper coverage 20%, Modern 8%). Fuzzing draws random two-color
decks from the whole pool (`aky sim --deck1 random:<seed>`), which is how
these cards get played.

Slice 3 (2026-11-17) worked the top of that backlog into the engine and
the templates: counterspells (`TargetSpec::Spell`, `Effect::Counter`,
"unless its controller pays" as a mid-resolution decision for the
spell's controller), scry and surveil (a decision over which of the top
cards go down; the rest keep their order, a simplification of CR
701.18), cycling (an activated ability from the hand whose cost discards
its source), discard effects, fight, "activate only once each turn",
any-color mana in the payment planner, the combat restrictions "can't
attack", "can't block", "attacks each combat if able", and "can't be
blocked" (kept with the keywords so effects can grant them), and targets
given by any filter (`TargetSpec::Filtered` over filters the pool
interns: "target nonblack creature", "target creature an opponent
controls"). That authored 563 more Pauper cards. It also exposed a bug in
slice 2's output: a spell with two paragraphs ("Scry 1.\nDraw a card.")
had been written as two `spell` statements, of which the engine ran only
the first; the compiler now rejects that, the author writes one `spell`
block, and the 68 affected files were regenerated.

Slice 5 (2026-11-17) built the model-driven part: `antikythera-cards
model-author [--model claude-opus-5-5] [--attempts 3] [--write]
<names...>` (`llm.rs`). For each card it assembles a prompt pack (the
two syntax references as a cached system prompt; the card's Oracle text,
rulings from the snapshot, the header lines pre-filled from Scryfall,
the six corpus cards whose Oracle text shares the most words, and the
common cards scenarios may use), asks the model for a card block and
two to four scenarios, and runs the same gate the templates face: parse,
compile into a copy of the pool, render back to Oracle text and compare,
parse and run the scenarios. Any failure goes back to the model as the
next turn, up to the attempt limit; `oracle_mismatch` is forbidden and
the model may answer `unsupported: <reason>` instead, which is the
signal for the next engine primitive. Only an accepted card is written
(`cards/`, with its scenarios under `scenarios/llm/`), so model-authored
cards are *verified* in the §6.3 sense from the start. `--prompt-only`
prints the pack without calling the API. First live run (2026-11-17,
five Pauper cards the templates had skipped, `claude-opus-5-5`): one
accepted on the first attempt (Sorin's Thirst, whose third scenario
tests its ruling that an illegal target means no life gain, which is
gate 3 in practice); four declared unsupported with exact reasons that
are the engine backlog: "that card" after an immediate return from
exile (Justiciar's Portal), "target attacking creature" (Second
Thoughts), base power and toughness until end of turn (Water Wings), a
color-restricted discard cost (Krovikan Sorcerer). One attempt was
rejected for a parse error and the model answered correctly on the
second. 7,315 input tokens uncached, 44,425 from cache, 3,907 out.

Slice 6 (2026-11-17) did what that run asked for and then ran the model
author at scale. Engine and DSL: kicker (CR 702.33: `kicker {R}`, a
`ChoosingKicker` flow step after modes and before X, offered only when
the kicker is payable on top of the cost; `if kicked, ...` in a spell
and `if kicked` as a trigger condition, the permanent keeping its
spell's kicked flag per 702.33c), flashback (CR 702.34: `flashback
{4}{R}` or `flashback {1}{U}, pay 3 life`; a graveyard card is offered
as `Choice::Cast` like a hand card, pays the flashback cost, and is
exiled wherever it would leave the stack, with a per-player count so
priority enumeration skips graveyards that hold none), the five landwalk
keywords (CR 702.14, checked in block legality behind one bitmask test),
`target attacking creature` and `target blocking creature`, "has base
power and toughness N/N until end of turn" with the `until end of turn,`
sentence prefix Oracle uses for it, and filtered discard costs ("Discard
a creature card"). The scenario runner learned `cast ... kicked` and
`cast ... from graveyard`. The templates follow (Kicker and Flashback
lines, "if it was kicked", "If this spell was kicked", landwalk,
filtered discards), which authored 170 more cards (123 Pauper). Of the
first run's four unsupported cards, three are now in (Second Thoughts,
Water Wings, Vampire Hounds for the discard cost); Krovikan Sorcerer
also needs "discard one of them".

`model-author` gained batch mode: `--list <file>` of names, `--jobs N`
workers over one pass of the snapshot for records and rulings, a
`--report` file of one line per card, retries with backoff on 429 and
5xx, and cards already in the corpus skipped. First batch (2026-11-17,
`claude-opus-5-5`, six workers): the 240 Pauper cards with the shortest
Oracle text among those the templates skip for an unrecognized sentence,
after filtering out text that names things the engine plainly lacks
(library search, tokens, Treasure, extra turns, ...). 67 accepted (28%),
each with two to four passing scenarios; 172 unsupported; 1 rejected
after three attempts (Ajani's Mantra). 93 cards took a second attempt
and 19 a third. 517,532 input tokens uncached, 3,339,938 from cache,
262,418 out. The unsupported reasons, clustered: 89 want a group
recipient the DSL lacks ("tap all artifacts", "destroy all enchantments",
"white creatures you control get +2/+2"), 12 a conditional static ("as
long as", "during your turn", "can't block black creatures"), 10 "up to
N targets", 4 triggers on being dealt damage or blocked, 4 "its
controller" for a targeted spell, 2 one-shot color changes, and the rest
assorted (an imperative "Mill N cards", legendary short names, the
Ring). The group recipient is the next primitive; it alone would have
raised this batch's acceptance to about 65%.

Slice 7 (2026-11-17) added it: `Recipient::Group` over the pool's
interned filters (`each artifact`, `each blue creature`, `each creature
without flying`, `each white creature you control`), printed as Oracle
does ("Tap all artifacts", "deals 1 damage to each creature without
flying", "White creatures you control get +2/+2"), with `without
<keyword>` in filters, the imperative "Mill N cards", and `all` on a
static ability's filter for the old Sliver wording ("All Sliver
creatures get +1/+1"). The templates follow ("all artifacts", plural
subjects, Mill, the Sliver statics): 138 more cards. Seven hand-written
cards and scenarios (`scenarios/m3/groups.scn`) cover each form. Second
model-author batch (249 cards: the 89 batch-1 cards whose reason named a
group, plus the next 160 shortest candidates): 45 accepted (one of them
a Scryfall token record, Assembly-Worker, dropped afterwards; the model
author now checks the header fields and skips token records), 182
unsupported, 2 rejected; 466,675 input tokens uncached, 3,075,316 from
cache, 217,814 out. The retries disappointed (6 of 89): the regex that
picked them had caught "All Sliver creatures" statics (31, now fixed
after the batch) and "attacking creatures" filters (31), neither of
which the group recipient covers. The fresh cards accepted at 24%. The
reasons now cluster as: filters and statics over attacking or blocking
creatures (31, needs combat state in `ObjFilter::matches`), conditional
statics and evasion restrictions ("as long as", "can't be blocked by
Walls", 19), triggers and designations outside the engine (monarch, the
initiative, 16), "can't attack/block alone" and "must be blocked" (6),
"multicolored" (6), "up to N" targets (4), and a long tail. Attacking
and blocking filters are the next primitive.

## The XMage converter (§7.1)

Status 2026-11-17 (M3 slice 4): the XMage converter is in
(`aky-cards convert-xmage [--out scenarios/xmage]`, source `xmage.rs` in
`antikythera-cards`). It reads a sparse checkout of XMage's test directory pinned
in `data/sources.lock`, extracts each `@Test` method of a
`CardTestPlayerBase` subclass, and maps the scripting API onto the
scenario DSL: `addCard` to setup lines (library cards on top of thirty
Plains, since XMage's test players draw from a real deck and ours from
Plains), `castSpell`/`activateAbility`/`attack`/`block`/`playLand` to
scripted actions (an `activateAbility` text prefix is matched against the
rendered texts of the player's permanents' abilities), `waitStackResolved`
to the new `wait` action, `setStopAt` to `run_to`, and the `assert*`
family to assertions; XMage's implicit targeting became `targeting auto`.
Each converted test is run; failures are written with a `skip` line
naming the failure, for adjudication. The result is sobering: of 6,802
tests, 28 convert and 27 pass. 5,895 name a card outside the corpus
(XMage's tests are overwhelmingly per-card tests of complex cards; the
2,565 distinct missing cards are each named by a handful of tests) and
836 use custom harness code. Authoring every format's template-coverable
cards (958 more, corpus 3,675) unblocked four tests. The 1,000-scenario
acceptance target therefore waits on coverage, not on the converter: it
needs the model-driven authoring of §6.4 and the engine primitives it will
ask for. The converter's missing-card histogram is the ordering for that
work.
