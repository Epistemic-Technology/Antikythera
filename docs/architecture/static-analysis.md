# Static analysis of cards

The engine works out facts about cards before a game so that the game can skip work: whether any card in the pool grants abilities, which events a permanent's triggers could fire on, whether resolving an ability can ask a question. This page lists every such analysis, where it is, and what happens to a new effect, count or condition that nobody adds to it.

Most of it is in [`card/analysis.rs`](../../crates/antikythera-core/src/card/analysis.rs). Read that file's header first.

## The levels

Each level is made from the one below.

| Level | Function | Stored in | Made from |
|---|---|---|---|
| One effect | `Effect::facts` | Nothing: it is cheap | The effect's own fields |
| One ability | `AbilityDef::facts`, `CardPool::ability_facts` | Five lists on `CardPool`, one entry for each registered ability | The facts of every effect in `AbilityDef::all_effects`, and for a token or a reflexive ability, what the pool already holds |
| One definition | `DefFlags::of`, `CardPool::def_facts` | `CardDef::flags` and 16 other fields `CardPool::add` fills in | The definition's abilities, keywords, counts and faces, and the abilities and conditions it names |
| The pool | `CardPool::caps_of` | 27 `bool` fields on `CardPool` (`PoolCaps` lists them) | Each definition, and its facts. The pool's flags are the union |
| The game | The `*_sources` counters on `GameState` | `GameState` | `DefFlags` of each object as it enters or leaves a zone (`engine/objects.rs`). Not static, but it is how most flags are read: "is anything with this flag in play" |

`CardPool::audit` works out the ability, definition and pool levels again from a finished pool and reports where they differ from what was stored.

## Two kinds of analysis

**A classifier** gives every variant of an enum an answer, so its answer for a variant nobody thought about matters. `Effect::asks` is one: an effect that isn't listed is taken not to ask.

**A recognizer** looks for one particular variant: "does this card have an `Effect::Meld`". A new effect can't be wrong there unless it is a second way to do the same thing.

The rule for a classifier whose wrong answer breaks a rule: name every variant, with no catch-all arm, so that a new variant doesn't compile until someone decides. Where that is too much, the default must be the safe answer, and a test must show which variants take it.

For effects inside effects, use the walk in [`card/nested.rs`](../../crates/antikythera-core/src/card/nested.rs) (`all_effects`, `with_nested`, `visit`). A classifier that looks inside only some holders must say why next to it.

## Facts of one effect

All in `Effect::facts`, which names each of the 431 effects once. A fact is about the effect itself, not the effects it holds.

| Fact | Read through | Means | If an effect is wrongly left out |
|---|---|---|---|
| `ASKS` | `Effect::asks`, `CardPool::ability_asks`, `DefFlags::MID_CHOICE` | Applying it may ask a player something mid-resolution, so the action needs a snapshot to answer from (`GameState::may_need_mid_decision`) | Debug build: "mid-event decision without a snapshot". Release build: no check |
| `ADDS_MANA` | `Effect::adds_mana`, `ActivatedAbility::is_mana_ability`, `DefFlags::MANA_ABILITY` | It adds mana (CR 106.4) | The ability uses the stack and payment can't activate it (CR 605.1a) |
| `NAMES_GRANTER` | `Effect::names_granter`, `CardPool::ability_names_granter` | It acts on the Aura or Equipment granting its ability | The card doesn't compile: `check_granter` in `compile.rs` refuses a `Granter` the engine won't read |
| `NAMES_BATCH` | `Effect::names_batch`, `CardPool::ability_keeps_batch` | It names the objects of its batched trigger | The trigger doesn't keep its batch, and the effect finds nothing |
| `ENTERS_UNKNOWN` | `CardPool::ability_enters` | It may put a permanent onto the battlefield whose definition isn't known ahead, which may choose something as it enters, or meet a replacement effect or the legend rule. Counts only in a game with a card that chooses as it enters, a replacement effect, or a legend | As for `ASKS` |

How holders are joined:

