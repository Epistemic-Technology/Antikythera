# Antikythera: Design Document

Status: draft v0.3, 2026-10-30 (v0.1 2026-10-24, v0.2 2026-10-29)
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
   legal option set, wait. Chance (shuffles, coin flips) is a decision
   made by a distinguished chance player, so a game is fully determined
   by its action history. This is the OpenSpiel model.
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
   scenario tests. Unsupported cards are rejected at deck-load time.

## 4. Architecture

### 4.1 Crate layout (Cargo workspace)

```
antikythera/
  crates/
    antikythera-core/      rules engine: state, events, layers, turn structure, decisions
    antikythera-dsl/       card DSL: lexer, parser, AST, pretty-printer (round-trip)
    antikythera-cards/     card database: Scryfall/MTGJSON ingest, DSL corpus, loader
    antikythera-formats/   deck lists, format legality, deck validation (§9.6)
    antikythera-agents/    baseline agents: random, greedy, flat MC, IS-MCTS
    antikythera-sim/       batch simulation, fuzzing harness, benchmarks
    antikythera-scenario/  scenario test DSL and runner
    antikythera-py/        PyO3 bindings, PettingZoo AEC env
    antikythera-mcp/       rmcp server (stdio and streamable HTTP)
    antikythera-review/    game record store and web playback server (§9.4)
    antikythera-reconstruct/  observed games to game records (§9.7; planned)
    antikythera-cli/       human/debug CLI
  data/
    sources.lock   pinned Scryfall and MTGJSON snapshot (committed)
    formats/       format legality table from the snapshot (committed)
    scryfall/      fetched bulk data (gitignored)
    mtgjson/       fetched enumerations (committed: old builds can't be refetched)
    cr/            Comprehensive Rules txt (pinned version)
    cards/         DSL card files, one per Oracle name, by first letter
    scenarios/     scenario tests
```

M0 scaffolds `antikythera-core`, `antikythera-dsl`, `antikythera-cards`, `antikythera-scenario`,
`antikythera-agents`, `antikythera-sim`, and `antikythera-cli`. `antikythera-py`, `antikythera-mcp`, and
`antikythera-review` are added in M4 when they have something to bind to.

`antikythera-core` has no async runtime, no I/O, no card-text knowledge. It
depends only on `antikythera-dsl`'s AST types (effects, costs, conditions). Card
text lives entirely in `antikythera-cards` as data.

### 4.2 Game state

```rust
pub struct GameState {
    version: u64,                 // bumped on every mutation; cache key
    rng: ChaCha8 state,           // seeded; only consulted at chance nodes
    players: [PlayerState; N],
    objects: SlotMap<ObjId, GameObject>,   // every card, token, copy, ability-on-stack, emblem
    zones: Zones,                 // per-zone ordered SmallVec<ObjId>; library/graveyard order matters
    stack: SmallVec<[ObjId; 8]>,
    effects: Vec<ContinuousEffect>,        // active continuous effects with layer+timestamp
    delayed_triggers: Vec<DelayedTrigger>,
    turn: TurnState,              // active player, phase/step (CR 500), priority holder, passes
    combat: Option<CombatState>,  // attackers, blockers, damage assignment order
    pending: Pending,             // what the engine is waiting on (decision, triggers to order, SBA loop)
    lki: LkiStore,                // last-known information for objects that left zones (CR 113.7a, 608.2h)
    timestamp_counter: u64,
    log: EventLog,                // append-only; optionally truncated for speed
}
```

Decisions taken:

- **Arena with generational keys** (`slotmap`). Object identity is an
  `ObjId`; an object that changes zones becomes a *new object* with a new
  id (CR 400.7), and the old id is retained in `lki` so effects that need
  last-known information can find it.
- **Full clone, not undo.** State is a handful of `Vec`s of small structs;
  cloning is a memcpy-scale operation. We measure this early (§8). If
  clone cost dominates we can move specific large structures to
  `Arc::make_mut` copy-on-write without changing the API. Undo stacks are
  not worth the complexity given SBA cascades and layer recomputation.
- **Deterministic RNG at chance nodes only.** Shuffling, coin flips and
  random choices are exposed as `Step::Chance { outcomes }`. Agents, test
  harnesses and determinizers may override the outcome. A default
  `Engine::step_auto` samples from the seeded RNG so simple callers never
  see chance nodes.

### 4.3 Game objects and characteristics

```rust
pub struct GameObject {
    printed: CardRef,             // index into the card database (immutable)
    kind: ObjKind,                // Card | Token | Copy | SpellCopy | AbilityOnStack | Emblem
    owner: PlayerId,
    zone: Zone,
    // mutable per-object facts that are inputs to layers, not outputs:
    counters: Counters,
    damage: u32,
    tapped: bool, flipped: bool, face_down: bool, phased_out: bool,
    attached_to: Option<ObjId>,
    controller_base: PlayerId,
    timestamp: u64,
    chosen: ChosenValues,         // X, chosen colour, chosen creature type, modes, etc.
}
```

Current characteristics are produced by
`fn characteristics(&self, id: ObjId) -> &Characteristics`, which computes
on a cache miss (keyed by `state.version`) using the CR 613 algorithm:

1. Start from the printed characteristics (or the copiable values when a
   copy effect applies: layer 1, CR 707).
