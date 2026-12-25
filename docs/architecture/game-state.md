# Game state and characteristics

What the engine stores, and how it works out what an object currently is. The types are in [`state.rs`](../../crates/antikythera-core/src/state.rs) and the calculation in [`layers.rs`](../../crates/antikythera-core/src/layers.rs). The records of spells and abilities on the stack (`StackAbility`, `CastInfo`, `AltCast`, pending and delayed triggers) are in [`state/stack.rs`](../../crates/antikythera-core/src/state/stack.rs), `Flow` and `MidDecision` in [`state/pending.rs`](../../crates/antikythera-core/src/state/pending.rs), and `PlayerState` in [`state/player.rs`](../../crates/antikythera-core/src/state/player.rs); `state` re-exports them.

## The state is one value

`GameState` holds a whole game: players, objects, zones, the stack, continuous effects, pending triggers, the current `Flow`, and the random number generator. The card definitions are shared (`Arc<CardPool>`) and never change during a game.

- **Cloning it copies the game.** Search, determinization and mid-action questions all rely on this. Nothing that affects the game may live outside it.
- **Randomness is part of it.** The generator is seeded, so the same seed and choices always give the same game.
- **There are exactly two players.**

## Objects

Every card, token, emblem and ability on the stack is a `GameObject`, found by `ObjId`.

| Field | Holds |
|---|---|
| `def` | The definition whose copiable values it has (CR 707.2) |
| `card` | The physical card. Differs from `def` only while it is a copy |
| `except` | For "except it's ..." copies, the definition with the exception (CR 707.9b) |
| `cast`, `alt` | How the spell was cast |
| `chosen` | What was chosen as it entered |
| `counters`, `damage`, `tapped`, `attached_to`, `timestamp` | Its condition now |
| `revealed` | Which players have seen it in a hidden zone |

An object that changes zones becomes a new one with a new id (CR 400.7). Ids are never reused, so an old id can't point at the wrong object. What the old object was is kept in `GameState::lki` (last-known information), including the id of the object it became.

`GameObject` is copied often, so its size matters. Facts few objects have go in lists on the state keyed by id, not in new fields.

## Characteristics

Power, types, abilities and the rest are never stored. `GameState::characteristics` derives them from `def` and the continuous effects in play, through the layers (CR 613). Always ask it, rather than the definition, about something on the battlefield.

- **Static abilities aren't stored as effects.** Each calculation reads them from the battlefield. Only effects of resolved spells and abilities are kept, in `GameState::effects`, with the objects they affect fixed when they were created (CR 611.2c). One that changes only the rules, over a group ("creatures without flying can't block this turn", `KeywordSet::RULES`), keeps a filter instead and applies to whatever fits. Such a rule isn't an ability of the object: the layers give it back to an object that has lost all abilities (`layers::restore_rules`, `KeywordSet::STATEMENTS`), unless a static ability of the object itself makes it. So a rule Oracle grants in quotation marks is written `gains ability { static this: has can't be blocked }`, not `gains can't be blocked`.
- **Within a layer**, effects apply in timestamp order unless one depends on another (CR 613.8). `depends` decides that.
- **Copying isn't an effect either.** Changing `def` is enough: everything downstream, triggers included, sees the copied card.
- **Off the battlefield** an object has its copiable values, its characteristic-defining abilities, and types given by effects that reach there.
- **Entering permanents** are judged as they would be on the battlefield (CR 614.12) by `compute_entering`.

### Control

Control (layer 2) is the exception. It is written to `GameObject::controller`, which the engine reads directly. `sync_control` in [`engine/control.rs`](../../crates/antikythera-core/src/engine/control.rs) recalculates it when an effect starts or ends and before state-based actions.

### The cache

One calculation covers the whole battlefield and is kept until `cversion` changes. A change must say what it affects:

| Call | When the change can affect |
|---|---|
| `cbump` | Characteristics: the battlefield, counters, effects, attachments |
| `off_board_bump` | Characteristics, but only through a static ability that reads something off the board: whose turn it is, a graveyard, what the cleanup step ends other than effects, a card exiled with a permanent |
| `combat_bump` | Combat status |
| `sba_touch` | State-based actions only: damage, life |
| `bump` | Neither, such as tapping |

The board is the permanents on the battlefield, the emblems and the stored effects. Each layer pass notes whether it read anything else (`read_off_board` in `layers.rs`): a condition, a count, a filter that judges more than characteristics. After a pass that didn't, `off_board_bump` keeps the cache, since the same pass would give the same answer. A new reader in the layer pass must call `read_off_board` unless it reads only the board.

Verification checks this. With `AKY_VERIFY_CACHE=1` or `aky --verify-cache`, every use of the cache at a new `version` of the state is compared with a calculation from scratch, as are the lists kept beside it (mana sources, sources of player-level statics, power and toughness off the battlefield), and the first difference stops the game with a report ([`state/verify.rs`](../../crates/antikythera-core/src/state/verify.rs)). Off, it costs nothing: while it is on the cache is stored under a key no lookup matches, so only the miss path asks whether it is on. The tests that run it are listed under [Cache equivalence](../development/testing.md#cache-equivalence).

Debug builds also recalculate a sample of cached answers, and run the state-based check even when it would be skipped, and fail if either finds a difference. Code inside `layers.rs` must read the working characteristics of the calculation; asking `characteristics` from there also fails in a debug build.

Counts such as `trigger_sources` and `replacement_sources` let boards without such cards skip work. A new source of an ability must be counted.

Trigger detection looks only at the permanents whose definitions have a triggered ability (`watching_permanents`), not at the whole battlefield. That list is rebuilt after `count_sources` sees such a permanent arrive, leave or change definition, so a change to a permanent's definition must go through `count_sources` as well.