- **`ASKS`, `NAMES_GRANTER`, `NAMES_BATCH`, `ENTERS_UNKNOWN`:** the union over `all_effects`, the effects that happen as the ability resolves. Most holders (`IfCondition`, `YouMay`, `Repeat`) are also marked `ASKS` themselves, whatever they hold; that is older than the walk and was kept.
- **`ADDS_MANA`:** `Effect::adds_mana` looks inside `Instead`, `SpendOnly`, `SpendRider` and `PlayerDoes` only. An ability is a mana ability by this, and then resolves without the stack and can be activated by payment, which reads its mana from the same holders. Mana under "you may" or a condition makes an ordinary ability. No card in the corpus is affected: the three with mana deeper inside have a target or a loyalty cost (CR 605.1a).

Two things about an ability need the pool, so they are in `CardPool::ability_facts`, not in `Effect::facts`:

- **A token made:** `CreateToken` asks if the token's definition chooses as it enters, and counts for `ability_enters` if the token is legendary or has an entering replacement.
- **A reflexive ability:** `Reflexive(id)` names the granter if the ability it creates does.

## Facts of one definition

`DefFlags::of` sets 33 flags from a list of abilities and keywords; `CardPool::def_facts` calls it and sets the rest, which need the pool (an ability granted by id, a condition by index) or other fields of the definition. Both are lists of recognizers: each flag looks for particular abilities, modifications, triggers or conditions.

| What | Reads | Default for something new |
|---|---|---|
| `DefFlags`, 45 bits ([`card.rs`](../../crates/antikythera-core/src/card.rs) documents each) | Kinds of ability, replacement and trigger; parts of static abilities; conditions | Not flagged. Most flags turn a check on, so the new thing is ignored until someone adds it |
| `watch_mask`, `except_watch_mask` | `TriggerSpec::watch_mask`: which of 20 kinds of event each trigger can fire on | Doesn't compile: the match names every trigger |
| `static_layers` (for each ability) | `Modification::layer` | Doesn't compile: the match names every modification |
| `combat_static`, `hand_static`, `step_static`, `history_static`, `any_static`, `graveyard_statics` | A static ability's affected filter, condition and counts | Not flagged: the static ability isn't refreshed when that changes |
| `spent` (`SpentUse`) | Conditions and counts about mana spent | Not recorded: the condition is never true |
| `final_chapter`, `exile_works`, `other_casts`, `pick_cost`, `targeted_life`, `grants_player_static` | Fields and kinds of ability | Not flagged |