2. For each layer 1 through 7 (with 7a–7d sublayers), collect the active
   effects for that layer, order them by timestamp, then apply the CR
   613.8 dependency rule: an effect that would change what another effect
   applies to, or does, is applied after it. Dependency is computed per
   layer, per recomputation, with a cycle fallback to timestamp order
   (CR 613.8c).
3. Characteristic-defining abilities (CDAs) apply in layer 7a and are
   evaluated against the state as it exists after layer 6.

Because every effect-bearing decision in the engine goes through this one
function, Humility plus Opalescence and other textbook layer puzzles are
handled by construction. We will encode the CR's own worked examples and
the well-known judge puzzles as tests on day one of the layer work.

Caching: a per-state `HashMap<ObjId, (version, Characteristics)>`. A
batch recompute of all battlefield objects is done once per
`version` change in practice, since SBA checks touch everything.

Since M2 slice 5 the cache is keyed on a second counter, `cversion`,
bumped only by changes that can alter derived characteristics (the
battlefield's membership, counters, stored continuous effects,
attachments, control, copy effects, and graveyards, which feed
Tarmogoyf's defining ability); damage, life, tapping, mana, and draws
leave it alone, so a trigger-heavy board no longer recomputes every
object on every event. The discipline this needs (every such change
goes through `cbump`) is checked in debug builds: a sample of cache
hits is recomputed from scratch and compared, and the corpus and the
debug fuzz runs exercise it. It caught one miss on the first run (Aura
attachment on resolution).

Copy effects (layer 1, CR 707) are not stored as effects at all. A
`GameObject` carries `def`, the definition whose copiable values it has,
alongside `card`, the physical card; they differ only while a copy
effect applies, and the layers start from `def`. Everything that reads
the object's name, abilities, or precomputed flags reads `def`, so a
Clone copying Siege-Gang Commander triggers, counts as a trigger source,
and meets the legend rule as the card it copies, with no special cases;
leaving the battlefield it is its card again (CR 400.7, 707.?). "Except"
clauses (CR 707.9b) are a third field naming the definition whose
`copy_except` (subtypes, keywords, abilities) joins the copiable values,
so a Clone copying a Phantasmal Image inherits the Illusion type and the
sacrifice trigger. "Enters as a copy of" is chosen as the spell resolves,
set on the stack object, and carried through the zone change, so the
copied card's own "enters with" effects apply (CR 614.12). Characteristic-
defining abilities (CR 604.3) are static abilities whose parts are
`CdaPt` (layer 7a, evaluated against the working characteristics after
layer 6, so Urborg's Swamps count for Nightmare) or `CdaColors` (layer 5);
they take timestamp 0 within their layer (CR 613.2), which is also why
Transguild Courier stays all colors under Humility.

Planeswalkers (CR 306, M2 slice 6) are permanents like any other: their
loyalty is a counter kind (`CounterKind::Loyalty`) put on them as they
enter (CR 306.5b, in `move_object_now`), removed by damage (CR 120.3c, in
`deal_damage_now`, which marks damage only on creatures), and checked by
the state-based action of CR 704.5i. A loyalty ability is an activated
ability whose `Cost::loyalty` is nonzero: sorcery speed, one per
planeswalker per turn (`GameState::loyalty_activated`, cleared at turn
start), payable only with enough loyalty for a −N cost (CR 606.5).
Emblems (CR 114) are objects of `ObjKind::Emblem` in the command zone,
listed in `GameState::emblems`; the layer pass takes them as sources of
static abilities but never as affected objects. X (CR 107.3) is chosen as
part of casting and kept on the spell object (`GameObject::x`); effect
amounts are `Num`, a constant or X, and the entering-with-counters
replacement reads X from the spell as it enters (Endless One).

### 4.4 Continuous effects

```rust
pub struct ContinuousEffect {
    source: ObjId,
    layer: Layer,                 // L1Copy, L2Control, L3Text, L4Type, L5Color, L6Ability, L7a..L7d
    timestamp: u64,
    duration: Duration,           // UntilEndOfTurn, WhileOnBattlefield(src), UntilEvent(..), Permanent
    affected: AffectedSet,        // Static(SmallVec<ObjId>) for "locked in" sets (CR 611.2c), or Predicate(Filter)
    modification: Modification,   // SetPT, ModifyPT, AddAbility, RemoveAbilities, AddType, SetColor, ChangeController, ...
    condition: Option<Condition>,
}
```

Effects from resolving spells lock their affected set at resolution
(CR 611.2c); static abilities use a predicate re-evaluated at each
recomputation (CR 611.3). Both are first-class so the distinction is in
the data, not in special cases.

Control (layer 2) is the one layer not derived into `Characteristics`:
the rest of the engine reads `GameObject::controller` directly, so
`sync_control` (M2 slice 4) writes layer 2 into that field from the owner
plus every control-changing effect in timestamp order. It runs when such
an effect is created, when "until end of turn" effects end, and before
each state-based-action check, and is gated to nothing by counts of
control sources and effects on boards without any. A permanent whose
controller changes leaves combat (CR 506.4) and loses "controlled since
the turn began" (CR 302.6).

Delayed triggered abilities (CR 603.7, M2 slice 5) are a list on the
state of (controller, `StackAbility`): the ability is a triggered ability
registered in the pool (not printed on any card) and the object it is
about travels as the ability's triggering object. The ability carries
the definition of its source, so it still has a name once Flickerwisp
has died or Otherworldly Journey is in the graveyard. Each fires once at
its step and is removed; its effects refer to the object through
`Recipient::SameObject`, which finds it only if it has not changed zones
since (CR 400.7), so a token copy that died before the end step is not
sacrificed twice.

### 4.5 Event pipeline

```rust
pub enum Event {
    MoveZone { obj, from, to, cause },
    DealDamage { source, target, amount, combat: bool },
    Tap(ObjId), Untap(ObjId),
    DrawCard { player, n },
    GainLife { player, n }, LoseLife { player, n },
    AddCounters { obj, kind, n },
    Cast { spell }, Resolve { obj }, Counter { obj },
    BeginStep(Step), EndStep(Step),
    Attack { attacker, target }, Block { blocker, attacker },
    // ...
}
```

Applying an event is a three-stage pipeline:

1. **Replacement and prevention** (CR 614, 615). Collect applicable
   replacement effects; if more than one, the affected player (or the
   controller of the affected object) chooses which to apply first
   (CR 616.1) as a `Decision`. Each replacement effect applies at most
   once per event (CR 614.5). Self-replacement effects apply first
   (CR 614.15). The result is zero or more replacement events, which
   re-enter stage 1.
2. **Apply.** Mutate state, bump `version`, append to log.
3. **Trigger detection** (CR 603). Every triggered ability whose trigger
   condition matches the applied event is marked as triggered, using
   "look back in time" semantics for leaves-the-battlefield triggers
   (CR 603.10), which read from `lki`.

Triggered abilities are put on the stack the next time a player would
receive priority, after SBAs (CR 117.5, 603.3). When one player controls
several, they choose the order (CR 603.3b) as a `Decision`.

**Status 2026-11-15 (M2 slice 3):** all three stages are implemented.
Stage 1 lives in `antikythera-core/src/engine/replace.rs`: an event that can be
replaced (damage, life gain, a draw, a zone change, counters) is a
`Proposed` value that goes through `GameState::propose`, which collects
every applicable replacement or prevention effect, applies them one at a
time (each at most once per event, CR 614.5), and performs what is left.
Effects come from the static abilities of battlefield permanents
(`AbilityDef::Replacement`, read from current characteristics so Humility
removes Phantom Tiger's shield), from the entering permanent's own
"enters with" abilities (CR 614.1c; the CR 614.12 look-ahead through
continuous effects is not modelled), and from effects stored by resolved
spells (`GameState::replacements`: Fog's turn-long prevention, damage
shields with a remaining amount per CR 615.7). When one event becomes
several (draw two instead of one) each happens in turn with its own
replacement check (CR 614.11a), so effects that become applicable only
after another applied get their chance (CR 616.2). "Can't" effects
(Skullcrack: players can't gain life, damage can't be prevented) are
stored rules, not replacement effects (CR 614.17); unpreventable damage
still runs prevention effects for their side effects without reducing a
shield (CR 615.12). When two or more effects apply to one event the
affected player (or the affected object's controller) chooses which
applies first (CR 616.1) through `DecisionKind::ChooseReplacement`. That
choice arises in the middle of applying an event, where the state machine
cannot pause; rather than restructure every effect into a resumable queue,
the engine records the question, lets the first option stand, and
`Engine::advance` rolls the state back to a snapshot taken before the
action and replays the action with the answer. The snapshot (a
`GameState` clone, about 3 µs) is taken only when two or more replacement
sources exist, so ordinary boards pay nothing; the replay is deterministic
because the RNG is part of the state. Since M2 slice 5 the same mechanism
serves "you may" clauses and "enters as a copy of" (CR 707), gated by a
precomputed per-ability "asks a question" flag on whatever is on the
stack; several questions in one action (a Clone copying a legend, then
the legend rule) are answered in sequence by the recorded answers. Modes,
by contrast, are chosen as the spell is cast (CR 601.2b) through an
ordinary `Flow::ChoosingMode` state before targets, since there the
engine can pause.

Stage 3: `GameState::emit` is the single chokepoint: every event runs
`detect_triggers` before it is logged, so detection works with logging
off. A card's triggered abilities are
`AbilityDef::Triggered { trigger: TriggerSpec, condition, targets,
effects }`; `TriggerSpec` names the event kind and what it watches (`This`
or an `ObjFilter`). Detection reads abilities from *current*
characteristics, so Humility stops triggers. Leaves-the-battlefield
triggers look back (CR 603.10): the object that left is read from `lki`,
and during a batch of simultaneous zone changes (the SBA loop) the whole
battlefield is snapshotted into `GameState::lookback` first, so Blood
Artist sees a creature that dies alongside it. Triggered abilities wait in
`pending_triggers`; `Flow::Priority` puts them on the stack in APNAP order
before anyone receives priority, with `Flow::OrderTriggers` /
`DecisionKind::OrderTriggers` when a player has several (each choice puts
one on the stack; the first chosen resolves last). An ability on the stack
is a `GameObject` of `ObjKind::Ability` carrying a `StackAbility` (ability
id, source id, triggering object and player); its targets are chosen
through the same `Flow::Casting` path as a spell's (CR 603.3d; an ability
with no legal target is removed instead), and it resolves through
`resolve_ability`, which re-checks intervening "if" clauses (CR 603.4) and
target legality. Effects name who they act on with `Recipient` (`Target(n)`,
`You`, `EachOpponent`, `Source`, `TriggeringObject`, `TriggeringPlayer`,
`DefendingPlayer`); `Recipient::Source` follows `LastKnown::moved_to`, so
Rancor's trigger finds the graveyard object it became (CR 400.7). Keywords
that are triggered abilities (prowess) are registered once in the pool and
looked up by keyword during detection. Trigger-free boards pay nothing: a
count of battlefield objects with printed triggers gates detection, and
event kinds are matched against printed abilities before characteristics
are computed.

Destruction is an event of the pipeline since slice 6 (`Proposed::Destroy`),
so regeneration (CR 701.15) is a stored replacement effect that applies to
it once: remove all damage, tap, remove from combat, and the shield is
spent. "Can't be regenerated" destruction carries a flag the shield does not
match. Damage redirection (Pariah) is a replacement that returns a new
damage event with the attached creature as target, which other effects may
then replace in turn (CR 616.2). The CR 614.12 look-ahead is real: to decide
which "enters" replacement effects of a permanent apply, `candidates` asks
the layer pass for the characteristics the permanent would have on the
battlefield under the effects now in play, its own static abilities
included (`layers::compute_entering`), so a Phantom Tiger under Humility
enters without counters and a Guildgate under Blood Moon enters untapped.

### 4.6 State-based actions and the priority loop

```
loop {
  loop {
    let sbas = check_sba(&state);          // CR 704.5 a..z, all simultaneously
    if sbas.is_empty() { break }
    apply_all(sbas);
  }
  put_triggered_abilities_on_stack();       // may yield ordering Decisions
  if any triggered { continue }             // CR 117.5: repeat SBA check
  break
}
give_priority(player)
```

Priority, passing, stack resolution (CR 608) and turn structure
(CR 500–514) are a straightforward state machine inside `TurnState`.
Special actions (playing a land, turning a face-down creature face up,
etc., CR 116) are enumerated alongside spells and abilities when a player
has priority.

### 4.7 The decision interface

This is the only interface agents see.

```rust
pub enum Step {
    Decision(Decision),
    Chance { player: ChancePlayer, outcomes: Vec<(ChoiceId, f64)> },
    Terminal(GameResult),
}

pub struct Decision {
    pub player: PlayerId,
    pub kind: DecisionKind,
    pub options: Vec<Option>,          // exhaustive and all legal
    pub context: DecisionContext,       // what prompted it (source object, event)
}

pub enum DecisionKind {
    Mulligan, PriorityAction, ChooseTargets, ChooseModes, ChooseX,
    PayCost, DistributeMana, OrderTriggers, ChooseReplacement,
    DeclareAttackers, DeclareBlockers, OrderBlockers, AssignDamage,
    Discard, ChooseObjects, ChoosePlayer, ChooseColor, ChooseNumber,
    ChooseCardName, Scry, Surveil, Explore, ...
}

impl Engine {
    pub fn start(cfg: GameConfig, decks: [Deck; N], seed: u64) -> (Engine, Step);
    pub fn step(&mut self, choice: ChoiceId) -> Step;
    pub fn state(&self) -> &GameState;
    pub fn view(&self, player: PlayerId) -> PlayerView;   // hidden info redacted
    pub fn clone(&self) -> Engine;
}
```

Rules for the option list:

- It is **exhaustive**: every legal choice appears, nothing illegal does.
  This is what makes action masking exact for RL and what stops LLMs from
  hallucinating illegal plays.
- **Casting is one decision, costs are later decisions.** `PriorityAction`
  options are "cast X", "activate Y", "play land Z", "special action",
  "pass". Choosing one leads into the CR 601.2 sub-steps (modes, targets,
  X, additional costs, payment) as further decisions. Each of those is
  small. This keeps the branching factor sane and matches how the rules
  describe casting.
- **Mana payment is canonicalized.** The engine computes whether the cost
  is payable (CR 601.2h) before offering "cast X". If exactly one
  payment is possible up to symmetry (e.g. which of three identical
  Mountains to tap), the engine auto-pays. Otherwise a `PayCost` decision
  offers distinct payment plans, not individual tap actions. Agents can
  opt into fine-grained payment for the rare cases where it matters
  (e.g. which land to leave untapped).
- Declaring attackers and blockers are **set decisions**: the options are
  the legal sets, pruned by requirement/restriction rules (CR 508.1d,
  509.1c), not one creature at a time. For large boards we fall back to
  incremental declaration with a "done" option; the engine still
  guarantees that "done" is only offered when the partial declaration is
  legal.
- `PlayerView` carries everything the player is entitled to know
  (CR 400.2, 401.2): own hand, revealed cards, public zones, the stack,
  known information about face-down and library-top cards, and the full
  event log filtered for hidden information.

Casting a spell can involve several decisions in order (CR 601.2):
`Flow::ChoosingMode`, then `Flow::ChoosingX` (the options are the values of
X the player can pay for), then targets, then the choices an additional
cost needs, a permanent to sacrifice or a card to discard
(`DecisionKind::ChooseSacrifice`, `ChooseDiscardCost`), before everything
is paid at once in `finish_cast`. Activated abilities carry those cost
choices on the `Choice::Activate` option itself, one option per way to
pay. When the defending player controls a planeswalker, declaring attackers
is followed by one `ChooseAttackTarget` decision per attacker (CR 508.1a).

### 4.8 Hidden information and search support

- `Engine::view(player)` produces the information set; `PlayerView` has a
  canonical string and tensor encoding for search algorithms that hash
  information sets.
- `Engine::determinize(player, rng)` resamples all information hidden
  from `player` consistently with that player's knowledge (opponent's
  hand drawn from their unknown library; library order reshuffled except
  known positions). This is OpenSpiel's `ResampleFromInfostate`, and it
  is what IS-MCTS and PIMC need (Cowling, Ward & Powley 2012).
- Serialization: `postcard` for compact binary snapshots and replay
  buffers, `serde_json` for the MCP and debugging surfaces. `bincode` is
  unmaintained as of its 3.0.0 tombstone release and is not used.
- **Game records.** Because a game is fully determined by its
  configuration, decks, seed, and action history, a `GameRecord` is just
  those four things plus metadata (agents, result, duration, tags,
  engine and card-corpus versions). It is the unit of storage for the
  review tool (§9.4), for RL replay, and for regression tests: a record
  can be re-simulated to produce every intermediate state. Records are
  small (a few KB) and written by `antikythera-sim`, the Python env, and the MCP
  server whenever recording is enabled. The optional full event log is
  stored alongside only when the caller asks for it, since it can be
  regenerated.

### 4.9 Lessons taken from MTG-Ichor and rustmage (read 2026-10-30)

Before locking M1's representation we read the two most relevant alpha
Rust engines. They sit at opposite ends of one axis: MTG-Ichor is
callback-driven and rules-complete-first (the engine *calls* a decision
provider), rustmage is a synchronous `legal_actions()` / `apply(action)`
state machine tuned for two million decisions per second. What we took:

- **Step function, with every in-flight decision on the state.** Ichor's
  callback design left only about a third of its prompts forkable and
  "pausing at a decision" is its largest pending redesign. Our `Flow`
  enum holds partial casts, declarations, and damage assignment, so a
  clone at any decision resumes. Keep it that way: no decision site may
  hold outcome-affecting state outside `GameState`.
- **Never-reused object identity.** Both engines mint a new identity per
  zone change (CR 400.7). We use `slotmap` generational keys, so a stale
  id can never alias a live object; the mover writes last-known
  information, consumers never do.
- **Plain cloned state, no undo journal, no per-action checkpoint.**
  rustmage's full-state checkpoint plus `catch_unwind` on every action
  costs it 27–32% of throughput and forces `panic=unwind`. We validate
  before mutating. Copy-on-write (`Arc::make_mut`) is reserved for the
  object arena and libraries if clone cost ever matters; at 2.8 µs it
  does not yet.
- **Board-wide layer passes, one coarse cache epoch.** Ichor computes
  characteristics one board-wide pass per layer so later applications
  in a layer see earlier ones, and caches with a single `layer_epoch`
  audited in debug builds. rustmage's hand-ordered stat code cannot grow
  a CR 613.8 dependency algorithm. M2 follows Ichor.
- **One mutation chokepoint.** Ichor's proposed-action → replacement
  pipeline → performed-event design is what let replacement effects,
  triggers and the log plug in later; rustmage's per-family events forced
  a panic-unwind hack for zone replacements. M2 introduces the chokepoint
  before any replacement effect exists.
- **SBA/trigger loop at every priority point**, including after each
  resolution and the cleanup 514.3a probe, looping while triggers were
  placed. rustmage defers the re-check to the next action, which is
  subtly late. M1 already runs SBAs at every priority entry.
- **Combat declarations: incremental with completion-preserving
  filters** is rustmage's answer to open question 2 and avoids handing an
  agent a 2^n option list. M1 enumerates full sets up to 1,024 options
  and falls back to incremental above that; M4's action encoding decides
  which becomes the default.
- **Hidden information and chance are nobody's solved problem.** Neither
  engine has determinization; Ichor calls its missing visibility model a
  v1 blocker. M1 therefore ships `visible_to` and `observe(viewer)` from
  the start. Shuffles are still sampled from the in-state RNG; exposing
  chance nodes or a branch-reseed hook is an M2 item so search does not
  replay the same future draws.
- **Measured floors in CI.** Ichor enforces decisions-per-core-second
  and clone-cost bounds in CI with a counting allocator. We add the same
  once the numbers below have a few weeks of history.

## 5. Card database and ingest

- **Primary corpus:** Scryfall `oracle_cards` bulk file (gzipped JSONL,
  ~25 MB compressed, ~39k Oracle objects of which ~34k are real cards).
  One object per `oracle_id`; we key everything by `oracle_id`. Required:
  `User-Agent` header; `data.scryfall.io` has no rate limit. Rulings come
  from the `rulings` bulk file (~5 MB), keyed by `oracle_id`.
- **Scryfall is a development-time dependency only.** `aky-cards ingest`
  is an explicit command that downloads the bulk files into a gitignored
  `data/scryfall/` directory and writes a committed lockfile
  (`data/sources.lock`: per file, the bulk `updated_at`, download URI,
  SHA-256 and size; MTGJSON build version likewise). CI
  fetches the exact snapshot named in the lockfile. `cargo build` never
  touches the network. The DSL card files (§6) carry the printed
  characteristics the engine needs, plus the `oracle_id` they were
  authored against, so the engine builds and runs offline. The snapshot
  is needed only to author new cards, to run the round-trip and rulings
  gates, and to regenerate the rulings text served by the MCP
  `card_info` tool, which is emitted as a generated file during the gate
  run. Refresh cadence: on demand and per set release, in line with
  Scryfall's guidance that weekly fetches suffice.
- **Enumerations:** MTGJSON (MIT) `Keywords.json` (keyword abilities,
  keyword actions, ability words), `CardTypes.json` (sub/supertypes per
  type), `EnumValues.json`. Scryfall gives only a `type_line` string;
  MTGJSON gives pre-split types.
- **Comprehensive Rules:** the WotC txt, pinned by effective date
  (currently 2026-09-25), vendored in `data/cr/`. The Academy Ruins API
  provides the same text as JSON keyed by rule number, which we use to
  generate the test index of CR examples (§7.2).
- **Multi-face cards.** Scryfall `layout` drives how a card is loaded:
  `split`, `flip`, `transform`, `modal_dfc`, `adventure`, `meld`,
  `prototype`, `leveler`, `class`, `saga`, `case`, `mutate`, `prepare`.
  Each face is a `CardFace`; the engine's object model has a
  `current_face` and layer 1 copy rules know about copiable values of
  each face (CR 707.8, 712).
- **Format pools** (Oracle-unique, 2026-10-24): Standard 5,164; Pauper
  10,881; Pioneer 15,086; Modern 22,718; Vintage 32,028.

## 6. Card implementation strategy

### 6.1 Why a DSL

Hand-writing 32k cards in Rust is infeasible and, more importantly,
unreviewable. A declarative DSL that compiles to an AST interpreted by
`antikythera-core` gives us: a corpus that LLMs can write and humans can review;
a round-trip check against Oracle text; and a fixed, testable set of
effect primitives (Forge gets by with 206 effect API types; we expect a
similar order of magnitude).

**Provenance.** The DSL is our own design. It borrows the one-file-per-
card, closed-primitive-set approach that Forge proved scales to the full
card pool, and the round-trip-to-Oracle-text correctness criterion from
Argentum Assay. It does not borrow syntax, vocabulary, or scripts from
Forge, which is GPL-3.0 and would govern any derived work. Rejected
alternatives: adopting Forge's format outright (licence); relicensing the
project as GPL-3.0 to permit that (would also govern the Python bindings
and anything linking them); designing an isomorphic re-encoding of
Forge's ability vocabulary with our own syntax (defensible as interface
re-implementation, but it blurs the licence boundary with every card
translated rather than authored, for modest gain). The cost of this
decision is that we re-answer "how do I express this card" questions
Forge has already answered; the authoring pipeline (§6.4) and the
Pauper-first ordering are meant to keep that cost bounded.

### 6.2 Shape of the DSL

Text, one file per Oracle name under `cards/`, machine-written and
human-readable. Decided 2026-11-17 (M3 slice 1) after porting the 138-card
M2 pool: one statement per line inside a `card "Name" { }` block, header
lines for the printed characteristics, then one line per ability whose
effects are a controlled English of verb phrases. Full syntax in
`crates/antikythera-dsl/SYNTAX.md`. Real cards from the corpus:

```
card "Lightning Bolt" {
  oracle_id 4457ed35-7c10-48c8-9776-456485fdf070
  cost {R}
  type Instant
  spell: deal 3 damage to any target
}

card "Humility" {
  oracle_id ed7bdb3e-5c51-4547-9266-76a791e0b2b0
  cost {2}{W}{W}
  type Enchantment
  static creature: loses all abilities, base 1/1
}

card "Siege-Gang Commander" {
  oracle_id ddc7f59a-bbb1-4ba1-82c8-6813fd191940
  cost {3}{R}{R}
  type Creature — Goblin
  pt 2/2
  triggered when this enters: create 3 "Goblin"
  activated {1}{R}, sacrifice Goblin: deal 2 damage to any target
}

card "Elspeth, Knight-Errant" {
  oracle_id eab0d8b9-c66f-402f-b259-f46f15cefd78
  cost {2}{W}{W}
  type Legendary Planeswalker — Elspeth
  loyalty 4
  loyalty +1: create 1 "Soldier"
  loyalty +1: target creature gets +3/+3 and gains flying
  loyalty -8: emblem "Elspeth, Knight-Errant emblem"
}
```

The file carries no English: the printer renders the statements to Oracle
text ("When this creature enters, create three 1/1 red Goblin creature
tokens." / "{1}{R}, Sacrifice a Goblin: This creature deals 2 damage to
any target."), and that rendering is what the engine shows players and
what the gate compares. Sentence structure is part of the statement
(`;` separates sentences, `and` joins clauses, a block line starts a
paragraph, a delayed trigger is written trigger-first or effect-first),
so the printer can reproduce Oracle's wording exactly instead of
approximating it.

Pipeline (`antikythera-dsl`): a hand-written line-oriented lexer and recursive-
descent parser (the same style as the scenario runner; `logos`/`chumsky`
were not needed and would have added two dependencies for a grammar this
small) produce a syntax tree (`ast.rs`) that mirrors `antikythera_core::card`
but keeps names where the engine interns ids and keeps the author's
sentence structure. `compile.rs` turns it into `CardDef`s in a
`CardPool` (tokens and emblems first, so `create "Goblin"` resolves);
`render.rs` prints Oracle text; `format.rs` prints canonical DSL text
(`parse(format(x)) == x`, tested over the corpus). (`decompile.rs`, from a
`CardDef` back to the tree, ported the M2 pool; it was unused after that and
was removed on 2026-12-23.) `build.rs` embeds `cards/` so `antikythera_dsl::builtin_pool()` needs no
files at run time; a pool builds in about 1 ms (release). Keywords stay keywords
(the engine implements CR 702 directly); multi-face cards are not yet
in the grammar (M5).

### 6.3 The verification gate

A card is *supported* when all of the following hold:

1. **Round trip.** `render(parse(dsl))` normalizes to the card's Oracle
   text (modulo reminder text, which Scryfall includes in parentheses).
   This is Argentum Assay's correctness criterion. Exact-match is the
   goal; a curated allowlist handles Oracle text that is deliberately
   non-templated.
2. **Scenario tests.** At least one scenario test exercising each ability
   on the card, auto-generated by the authoring pipeline and reviewed.
3. **Rulings coverage.** Each official ruling that describes a concrete
   interaction has a corresponding scenario test, or an explicit
   "not testable in isolation" tag.
4. **Fuzz survival.** The card has participated in N random-agent games
   without panics or invariant violations.

Deck loading rejects unsupported cards unless `allow_unsupported` is set,
in which case the engine warns and the game is tagged as non-authoritative.

How the gate was built and its first results:
[history](docs/history/authoring-pipeline.md).

### 6.4 Authoring pipeline

What was built, slice by slice:
[history](docs/history/authoring-pipeline.md).

The plan as first written: `aky-cards author <oracle_id>` runs: fetch Oracle text and rulings;
retrieve the DSL for the k most similar already-supported cards
(embedding search over Oracle text); prompt an LLM for the DSL and
scenario tests; compile; run the gate; iterate up to M times on compiler
or test failures; emit a PR-ready file plus a report. Humans review the
diff. Coverage expands in order of format demand: Pauper first (10,881
cards, few complex mechanics), then a Standard snapshot, then Modern.

## 7. Testing

Fidelity is a testing problem. The test corpus is the asset; the engine
is what passes it.

### 7.1 Scenario DSL

Modelled on XMage's `CardTestPlayerBase` pattern, which has 1,900 files
of precedent. Implemented in `antikythera-scenario` (pulled forward from M3 on
2026-11-14 so that M1 rules claims rest on more than fuzzing; full syntax
in `crates/antikythera-scenario/SYNTAX.md`):

```
scenario "deathtouch kills regardless of toughness" {
  battlefield A: "Serra Angel"
  battlefield B: "Typhoid Rats"
  start turn 2 B
  turn 2 B: attack "Typhoid Rats"
  turn 2 A: block "Typhoid Rats" with "Serra Angel"
  run_to turn 2 postcombat_main
  assert life A 20
  assert graveyard A contains "Serra Angel"
  assert graveyard B contains "Typhoid Rats"
}
```

The runner starts the engine from a prepared position
(`Engine::from_setup`: objects placed directly in zones, no mulligans) and
drives the ordinary decision interface. A scripted action that is not
among the legal options fails the scenario, so the corpus checks legality
as well as effects; `illegal turn 1 B: block ...` asserts the opposite.
Unscripted decisions keep, pass, declare nothing, or take the first option.
Spells can be scripted `in response to "X"`; sorcery-speed actions wait
for an empty stack. The corpus lives in `scenarios/` and runs under
`cargo test -p antikythera-scenario`; `aky scenario --verbose` prints the event
log of a failing scenario.

How the XMage converter was built:
[history](docs/history/authoring-pipeline.md).

### 7.2 Test sources, in priority order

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

- Enums over trait objects in hot paths; `SmallVec` for zones and option
  lists; no heap allocation in `step()` on the common path (measured with
  an allocation-counting test).
- `version`-keyed caches for characteristics and legal-action
  enumeration.
- Event log is optional and bounded; RL rollouts run with logging off.
- `rayon` for batch simulation; in Python, `py.detach()` around rollouts
  so the GIL is released and free-threaded 3.14t+ builds scale.
- `criterion` benchmarks in CI with regression thresholds.

## 9. Interfaces

### 9.1 Python (`antikythera-py`)

PyO3 0.30 + maturin 1.15; wheels `abi3-py310` plus `cp314t` and `abi3t`
for free-threaded Python; Python 3.10–3.15.

Two layers:

1. **Thin engine binding.** `Engine`, `Step`, `Decision`, `PlayerView`
   exposed directly, plus `clone`, `determinize`, `serialize`, and a
   `simulate_batch(decks, n, agent, seed)` that runs on rayon with the
   GIL released. This is what MCTS/IS-MCTS implementations use.
2. **PettingZoo AEC environment.** AEC, not Parallel: PettingZoo's own
   docs warn that modelling sequential games with the simultaneous API
   causes bugs. Observation is `Dict({"observation": ..., "action_mask":
   ...})`, the PettingZoo Classic convention.

**Action space.** A fixed `Discrete(MAX_OPTIONS)` whose index selects an
entry in the current `Decision.options` list, masked to the live count.
The observation includes a per-option feature block (option kind, source
card id, target ids, cost summary) so a policy can score options by
content rather than by position. This avoids the deck-specific
fixed-action-table approach (the arXiv 2605.06066 benchmark used 478
hand-defined actions) and generalizes across decks and card pools.

**Observation.** Default encoding: per-zone card lists (card id,
characteristics, counters, tapped, summoning sick) padded to fixed
sizes; stack contents; life, mana pool, turn/phase, priority; the last K
events. Card identity is an integer id into the supported-card table;
embedding is the model's job. A `raw_view()` escape hatch returns the
`PlayerView` as a Python object for custom encoders.

**Chance.** The env resolves chance nodes internally with the seeded RNG
by default. A flag exposes them as decisions for the chance agent, which
OpenSpiel-style algorithms want.

Status notes: [history](docs/history/interfaces.md).

### 9.2 MCP server (`antikythera-mcp`)

Built on `rmcp` 3.7 (spec 2026-07-28, which is stateless: no session
handshake, so every tool call carries an explicit `game_id` handle minted
by the server). Transports: stdio for local Claude Code / Agent SDK use,
streamable HTTP for hosted benchmarks.

Tools (JSON schemas derived with `schemars`):

| Tool | Purpose |
|---|---|
| `new_game(deck_a, deck_b, seed, opponent)` | Start a game; `opponent` may be a built-in agent or another MCP seat |
| `get_state(game_id, player)` | `PlayerView` as compact text plus structured JSON |
| `get_decision(game_id)` | Current decision, with numbered, described options |
| `act(game_id, option)` | Apply a choice; returns the next decision or the events that occurred and the next decision |
| `get_log(game_id, since)` | Event log since a cursor, filtered to the player's knowledge |
| `card_info(name_or_id)` | Oracle text, rulings, current characteristics if on battlefield |
| `legal_summary(game_id)` | Short natural-language summary of what the player can do |

Text rendering matters for LLM play quality and cost. The default
`get_state` text is a dense board description with stable object labels
(e.g. `A3: Grizzly Bears 2/2, tapped`) that the LLM can reference in
`act`. The server accepts option indices, object labels, or a short
natural-language form that it resolves against the legal option list
and rejects if ambiguous.

Status notes: [history](docs/history/interfaces.md).

### 9.3 CLI (`antikythera-cli`)

Play as a human against a baseline agent, replay a game from its action
history, step through a scenario, and dump state. Primarily a debugging
tool.

### 9.4 Game review (`antikythera-review`)

A web application for humans to find and watch recorded games. It is how
we inspect what an RL policy learned, read an LLM's reasoning next to the
board it was looking at, and diagnose a rules bug reported as "game X,
turn 7".

**Store.** A directory of `GameRecord` files (§4.8) plus a SQLite index
over their metadata: timestamp, format, deck names, agent names and
versions, result, turn count, tags, and any free-text notes. `antikythera-review
import <dir>` indexes records produced by the other crates; `antikythera-sim` can
also write straight into the store.

**Server.** A Rust binary (axum) serving a JSON API and static assets.
Endpoints: list and filter games; fetch a game's metadata; fetch the
sequence of step snapshots for a game. Snapshots are produced by
re-simulating the record with `antikythera-core`, which is deterministic, so
nothing but the record is persisted. Each snapshot is the full public
state plus, for the review view, both players' hidden information (a
reviewer is allowed to see everything; the single-seat view this section
first planned was removed on 2026-12-03, see the status below). Snapshots
for a game are cached in memory after first request.

**Playback UI.** A single-page app served by the same binary:

- Game list with filters (format, decks, agents, result, date, tags) and
  search by game id or note text.
- Board view per step: both players' life, mana pool, battlefield grouped
  by controller with tapped/counters/attachments shown, hands, graveyards,
  exile, libraries (count and known top cards), the stack with targets
  drawn as arrows, and the current phase and priority holder.
- A timeline: step forward and back, jump to a turn or phase, jump to the
  next decision by a chosen player, scrub.
- The event log alongside, synchronized with the timeline, with the
  decision taken at each step and the full legal option list that was
  available, so a reviewer can see what the agent could have done.
- An agent-commentary panel: for LLM games, the model's reasoning text
  for each decision, recorded by the MCP server; for RL games, the
  policy's option scores if the trainer attached them.
- Card rendering is text-only (name, cost, type line, Oracle text,
  current characteristics), per the no-images policy in §10.

**Technology.** Backend is Rust so it shares `antikythera-core` types directly.
Frontend is TypeScript with SolidJS (decided 2026-10-30), built with Vite
to static files that the Rust binary serves; the built assets are
checked in so the server has no Node dependency at run time. Solid's
fine-grained reactivity suits a playback view where a timeline scrub
changes one step's worth of board state at a time. The server runs
locally during development and can be deployed as a service later for
sharing games.

Status notes: [history](docs/history/interfaces.md).

**Milestones.** The `GameRecord` format and deterministic re-simulation
land in M1, since that is when determinism exists and when the CLI
replay needs it. `antikythera-review` v1 (store, list, playback with event log)
is part of M4 alongside the Python and MCP surfaces, because those are
what produce games worth reviewing. The agent-commentary panel follows
once the MCP server records reasoning.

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
9. **Review UI frontend stack.** Resolved: TypeScript + SolidJS
   (2026-10-30). Whether to render the board as DOM or canvas is decided
   when the M4 playback view is built.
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
