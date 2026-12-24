# Antikythera: Design Document

The purpose, principles, plans and open questions of the project. For how
the code works, start from the [documentation index](docs/README.md).

Target: Linux x86-64. Rust 2024 edition, MSRV 1.88.

## 1. Purpose

A Magic: The Gathering rules engine whose two non-negotiable properties are
**rules fidelity** (behaviour matches the Comprehensive Rules, not a
simplification of them) and **speed** (thousands of complete games per
second per core with cheap agents). It exists so that AI systems can play
Magic:

- LLM agents, through tool use over the Model Context Protocol (MCP).
- RL agents, through an in-process Python environment (PettingZoo AEC API)
  and a state representation suitable for search (MCTS, IS-MCTS, PIMC).

Humans need to be able to watch what those agents did. A web-based game
review tool (§9.4) that lists recorded games and plays them back visually
is part of the deliverable, because it is how rules bugs and agent
behaviour get inspected.

The intended public face of the project is a benchmark site in the style
of chessbench.org (§9.5): leaderboards of LLMs playing Magic on this
engine, with replays of their games. It is a consumer of the engine, the
MCP server, and the review tool, not part of the engine itself.

Everything else is secondary: no play GUI, no card images.

Since 2026-11-24 the scope also covers what surrounds a game: format
legality, matches, tournaments, limited play, and deck building by
agents (§9.6, M8). These are consumers of the engine, in crates of
their own; `antikythera-core` only grows what a game itself needs from them (a
sideboard a card can reach).

### Non-goals (for now)

- Multiplayer formats beyond two players. The design must not preclude
  Commander, but v1 is 1v1.
- Un-sets, silver-border, Alchemy digital-only mechanics, Conspiracy,
  Planechase, Vanguard, Archenemy.
- Complete card coverage. Coverage grows behind a verification gate (§6).
- A competitive AI. We ship baseline agents (random, greedy, flat MC) for
  testing and as opponents; strong agents are a consumer of the engine.

## 2. Landscape (what the research found)

Facts here were verified on 2026-10-24; full source list in §12.

**Mature Java engines.**
- *Forge* (GPL-3.0): ~33,800 card scripts in a text `Field:Value` DSL with
  206 effect API types; a CR 613 layer enum with 7a/7b/7c sublayers; a
  headless `sim` CLI but no step/observe API; a small test suite (roughly
  800 TestNG tests, mostly AI tests, with CR-section tests only for 103
  and 104).
- *XMage* (MIT): ~32,600 one-class-per-card Java implementations; a `Layer`
  enum plus a `SubLayer` enum; a headless server with a test mode; about
  7,200 JUnit tests, 1,900 of which are scripted `CardTestPlayerBase`
  scenarios (set up board, script actions, run to a phase, assert).

**Rust engines, all 2026 and all alpha.** `phase` (34k cards parsed from
MTGJSON, thousands unimplemented), `arcana` (claims 20k cards, documents
its RL results as negative), `rustmage` (RL-focused, 4 sets complete,
Standard only), `MTG-Ichor` (the only one documenting CR 613 status
precisely: complete except layers 1b and 3), `cantrip-rs` (cube-focused,
ledger state). None is both broad and verified-correct. `MTG-Ichor` and
`rustmage` are worth reading before we commit to internal representations.

**Oracle-text parsing.** The strongest prior art is Argentum Assay
(Kotlin): a *bidirectional* grammar where correctness is
`print(parse(text)) == text`, gated over ~34,900 cards. Wizards' own Arena
pipeline is a Python parser that converts English card text into CLIPS
rules and handles "80% or so" of new cards automatically. We adopt the
round-trip idea (§6.3).

**LLM play today.** mage-bench runs LLMs against XMage over MCP; its
creator reports ~$1+ per game and that LLMs do not yet beat basic
decision-tree AIs. It is bottlenecked on the JVM bridge. There is no
reproducible, published full-MTG LLM or RL benchmark. That is the gap.

**Why build rather than wrap.** Forge and XMage were built around a GUI
and a mutable, GUI-driven game loop. Neither exposes clone/step semantics,
neither is fast enough for RL-scale simulation, and Forge's GPL licence
would govern anything linked to it. We treat both as references and as
sources of test cases, not as dependencies.

## 3. Design principles

1. **The Comprehensive Rules are the spec.** Every rules-bearing function
   cites the CR section it implements. A disagreement between the engine
   and Forge or XMage is settled by the CR text, not by majority vote.
2. **The engine never calls out.** It is a resumable step function:
   run until a decision is needed, return the decision and its complete
   legal option set, wait. The random generator is part of the state, so
   a game is fully determined by its seed and its choices.
3. **Characteristics are derived, never stored.** Power, toughness,
   types, colours, abilities and controller are computed from printed
   values plus the set of active continuous effects via the CR 613
   layer algorithm, with caching.
4. **Everything is an event.** Replacement and prevention effects
   intercept events before they happen; triggered abilities observe them
   after; the event log is the replay, the LLM-facing game log, and the
   debugging trace.