Flags that say a static ability reads something that changes (`LIFE_CDA`, `TAP_STATIC`, `EXILE_STATIC`, `LIBRARY_STATIC`, `TOP_STATIC`, `hand_static`, `history_static`) decide when the characteristics cache is refreshed. They come from classifiers that are not in `analysis.rs`; see [the reads](#what-a-count-or-condition-reads).

Set elsewhere:

- **`DefFlags::ROOM`** is set by `CardPool::add_room_doors`, once a Room's five definitions exist.

## Flags of the pool

`PoolCaps` in `analysis.rs` lists them; the `pool_caps!` macro makes the struct, `CardPool::caps` (read them) and `CardPool::raise` (turn them on) from one list. `CardPool::caps_of` says what one definition turns on. All are recognizers of a kind of ability or a field, and a few look through `Modification::AddAbility` at the ability granted.

Set elsewhere:

| Field | Set by | Why it isn't in `caps_of` |
|---|---|---|
| `outside_play` | `caps_of`, and `compile.rs` as it lowers `Effect::OutsidePlayThisTurn` | The effect's ability may be registered apart from any card. `audit` finds the effect among the registered abilities |
| `granter_abilities` | `CardPool::register` | It is about abilities, not definitions. `audit` checks it |
| `history`, `assassin`, `prowl_types` | The compiler, through `note_history`, `note_freerunning`, `note_prowl` | They record that a form was compiled; some forms leave no trace in the definition. Not audited |

## Analyses that stayed where they were

### What a count or condition reads

A static ability's result is cached. A change in life totals, hands, libraries, exile, tapped state or the turn's history refreshes the cache only while something in play has the flag for it. Ten classifiers decide that.

| Classifier | Where | Reads |
|---|---|---|
| `CountExpr::reads_hand`, `reads_life`, `reads_tapped`, `reads_exile`, `reads_history` | `card.rs` | A count of that kind, itself or inside another count |
| `StaticCondition::reads_life`, `reads_exile` | `card/conditions.rs` | A condition of that kind, itself or inside another condition, or a count of that kind one of them compares |
| `StaticCondition::reads_library` | `card/conditions.rs` | A condition on a library's size, `CountAtLeastLibrary` included |
| `StaticCondition::refreshes_with_turn_log` | `card/conditions.rs` | `Happened` with an event that refreshes, or a count that reads the turn's history |
| `StaticCondition::asks_graveyard` | `card/conditions.rs` | `SourceInGraveyard` anywhere inside, under "or" and "not" too: the ability is then looked at in the graveyard, where its condition decides |

All ten look inside a count or a condition through one walk: `CountExpr::any` and `StaticCondition::any`, over `CountExpr::held` and `StaticCondition::held`, which name every variant that holds a count or a condition. `held_names_every_holder` in [`tables.rs`](../../crates/antikythera-core/tests/tables.rs) reads the two enums and fails if `held` leaves one out. A classifier is only its list of leaves.

The default for a leaf is still the unsafe one: a count or condition that isn't listed leaves a stale result. Two things are still uneven:

- **`DefFlags::of` looks in a list of places.** `TAP_STATIC` reads the filter of four conditions, the affected filter, and the counts of two modifications; a filter anywhere else isn't seen.
- **Nothing forces a new count or condition to be classified** as a leaf.

No card in the corpus is caught by any of these: `a_static_ability_that_reads_changing_state_is_flagged` looks everywhere in every static ability for each listed read and for a filter on tapped state, and finds the flag set each time. A new card that puts a read where a walk doesn't look fails that test.

These two were left because changing which static abilities are refreshed is a change to cache invalidation, which the roadmap's Phase 4 does against a comparison of cached and uncached results. The shared walk changed no card: the pool digest, the corpus under `--verify-cache` and seeded game records are the same with it.

### Mana abilities

| Analysis | Where | What | Default |
|---|---|---|---|
| `ActivatedAbility::is_mana_ability` | `card.rs` | CR 605.1a: no target, not loyalty, `adds_mana`, and neither its cost nor its effect moves a card to or from a library (`moves_library_card`) | From `Effect::facts`. An effect `moves_library_card` doesn't name is taken not to move one |
| `plain_tap_mana`, `plain_tap_restricted` | `card.rs` | "{T}: Add {C}" written as an activated ability, which payment taps like a land | Not plain: handled as any activated mana ability |
| `effect_kinds` | `engine/ability_mana.rs` | The kinds of mana an effect could add (CR 106.7), for "any type a land could produce" | None for an effect that adds no mana. It names each of the fifteen effects that add mana and the four holders `Effect::adds_mana` looks inside; a debug build stops at a mana effect it doesn't name. "Any type a land could produce" itself is followed from land to land (`lands_could_produce_chained`) |
| `mana_made_into` | `engine/ability_mana.rs` | The mana one activation would add now, for payment | `None`: payment won't activate the ability itself. Safe |
| `rest_ok` | `engine/ability_mana.rs` | Whether payment may apply what a mana ability does besides its mana | No. Safe |

These need the game state, or are private to payment, so they stay with it.

### Others

| Analysis | Where | Kind | Default |
|---|---|---|---|
| `Effect::held`, `AbilityDef::held` | `card/nested.rs` | Which effects hold effects | Holds none. `nested_effects.rs` compares it with the types' structure |
| `AbilityDef::enters_may` | `card.rs` | Which entering replacements ask (`ENTERS_CHOICE`, `MID_CHOICE`) | Doesn't ask: as for a missed `ASKS` |
| `orders_own_enters` in `DefFlags::of` | `analysis.rs` | Two entering replacements whose order matters | Lists the ones that commute; anything else is taken to need an order. Safe |
| `CardPool::grants_triggers` | `analysis.rs` | Whether a granted ability could be a trigger (`TRIGGER_GRANTS`) | Could be. Safe |
| `TriggerSpec::taps_for_mana`, `is_valiant`, `casts_this` | `card.rs` | Recognizers | Not one |
| `Modification::is_cda` | `card.rs` | Recognizer | Not one |
| `depends` (CR 613.8) | `layers.rs` | Whether one continuous effect depends on another. It needs the effects live in a game, so it isn't static | Independent: timestamp order |
| `GameState::may_need_mid_decision` | `state.rs` | Whether an action may ask something mid-event. Reads `ability_asks`, `ability_enters`, `MID_CHOICE` and seven pool flags | No snapshot |
| `links_exile` pass | `compile.rs` | Whether a card's abilities refer to "the exiled card", by a list of effects, recipients and Oracle phrases | Not linked |
| `delayed_return_rider`, the `RepeatProcessWhile` wrap, `check_granter` | `compile.rs` | Recognizers the compiler uses to shape what it emits | |
| `meld_pair_of` (`state.rs`), the meld offer and `Pay` with X (`casting.rs`), the secret choice (`view.rs`), The Atropal's room (`dungeons.rs`) | | Recognizers at run time, through `all_effects` | |

## Checks

| Check | Shows |
|---|---|
| The compiler | Every effect is in `Effect::facts`; every trigger in `watch_mask`; every modification in `layer` |
| `effect_facts_has_no_catch_all` in [`tables.rs`](../../crates/antikythera-core/tests/tables.rs) | `Effect::facts` names as many effects as `enum Effect` has and has no `_` arm |
| `flags_have_their_own_bits` in `tables.rs` | No two flags share a bit |
| `held_names_every_holder` in `tables.rs` | `CountExpr::held` and `StaticCondition::held` name every variant that holds a count or a condition |
| [`static_analysis.rs`](../../crates/antikythera-dsl/tests/static_analysis.rs) in `antikythera-dsl`: `the_effects_that_add_mana_are_the_ones_named_for_it` | For a made-up value of every effect, `ADDS_MANA` agrees with the variant's name (`AddMana...`, `DoublePool`) |
| `a_holders_facts_do_not_depend_on_what_it_holds` | `Effect::facts` doesn't look inside holders |
| `what_the_pool_stored_can_be_worked_out_again` | `CardPool::audit` is empty for the corpus: nothing stored depended on the order of compilation or was set outside `analysis.rs`, but for the exceptions above |
| `mana_deeper_inside_an_ability_is_as_recorded` | The cards whose mana `adds_mana` doesn't reach are the recorded ones (none) |
| `references_to_the_granter_and_the_batch_are_known` | Every compiled ability that mentions a granter or a batch anywhere in its structure has the fact |
| `a_static_ability_that_reads_changing_state_is_flagged` | Every static ability in the corpus that mentions a listed read anywhere in its structure has the flag |
| `aky-cards pool-digest --dump` | Two builds store the same facts: the dump prints every flag |

What they don't show: that an effect is in the right group of `Effect::facts` (only mana has a second opinion), and that a new count or condition is classified at all.

## Adding to it

- **A new effect:** the build stops in `Effect::facts`. Put it in a group. If it can ask a player anything, `ASKS`; if it adds mana, `ADDS_MANA`, and teach `mana_made_into` and `effect_kinds` about it.
- **A new fact about effects:** a constant on `EffectFacts`, a name in `NAMED`, and the arms in `facts`. Join it over `all_effects`.
- **A new flag on definitions:** a bit on `DefFlags` (`tables.rs` checks it is free) and a `flags.set` in `DefFlags::of`, or in `def_facts` if it needs the pool. Count it in `engine/objects.rs` if the game asks whether one is in play.
- **A new flag on the pool:** a field on `CardPool`, a line in `pool_caps!`, and a value in `caps_of`. Don't set it from the compiler.
- **A new count or condition:** if it holds a count or a condition, add it to `held` (`tables.rs` checks); if it reads changing state, add it to the leaves of the `reads_*` classifier for that state.