5. **State is a flat, clonable value.** No reference graphs, no `Rc`.
   `clone()` is the search primitive.
6. **Coverage is gated by verification.** A card is "supported" only when
   its DSL implementation round-trips to its Oracle text and passes its
   scenario tests.

## 4. Architecture

How the code works is described in [`docs/architecture`](docs/architecture/overview.md),
and why in [`docs/decisions`](docs/README.md#decisions). The numbered
headings here stay because code comments cite them. The text they had is in
[history](docs/history/original-design.md).

### 4.1 Crate layout (Cargo workspace)

The crates and what each does: [architecture overview](docs/architecture/overview.md).

### 4.2 Game state

[Game state and characteristics](docs/architecture/game-state.md). Why the
state is copied whole and the generator is inside it:
[decisions](docs/decisions/engine-architecture.md).

### 4.3 Game objects and characteristics

[Objects](docs/architecture/game-state.md#objects) and
[characteristics](docs/architecture/game-state.md#characteristics).

### 4.4 Continuous effects

[Characteristics](docs/architecture/game-state.md#characteristics), and
[control](docs/architecture/game-state.md#control). Delayed triggers are
under [events](docs/architecture/events.md#triggered-abilities).

### 4.5 Event pipeline

[Events, triggers and state-based actions](docs/architecture/events.md). How
a choice is made in the middle of an event:
[decisions](docs/architecture/decisions.md#questions-in-the-middle-of-an-action).

### 4.6 State-based actions and the priority loop

[Before anyone gets priority](docs/architecture/events.md#before-anyone-gets-priority),
and [casting and resolution](docs/architecture/casting-and-resolution.md).

### 4.7 The decision interface

[Decisions](docs/architecture/decisions.md), and the order of choices in
[casting](docs/architecture/casting-and-resolution.md). Why options are
listed, paid for and grouped as they are:
[the interface to players](docs/decisions/player-interface.md).

### 4.8 Hidden information and search support

[Hidden information](docs/architecture/decisions.md#hidden-information) and
[game records](docs/architecture/decisions.md#game-records).

### 4.9 Lessons taken from MTG-Ichor and rustmage (read 2026-10-30)

What was taken from them is part of the reasons in
[engine architecture](docs/decisions/engine-architecture.md). The notes as
written are in [history](docs/history/original-design.md).

## 5. Card database and ingest

[Card data](docs/architecture/card-data.md) has the files and commands.
Why the data is only needed to write cards:
[decisions](docs/decisions/card-language.md#no-downloads-to-build-or-play).

## 6. Card implementation strategy

### 6.1 Why a DSL

[Card language and coverage](docs/decisions/card-language.md), including
why it takes nothing from Forge but the general approach.

### 6.2 Shape of the DSL

[The card compiler](docs/architecture/card-compiler.md). The syntax is in
[`SYNTAX.md`](crates/antikythera-dsl/SYNTAX.md).

### 6.3 The verification gate

The aim is that a card counts as supported when four things hold:

1. **Round trip.** Its text, generated from its file, matches its Oracle
   text. Enforced by the
   [Oracle gate](docs/architecture/card-compiler.md#the-oracle-gate).
2. **Scenario tests** for each ability. Measured by `aky-cards report`, not
   enforced.
3. **Rulings coverage.** A scenario for each ruling about a concrete
   interaction. Not tracked.
4. **Fuzz survival.** `scripts/fuzz-random.sh` draws decks from every card.
   Not tracked for each card.

How the gate was built:
[history](docs/history/authoring-pipeline.md).

### 6.4 Authoring pipeline

[Adding a card](docs/development/adding-a-card.md) has the steps and tools.
How they were built, with their first results:
[history](docs/history/authoring-pipeline.md).

## 7. Testing

Fidelity is a testing problem. The test corpus is the asset; the engine
is what passes it.

### 7.1 Scenario DSL

[Testing](docs/development/testing.md#scenarios). The syntax is in
[`SYNTAX.md`](crates/antikythera-scenario/SYNTAX.md).

### 7.2 Test sources, in priority order

The plan. What is in use is in [Testing](docs/development/testing.md): scenarios
(items 2 to 4), fuzzing with `scripts/fuzz*.sh`, and `cargo test`.

1. **CR worked examples.** The CR contains ~1,200 `NNN.N` rules, many
   with "Example:" text. Every example in sections 1–7 becomes a scenario
   or an explicit "untestable" tag. Tracked as a coverage percentage.
2. **Card rulings.** Scryfall's `rulings` file: each concrete ruling for a
   supported card becomes a scenario (§6.3).
3. **Ported XMage scenarios.** XMage is MIT. We port its scenario tests
   mechanically (a converter from `CardTestPlayerBase` Java to our
   scenario DSL) for cards we support, with attribution. Where our engine
   disagrees with a ported test, we adjudicate against the CR and record
   the verdict in the test file. Forge is GPL-3.0; we do not copy its
   scripts or tests.
4. **Layer puzzles.** A hand-written suite of the canonical CR 613
   interactions: Humility + Opalescence, Blood Moon + Urborg, Conspiracy
   + Xenograft, copy of a modified permanent, Painter's Servant with
   dependency, CDA interactions, text-changing effects, timestamp vs
   dependency ordering.
5. **Property tests** (`proptest`): object conservation across zone
   changes; SBA loop reaches a fixpoint; stack never contains an object
   not in `objects`; `clone()` then replay produces an identical state;
   `view(player)` never leaks hidden information (checked by
   determinizing twice and diffing the view).
6. **Fuzzing** (`cargo-fuzz`): random agents on random decks from the
   supported pool, checking for panics, infinite loops (CR 726 draws), and
   invariant violations. Runs continuously in CI.
7. **Differential testing against XMage** via its test mode, periodically,
   as a source of candidate bugs rather than as a gate.
8. **Snapshot tests** (`insta`) of serialized states and event logs for
   regression on a fixed set of seeded games.
9. **Real games** (planned, §9.7). 17lands publishes per-turn summaries
   of human games on Arena. A turn for which the engine finds no line of
   play matching the summary is a candidate bug, as with XMage in item 7:
   a source of leads, not a gate.

## 8. Performance

### 8.1 Targets (to be validated in milestone 1)

| Metric | Target |
|---|---|
| Random-agent games/s/core, 60-card mono-red vs mono-green | ≥ 2,000 |
| `GameState::clone()` on a 20-permanent board | ≤ 5 µs |
| Characteristics recompute, 20 permanents, 10 effects | ≤ 20 µs |
| Decision enumeration at priority, typical board | ≤ 10 µs |
| Python `step()` round trip (no detach) | ≤ 20 µs |

Targets are per core on the current dev box (16 cores). If milestone 1
measurements miss by more than 3x, we revisit state layout before adding
features.

Measurements from M1 to M3 are in the
[performance log](docs/history/performance-log.md).

### 8.2 Techniques

What was learned about keeping it fast:
[performance decisions](docs/decisions/performance.md). How to measure:
[Benchmarking](docs/development/benchmarking.md).

## 9. Interfaces

### 9.1 Python (`antikythera-py`)

[Interfaces](docs/architecture/interfaces.md#python). Why actions are
positions in a list and the environment is turn-based:
[decisions](docs/decisions/player-interface.md).

### 9.2 MCP server (`antikythera-mcp`)

[Interfaces](docs/architecture/interfaces.md#mcp-server).

### 9.3 CLI (`antikythera-cli`)

[Interfaces](docs/architecture/interfaces.md); `aky --help` lists the
commands.

### 9.4 Game review (`antikythera-review`)

[Interfaces](docs/architecture/interfaces.md#review). Status notes:
[history](docs/history/interfaces.md).

### 9.5 Public benchmark site (`antikythera-bench`, working name)

Intent recorded 2026-11-17; not yet scheduled (see M7 in §11). A public
website modelled on chessbench.org and chessbench.ai: a leaderboard of
language models ranked by how well they play Magic on this engine, with
every rated game available as a replay. It fills the gap named in §2:
there is no reproducible, published full-MTG LLM benchmark.

**Tracks.**

- *Rated games.* Models play a fixed gauntlet of decks against a ladder
  of built-in agents (random, greedy, IS-MCTS once it exists) and against
  each other. Decks are built only from scenario-tested cards. Games are
  played in mirrored pairs (same seed, decks and seats swapped) to reduce
  the variance that shuffling and hidden information add. Ratings are Elo
  within the benchmark pool only; the built-in agents are the fixed
  anchors, since Magic has no equivalent of Stockfish to calibrate
  against.
- *Puzzles.* Positions written in the scenario DSL (§7.1) with an
  engine-verified solution, e.g. "win this turn". Cheap, low-variance,
  and scored exactly; the natural first track to ship.

**Harness.** A model sees its `PlayerView` as text and the numbered
legal options for the current decision (§4.7), through `antikythera-mcp` (§9.2)
or a thinner loop over the same rendering. A response that does not
resolve to a legal option is rejected, counted, and retried, as
chessbench.org does with illegal moves. An auto-pass policy (when
priority is passed without asking the model) is fixed by the benchmark
and applied identically to every model, because priority passes dominate
the decision count and so the cost. Each decision's reasoning text,
token counts, cost, and latency are stored with the `GameRecord`.

**Leaderboard.** Per model and thinking level: Elo with an interval,
win/loss rate, invalid-response rate, puzzle score, cost per game,
output tokens per game, and time per decision. Every result names the
engine and card-corpus versions it was played on. A rules fix that
could change outcomes bumps the version; affected games are flagged and
replayed rather than silently kept.

**Replays.** The review tool (§9.4) deployed read-only, with the
agent-commentary panel showing the model's reasoning beside the board.
This resolves open question 10 in favour of a deployed service once the
site exists.

**Repository boundary** (decided 2026-12-04). The benchmark lives in its
own repository, `mtgbench` (mtgbench.ai), which depends on the engine
crates by git revision; the engine never depends on it. The engine keeps
what any user of a rules engine wants: rules, cards, decks, scenarios
and puzzle files (`antikythera_scenario::PUZZLE_FILES`), the text rendering of
state, events, and options, `GameRecord` and replay, the built-in
agents, the review tool, and the seat driver (`antikythera_agents::seat`): a
`Controller` is a seat that can fail and can leave a `DecisionNote`, and
`seat::play` is the one loop over two seats, resumable after a seat's
error because the engine and the notes stay with the caller. `mtgbench`
owns what makes it a benchmark: provider clients and keys, the prompt
and answer protocol, the auto-pass and retry policy, matchmaking,
checkpoints, results, ratings, prices, and the site. Model-against-model
games are built there, on the seat driver. The `antikythera-bench` crate and
BENCHMARK.md stay here until `mtgbench` has taken them over, then go.

**Constraints.** The whole site is free and needs no login (§10).
Running costs may be subsidized by donations or sponsors but nothing is
gated on them. Text-only cards, no images. Human play against bots is
out of scope (decided 2026-11-17): model-backed opponents are too
expensive to offer, and a hosted place to play Magic carries more
licensing exposure than a benchmark does (§10).

### 9.6 Formats, matches, and events

**Deck validation (`antikythera-formats`, built 2026-11-24).** A deck list is a
main deck and a sideboard by card name (`Deck::parse` reads the text
form Magic Online, Arena, and deck sites export). Validation answers two
questions and keeps them apart:

- *Is the deck legal in the format?* `check_constructed` applies deck
  size (60 or more), sideboard size (15 or fewer), the format's card
  pool and ban list, and the copy limit over main deck and sideboard
  together: four, one for a restricted card, any number for basic lands
  and "a deck can have any number of cards named", seven and nine for
  Seven Dwarves and Nazgûl. `check_limited` applies the 40-card minimum
  and checks the deck against the cards the player opened or drafted,
  with the five basic lands free.
- *Can the engine play it?* `check_implemented` lists the cards with no
  definition in the pool; `resolve` turns a deck into `CardRef`s.

Every check returns all its problems, each worded with the card and the
numbers, because the consumer that matters is an agent in a
submit-and-fix loop.

Card legality is a table, `data/formats/legality.tsv`, generated from
the Scryfall snapshot by `aky-cards legality` and committed (about 1 MB:
a name, a status letter per format, a copy limit), so validation needs
no snapshot at run time. Formats: Standard, Pioneer, Modern, Legacy,
Vintage, Pauper, Historic, Timeless. A table describes one date, the
snapshot's. An event of another date needs another table: Scryfall
gives only current legality, so a past Standard has to be built from
set lists and that date's ban list, which waits for the printing-level
data limited play needs anyway. `aky deck-check <file> --format <f>` is
the command-line front.

Not built yet: a companion's deck-building condition (it belongs with
declaring a companion, in the match layer).

**Still to build, in order** (M8):

1. *Matches.* Best-of-N between two decks with sideboards: sideboarding
   between games as a decision, play/draw choice by the loser, a draw
   result, and a turn or decision cap that ends a game that would not
   end. `antikythera-core` gains the sideboard as cards outside the game that
   wishes, companion, and learn can reach.
2. *Tournaments.* An event is a sequence of stages (Swiss rounds, a cut,
   single elimination), each with its own format, so a Pro Tour (draft
   and constructed rounds, a day-two cut, a seeded top 8) is data, not
   code. Pairings, byes, drops, tiebreakers (match points, opponents'
   match-win %, game-win %, opponents' game-win %). Seeded, and the
   state is saved after every match so a run with model players can
   stop and resume.
3. *Deck building.* An agent is given a format and submits a deck until
   it validates: a card-search tool over the playable pool and the
   checks above as the reply.
4. *Sealed*, then 5. *booster draft.* Both need per-set printings,
   rarities, and pack contents (MTGJSON set files; today's snapshot is
   one record per Oracle card), and every card of a set implemented. A
   cube of implemented cards needs neither and can come first. Draft
   also needs a pick interface for agents, apart from the in-game
   `Agent::choose`.

### 9.7 Reconstructing games from observed data (`antikythera-reconstruct`, planned)

Intent recorded 2026-12-19; not scheduled (M9 in §11). Turn partial
records of real games into engine game records. The first source is the
17lands public replay data. There are two uses: real human games as an
outside check on our rules (§7.2), and states from human games for
mtgbench's winner prediction.

**What 17lands publishes** (read 2026-12-19). Gzipped CSV, one file per
set and event type, 38 Limited sets from Kaldheim (2021) on; no
constructed. One row is one game, seen by one player (the user):

- *Per game:* the user's deck and sideboard, each mulligan hand and the
  kept hand, who was on the play, ranks, the number of turns, and who won.
- *Per turn:* cards drawn (the user's by identity, the opponent's as a
  count), lands played, spells cast, abilities used, attackers, blockers,
  blocked and unblocked creatures, combat damage taken, creatures killed
  in and out of combat, and mana spent.
- *At each end of turn:* lands, creatures and other permanents on each
  side, the user's hand, the opponent's hand size, and both life totals.
- Cards are Arena ids, mapped to names by a published `cards.csv`.

It does not give the order of actions in a turn, targets, modes, X
values, which blocker blocked which attacker, tapped state, counters,
attachments, graveyard, exile, library order, or the opponent's hand and
deck. Whether tokens appear in the end-of-turn lists is not verified.
Columns stop at 30 turns per player. These are not transcripts and cannot
be replayed as they stand.

17lands' per-game replay pages load Arena's own game-state messages,
which have all of the above. They are not downloadable in bulk and
17lands discourages scraping, so they would need permission. A player's
own Arena `Player.log` has the same messages.

**Observed game.** A source-neutral input format: the known decks, and
for each turn what was seen to happen and a checkpoint of what was seen
at its end. One adapter per source fills it. The 17lands adapter lives
here, because the rules check needs it and the engine never depends on
mtgbench. An Arena-log adapter could follow.

**Reconstruction.** A search, in code, with no model in the loop:

- *Setup.* The whole game is read first. The user's draws are forced to
  the cards the data names. The opponent is given every card they are
  later seen to play or discard, in hand by the turn it is needed; the
  rest of their hand and library are inert placeholder cards. A turn in
  which an effect looks at a placeholder (a reveal, a mill) is flagged.
- *Per turn.* The actions are known; their order and the choices in them
  are not. The search tries the legal orders and choices, runs each on
  the engine, and keeps the lines whose results match the turn's figures
  (damage, deaths, mana spent, life) and its end-of-turn checkpoint.
  Tokens, counters and graveyards are not guessed: they follow from
  running the cards.
- *Across turns.* A choice that fits now may fail a later checkpoint (an
  aura put on the wrong creature changes a later combat). The search then
  backtracks to it, using the engine's state snapshot and restore.
- *Order of guesses.* Fixed rules, likeliest first: removal at the
  creature that died that turn, an aura on its caster's own creature.
- *Budget.* A fixed number of branches per game, then the game is given
  up and logged with the turn and the reason.

**Uncertainty.** Some choices leave no trace, so more than one line can
survive. Where it is affordable the surviving lines are compared: a fact
they all share is certain, and a fact they differ on is marked uncertain
in the output. What was cast and who attacked is what the human did;
targets and order are inferred and are not human labels.

**Output.** A game record for each reconstructed game, or for the turns
reached before a failure, with the uncertain facts marked, and a failure
log. A failed turn is either a gap in the data or an engine bug, so the
log is a list of bug leads and of cards to author, worked the way
coverage waves are (§6.4). Games that reconstruct will skew short and
simple; any use of them as a sample has to say so.

**What the engine needs.**

- Forced draws: scry and shuffle results are not in the data, so a draw
  is named, not read from a library order.
- Placeholder cards for hidden information.
- A game record that can carry both. Today a record is a seed, decks and
  actions (§4.8).
- A position as data (not only scenario text, §7.1), and a record that
  starts from one. Puzzle records need the same.

**Division with mtgbench.** The engine owns the observed-game format, the
adapters, the search, and the records. mtgbench owns which reconstructed
games and states it uses, its rule on uncertain facts, scoring,
attribution on the site, and publishing. It reads reconstructed human
games as it reads model games: records from a pinned engine revision.

**Running it.** Each game is independent, so a run spreads over cores and
costs only compute. Runs are bounded and kept clear of cargo builds, as
the scenario suite is. The 17lands files are fetched on demand into a
gitignored directory and are not committed (§10).

## 10. Data, licensing, and attribution

- **Our code:** MIT (decided 2026-10-29), with an explicit statement in
  `LICENSE` and `README.md` that card names, Oracle text, rulings, and
  the Comprehensive Rules are property of Wizards of the Coast and are
  not covered by the code licence. This is the practice of arcana,
  Majik, MageZero and others.
- **Fan Content Policy** notice, verbatim, in README and the MCP server's
  `server/discover` metadata: "[Title] is unofficial Fan Content
  permitted under the Fan Content Policy. Not approved/endorsed by
  Wizards. Portions of the materials used are property of Wizards of the
  Coast. ©Wizards of the Coast LLC."
- **No card images, set symbols, mana symbols as trademarks, or WotC
  logos** are distributed. Historical enforcement (Cockatrice 2013, Card
  Conjurer 2022, proxy sites 2023) has targeted images, art, and
  trademarks; Forge and XMage have shipped Oracle text for over a decade
  without challenge.
- **Scryfall terms:** the project must stay free with no paywall or
  registration gate; must add value beyond repackaging; must not be used
  "to create new games" (we implement Magic, not a new game); must set
  `User-Agent`. Scryfall and MTGJSON data are fetched on demand by
  `aky-cards ingest` into a gitignored directory pinned by a committed
  lockfile (§5); they are not vendored, which keeps the repository small
  and mirrors Cockatrice's post-2013 posture. The DSL corpus (our own
  work product) is vendored and is what the engine actually ships.
- **MTGJSON** data is MIT. **XMage** tests are MIT and may be ported with
  attribution. **Forge** is GPL-3.0 and is read for understanding only.
- **17lands** public datasets (§9.7) are CC BY 4.0, which requires
  attribution wherever results built on them are published. 17lands also
  reserves the right to ask anyone to stop using its data. The files are
  fetched on demand and not committed. Its per-game replay pages are not
  under that licence and are not scraped. Read 2026-12-19.
- The IP status of Oracle text itself is unaddressed by any source we
  found; we treat it as WotC copyright used under the Fan Content Policy.
- **Benchmark site (§9.5).** The Fan Content Policy requires content to
  be free: no payment, subscription, or registration to access it.
  Donations (the FAQ names Patreon), ad revenue, and clearly labelled
  sponsors are allowed so long as they do not restrict access, so no
  patron-only results or replays. Read 2026-11-17, the policy's FAQ also
  appears to exclude "game mechanics" from what it licenses and its
  rules say not to use Wizards' IP "in other games". If so, the engine
  and anything playable built on it rest on general IP law and on the
  tolerance Forge and XMage have had, not on the policy, and the notice
  above overstates our footing. To be verified against the full policy
  text before the site launches (open question 13).

## 11. Roadmap

Each milestone has an acceptance test. Nothing is "done" without it.

What was done and measured, by date: [M0 to M4](docs/history/milestones.md),
[M5's coverage waves](docs/history/coverage-waves.md).

**M0: Skeleton and data (1–2 weeks)**
- Workspace, CI, `aky-cards ingest` (Scryfall + MTGJSON), CR vendored,
  Academy Ruins example extraction.
- Accept: `cargo test` green; `aky-cards stats` prints pool sizes
  matching Scryfall within 1%.

**M1: Core loop with vanilla cards (4–6 weeks; started 2026-10-30)**

- Zones, turn structure (CR 500–514), priority (CR 117), stack and
  resolution (CR 608), casting steps (CR 601), mana and payment
  canonicalization, combat (CR 506–511) including damage assignment
  order, SBA loop (CR 704), mulligans (CR 103.5), decision interface,
  chance nodes, seeded determinism, event log, `GameRecord` format with
  re-simulation (`antikythera-cli replay`).
- Cards: basic lands, vanilla and French-vanilla creatures with evergreen
  evasion keywords, burn, simple pump, simple removal.
- Agents: random, greedy.
- Accept: 10k random-agent games with zero panics; CR 500–514 and 704
  examples pass; performance targets measured and recorded.

**M2: Continuous effects and the event pipeline (6–8 weeks; started 2026-11-14)**

- CR 613 layers with dependency, CDAs, copy effects (CR 707), LKI,
  replacement and prevention (CR 614–616), triggered abilities including
  ordering and "look back" (CR 603), delayed triggers, auras and
  equipment, counters, planeswalkers, tokens, emblems.
- Accept: layer puzzle suite passes; CR 603, 608, 611–616, 700–707
  examples pass; fuzz clean.

**M3: DSL, authoring pipeline, scenario DSL (6–8 weeks; started 2026-11-17)**

- `antikythera-dsl` with round-trip printer; `antikythera-scenario` runner; XMage test
  converter; `aky-cards author`.
- Accept: 500 Pauper cards supported through the gate; 1,000 ported
  XMage scenarios passing or adjudicated.

**M4: Python, MCP, and review (4–6 weeks)**
- `antikythera-py` with PettingZoo AEC env and batch simulation; `antikythera-mcp`
  stdio and HTTP; `antikythera-cli`; `antikythera-review` v1 with store, game list, and
  step-by-step playback with the event log and legal option list.
- Accept: a masked-PPO self-play run on a fixed Pauper matchup trains
  without env errors at ≥ 10k steps/s on 16 cores; Claude Code plays a
  complete game via MCP; that game is opened in the review UI and
  stepped through from a recorded `GameRecord`.

**M5: Coverage and hardening**
- Pauper to ≥ 95% supported; Standard snapshot; modal and multi-face
  cards; remaining CR 702 keywords; IS-MCTS baseline agent; published
  benchmark harness.
- Accept (added 2026-11-17): ≥ 95% of Pauper-legal cards supported
  through the gate; multi-face cards (adventure, transform, split, and
  the rest Pauper uses) in the grammar and the engine; the IS-MCTS agent
  beats the greedy agent over a fixed matchup set; the benchmark harness
  published. After M5, Pauper coverage is maintenance per new set.
- Coverage order after Pauper (revised 2026-11-20): Standard, then
  Modern, then the full Arena card pool excluding Alchemy (digital-only
  rebalanced cards and Alchemy sets). Arena is not a legality format in
  the snapshot; its pool is Scryfall's `games` containing "arena" minus
  Alchemy. Baselines at the revision: Standard 30.9%, Modern 39.0%.
- Efficiency review (2026-11-20), same acceptance bar. The order above
  is the order in which pools must reach their target, not a rule that
  one pool is finished before the next is touched: features are picked
  by cards unlocked across Pauper, Standard, and Modern together, since
  Pauper's remaining buckets hold 8 to 18 cards each and Standard's 20
  to 57 (sagas, the prepare layout, Plot, Station), most of which count
  for Modern too. The template author (`aky-cards author --write`) runs
  for every target format after each wave; a dry run found 16 Pauper,
  196 Standard, and 1,421 Modern cards it can already write with no
  model. Each agent's model is set explicitly: Opus for all of them,
  after a matched 40-card trial in which Sonnet accepted 11 cards to
  Opus's 18 for the same token count. Feature agents no longer
  read this document, and each is told what the others are building so
  a primitive is built once. The procedure, briefs, and census scripts
  are in `scripts/coverage/`.

**M6: Arena parity (after M5)**
- Support the cards available on MTG Arena (Standard, Alchemy-free
  Historic and Timeless pools as Scryfall lists them), so any Arena deck
  can be played. The size of that pool and the share already supported
  are measured at the start of M6, and the accept line set from them.

**M7: Public benchmark site (after M4; not scheduled)**
- `antikythera-bench` (§9.5): LLM harness with cost and token logging, the
  puzzle track, rated games against the agent ladder, rating pipeline,
  leaderboard, and public read-only replays.
- A command-line prototype of the harness against the built-in decks
  can precede M4; its purpose is to measure cost per game and decisions
  per game, the main unknowns.
- Accept: at least five models rated on both tracks with published
  methodology; every rated game opens as a replay; a second run of the
  same model lands within the stated rating interval.

**M8: Formats and events (started 2026-11-24, alongside M5)**
- §9.6: deck validation, then matches, tournaments, deck building by
  agents, sealed, and booster draft.
- Done: deck validation (`antikythera-formats`, `aky deck-check`, `antikythera-cards
  legality`).
- Accept: a seeded 32-player Swiss with a top 8, best-of-three with
  sideboards, runs to a final standings table with baseline agents and
  reproduces from its seed; the same event structure runs a draft stage
  when a fully implemented set (or cube) is available.

**M9: Reconstruction from observed games (not scheduled)**
- §9.7: the observed-game format, the 17lands adapter, forced draws and
  placeholder cards, and the search.
- Starts with a pilot: one fully implemented set, a few thousand games.
- Accept: the pilot reports the share of turns and of whole games
  reconstructed, the reasons for the rest by category, and games per
  core-hour; a reconstructed record re-simulates to the same states.

## 12. Open questions

1. **Flat clone vs. structural sharing.** Decided for flat clone and
   confirmed by M1 measurement (2.8 µs per clone mid-game, under the
   5 µs target). Revisit only if M2's effect rows change the picture.
2. **Attack/block declaration as sets vs. incremental.** Sets are
   cleaner for RL masking; combinatorial on wide boards. Proposed hybrid
   in §4.7; validate with the fuzzer on token decks.
3. **Mana payment granularity.** Canonical plans by default; is the
   fine-grained mode needed for correct play in Pauper? Probably rarely.
4. **DSL surface syntax.** Resolved 2026-11-17 (M3 slice 1): block
   per card, one statement per line, effects as a controlled English of
   verb phrases whose sentence structure the printer reproduces (§6.2).
   Chosen over Forge-like `Field:Value` for reviewability and over
   free-form English because every construct must compile to a closed
   primitive set; the 138-card port and the round-trip gate validated it.
5. **Round-trip strictness.** Exact Oracle match may be unachievable for
   older or oddly templated cards. Measure the hit rate on Pauper before
   deciding the allowlist policy.
6. **Observation encoding ownership.** Engine-side default vs.
   Python-side only. Default engine-side (fast, consistent), with a raw
   escape hatch.
7. **Commander and multiplayer.** APNAP ordering (CR 101.4) and
   multiplayer SBAs are designed in but untested until a later milestone.
8. **Licence choice.** Resolved: MIT (2026-10-29).
9. **Review UI frontend stack.** Resolved: one static page of plain
   JavaScript ([why](docs/decisions/player-interface.md#reviewers-see-everything)).
10. **Review tool hosting.** Local-only in v1. If games are to be shared
   with people outside the machine, it becomes a deployed service and
   needs a decision on access control and on where game records live.
   The benchmark site (§9.5) makes it a public read-only service.
11. **Benchmark rating method.** How many mirrored pairs give a stable
   Elo given Magic's variance, and whether model-vs-model games are
   affordable or the ladder of built-in agents has to carry the rating.
   Needs the cost-per-game measurement from the M7 prototype.
12. **Benchmark auto-pass policy.** Which priority passes are taken
   without asking the model. Too few and games cost too much; too many
   and the benchmark makes decisions the model should have made (holding
   up an instant, responding on the stack).
13. **Licensing footing for the site.** Whether the Fan Content Policy
   covers a rules engine and a benchmark built on it (§10), whether the
   README notice should change, and whether a name containing "MTG" is
   acceptable. Decide whether to ask Wizards for written permission
   before launch.
14. **How to support Jev.** (Raised 2026-12-15; a 1.0 requirement,
   `docs/v1-requirements.md`.) Jev is TypeSafe's model
   (https://typesafe.ai): not a chat model, it takes a `state` and typed
   questions (yes/no, choice, score) and returns typed answers with
   probabilities, at $0.042 per million input tokens with free output
   and a stated 70 to 500 ms per request. Its speed and price make it a
   candidate for filling a simulated field (§9.6). Decided: it is called
   through TypeSafe's own API (`POST /v1/systemone`), not OpenRouter, as
   a third provider in `antikythera-bench`. To find out by experiment:
   - Whether one choice question per decision (the game as the state,
     the legal options as the choices) plays well enough. TypeSafe says
     Jev suits atomic questions and that anything needing extended
     reasoning should be decomposed.
   - If not, how to break a decision down: narrower questions asked
     together against one state (is there lethal, should this creature
     attack, is this spell worth a card now), with the engine combining
     the answers, or a sequence of questions that narrows the options.
   - How to render the state: the text `antikythera-mcp` serves, or a
     structured object.
   - Whether to take the top choice or sample from the returned
     probabilities, so that a field of Jev players does not all play
     alike.
   - Tokens, cost, and latency per game as measured, and the
     organisation's rate limits, which TypeSafe does not publish.
   The measure is a rated run against random, greedy, and IS-MCTS.
   Below greedy, a single question per decision is not worth fielding.
15. **Reconstruction from 17lands data (§9.7).** (Raised 2026-12-19.) To
    find out by the pilot: the share of games that reconstruct; whether
    tokens appear in the end-of-turn lists; our card coverage of the 38
    Limited sets; how often more than one line survives; and the cost
    per game. Separately: whether to ask 17lands for the full replay
    data.

## 13. Sources

Comprehensive Rules: https://magic.wizards.com/en/rules (txt effective
2026-09-25). Academy Ruins API: https://api.academyruins.com/docs.
Scryfall: https://scryfall.com/docs/api, /bulk-data, /rate-limits,
/cards, /layouts, /rulings. MTGJSON: https://mtgjson.com.
Fan Content Policy: https://company.wizards.com/en/legal/fancontentpolicy.

Forge: https://github.com/Card-Forge/forge and its Card-scripting-API
wiki. XMage: https://github.com/magefree/mage. phase:
https://github.com/phase-rs/phase. arcana:
https://github.com/levineuwirth/arcana. rustmage:
https://github.com/altf4/rustmage. MTG-Ichor:
https://github.com/lcmaier/MTG-Ichor. cantrip-rs:
https://github.com/cantrip-rs/cantrip-rs. Argentum Engine:
https://github.com/wingedsheep/argentum-engine. mage-bench:
https://github.com/GregorStocks/mage-bench. ChessBench (models for the
benchmark site, §9.5): https://chessbench.org, https://chessbench.ai.
MageZero:
https://github.com/WillWroble/MageZero. WotC on Arena's rules parser:
https://magic.wizards.com/en/news/mtg-arena/on-whiteboards-naps-and-living-breakthrough.

Papers: Cowling, Ward & Powley, "Ensemble Determinization in MCTS for
MTG", IEEE TCIAIG 2012. Cowling, Powley & Whitehouse, "Information Set
MCTS", IEEE TCIAIG 2012. Churchill, Biderman & Herrick, "Magic: The
Gathering is Turing Complete", arXiv 1904.09828. da Costa Cunha et al.,
"Causal RL for Complex Card Games: An MTG Benchmark", arXiv 2605.06066.
Licato, Fields & Hollis, "Code Generation for Collectible Card Games with
Complex APIs", FLAIRS-36 2023.

Tooling: PyO3 0.30.1 https://pyo3.rs; maturin 1.15.0; PettingZoo 1.27.0
https://pettingzoo.farama.org/api/aec/; Gymnasium 1.4.0; OpenSpiel 2.0.2
`spiel.h`; MCP spec 2026-07-28
https://modelcontextprotocol.io/specification/2026-07-28; rmcp 3.7.0
https://github.com/modelcontextprotocol/rust-sdk; Rust 1.99.1, edition
2024. Crates: slotmap 1.1, smallvec 1.16, rayon 1.12, postcard 1.1,
rkyv 0.8, proptest 1.12, cargo-fuzz 0.13, criterion 0.8, insta 1.49,
logos 0.16, chumsky 0.13.
