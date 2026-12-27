# Casting and resolution

How a spell or ability gets from an option at priority to its effects, which function owns each step, and what each step may rely on. Read the [overview](overview.md) first. Functions are named rather than given line numbers; the code here is being split into smaller files.

| File | Owns |
|---|---|
| [`engine/casting.rs`](../../crates/antikythera-core/src/engine/casting.rs) | Listing what a player can do, finishing a cast or an activation, resolving |
| [`engine/cast_way.rs`](../../crates/antikythera-core/src/engine/cast_way.rs) | `CastWay`: how this cast was allowed (zone, permission, alternative cost, face), and putting the card on the stack |
| [`casting/ways.rs`](../../crates/antikythera-core/src/engine/casting/ways.rs) | `CostBasis`, `cost_of`: what a cast costs, and what mana may pay for it |
| [`casting/payment.rs`](../../crates/antikythera-core/src/engine/casting/payment.rs) | Mana sources and what their mana may be spent on, whether a cost can be paid (`payable`), the plan that pays it (`payment_plan_from`), and paying: mana (`pay_from`) and the rest (`pay_other_costs`) |
| [`casting/permissions.rs`](../../crates/antikythera-core/src/engine/casting/permissions.rs) | Whether a spell may be cast or an ability activated now: timing and flash, the zone, and permissions to play the top card of a library, a card in exile, or a spell without paying |
| [`casting/costs.rs`](../../crates/antikythera-core/src/engine/casting/costs.rs) | The parts of a total cost: what static abilities and the spell's own text add or take off (`cost_delta`), the requirement of a spell being cast (`spell_requirements`), what an ability or a special action costs (`activation_mana`). Nothing here pays |
| [`casting/grants.rs`](../../crates/antikythera-core/src/engine/casting/grants.rs) | Abilities a permanent gives cards in other zones, such as flashback |
| [`casting/targets.rs`](../../crates/antikythera-core/src/engine/casting/targets.rs) | Target legality: the legal targets for a spec (`legal_targets`), whether a spell or ability has the targets it needs (`targets_available`), and which chosen targets are still legal on resolution (`targets_legal`) |
| [`engine/legality.rs`](../../crates/antikythera-core/src/engine/legality.rs) | The check that what is offered and what is carried out agree. No game calls it ([testing](../development/testing.md#the-legality-check)) |
| [`engine/ability_mana.rs`](../../crates/antikythera-core/src/engine/ability_mana.rs) | Payments that need mana abilities with costs of their own |
| [`engine/mod.rs`](../../crates/antikythera-core/src/engine/mod.rs) | The order of announcement, undoing a cast |
| [`engine/triggers.rs`](../../crates/antikythera-core/src/engine/triggers.rs) | Resolving an ability (`resolve_ability`) |
| [`casting/resolution/context.rs`](../../crates/antikythera-core/src/engine/casting/resolution/context.rs) | `EffectCtx`: what a resolving spell or ability knows ([below](#the-resolution-context)) |
| [`casting/resolution/effects/`](../../crates/antikythera-core/src/engine/casting/resolution/effects.rs) | Handlers for effects, one module for each family ([below](#effect-families)) |

## Casting (CR 601.2)

```
priority_options ─► cast_choice ─► after_mode ─► after_... ─► targets ─► finish_cast ─► priority
  list what's        move the card    one Flow state per           fix the cost,
  castable           to the stack     question, skipping           pay everything,
                                      what doesn't apply           emit Event::Cast
```

### 1. Offer

`priority_options` lists the legal actions. A spell is listed if `castable` (`casting/permissions.rs`, with the checks for each other way to cast: `alt_castable`, `exile_castable`, `top_castable`) says that its timing is right, that its targets exist, and that the player can pay. The last uses `cost_of` and `basis_payable`, which the payment itself uses too. `activation_options` does the same for abilities, with one option for each way of paying a sacrifice or discard. Whether an ability may be activated at all is `activation_permitted`. What a "can't" rule forbids is taken out of the list last, by `prohibited`; the rules themselves (`cast_forbidden`, `play_from_bans`, the bans by name) are in [`state.rs`](../../crates/antikythera-core/src/state.rs).

Whether targets exist is `spell_targets_available` and `mode_targets_available` in `casting/targets.rs`. They and the list of targets offered during announcement (`legal_targets`) put the same question to each candidate, `is_legal_target_for` in `state.rs`, which resolution asks again.

Some questions are the same for every way of casting a spell or activating an ability. Each has one answer, in `casting/permissions.rs` unless another file is named; a new way to cast or activate asks them and doesn't write them again.

| Question | Answered by | Asked by |
|---|---|---|
| Is this a time the player may cast this card? (CR 117.1a, 307.1) | `timing_ok`: an instant or a spell with flash (`has_flash`) any time, others when a sorcery could be cast. `sorcery_time` in `state.rs` says when that is, for an empty stack or one holding only the spell being cast | Every `*_castable` function, `priority_options`, the listers in `casting/grants.rs`; `begin_way`, `x_options` and `additional_cost_options` for a spell cast when a sorcery couldn't be |
| May this permanent's mana abilities be activated? (CR 302.6, 602.5, 605.1a) | `summoning_sick` for {T} and {Q}, `mana_abilities_barred` for "can't be activated", a chosen name, and a ban on the player | Every list of mana sources: `mana_sources`, `restricted_sources`, `ability_mana`; `activation_options` for {T} and {Q} costs |
| May the player activate this ability now, costs and targets aside? (CR 602.5) | `activation_permitted`: the time ("only as a sorcery", loyalty abilities), the ability's own restrictions and the effects that forbid it (`activation_allowed`), and its uses in a turn | `activation_options`, the listers for a card in a hand, a graveyard or exile (`casting/grants.rs`), and `usable_mana_ability` for a mana ability activated to pay |
| Does a "can't" rule forbid this action? (CR 101.2) | `prohibited`, by the rules `prohibitions` finds in force: can't play lands, can't cast spells or creature spells, bans by name, kind of spell or zone, split second. `spell_banned` is the part that reads the spell | `priority_options` filters its list by it last (`retain_permitted`); `exile_castable_as` asks `spell_banned` of a cast an effect allows; in a debug build `apply_choice` asserts it of the action chosen |

An effect that lets a player cast a card while it resolves doesn't nest a cast inside the resolution. It queues the card in `exile_casts.pending`, and the main loop begins that cast before checking state-based actions.

Not yet shared:

- **Which zone and which way.** `priority_options` has a block for each zone a card is cast from, and each block tests the zone's permission inline (a land play asks `may_play_another_land` in each). There is no value for "this player casts this card this way" that the offer and `cast_choice` both validate: `cast_choice` trusts the choice it is given.
- **Per-way lists in `prohibited`.** Each rule names the `Choice` variants it covers. A new way to cast must be added to each.
- **Casts an effect begins.** The main loop asks `cast_forbidden` and, for some, `exile_castable_as`; split second, "can't cast creature spells" and "can't play cards from their hand" are asked only of priority actions.
- **Uses left of a mana ability.** `usable_mana_ability` counts them itself after `activation_permitted`, since the plan needs the number.

### 2. Begin

`cast_choice` turns the chosen option into a `CastWay` and uses up a once-each-turn permission. `begin_way` moves the card to the stack, where it is a new object, and records what later steps need: where it was cast from, the alternative cost (`AltCast`), the face, flashback. If the card came off the top of a library, the new top card stays hidden until the cast is finished.

### 3. Announce

The questions come in the order of the `after_*` functions in `engine/mod.rs`. Each returns the next `Flow` state, passing over steps this spell doesn't have:

1. Mode
2. Additional costs that are a choice, kicker, and the other optional costs (gift, buyback, offspring, replicate, bargain, casualty, teamwork, conspire, splice)
3. X
4. Targets, one at a time (`Flow::Casting`)
5. Division of damage or counters among targets (`division_decision`)
6. What to sacrifice, return or discard

A step with a new choice belongs in this chain, so that the order can be read in one place.

### 4. Pay

`finish_cast` does the rest without giving anyone priority:

1. `cast_requirements` (`casting/costs.rs`) fixes the total cost, now that the spell is on the stack and everything is chosen.
2. If it can't be paid, `undo_cast` takes the cast back: the state is what it was before (`engine/undo.rs`), and the last choice that led there isn't offered again until something changes.
3. It asks how to pay Phyrexian mana, or whether to spend mana that makes the spell uncounterable. After each answer it starts again from the top.
4. Delve and permanents tapped as a cost come first, then mana, including convoke and improvise (`pay_from`), then other costs (`pay_other_costs`). A permanent tapped or chosen for one cost can't also make mana.
5. It records the cast, emits `Event::Cast`, queues triggers such as storm and cascade, and gives the caster priority.

Mana is paid by a plan the engine picks (`payment_plan_from`), not by tapping lands one at a time. A player who pays by hand is asked first, step by step, and the plan pays what they leave ([`casting/by_hand.rs`](../../crates/antikythera-core/src/engine/casting/by_hand.rs), [decision](../decisions/payment-by-hand.md)). If no plan of plain mana sources works, it looks for one that uses mana abilities with costs.

The steps of the payment are in `finish_cast`, in `casting.rs`; what each step calls is in `casting/payment.rs`. Payment doesn't ask again whether the spell may be cast. It does decide which mana abilities may be activated to pay, with the tests the offer uses: every list of mana sources leaves out a permanent that is summoning sick or whose abilities can't be activated (`summoning_sick`, `mana_abilities_barred`; CR 302.6, 602.5), and a mana ability with a cost of its own is judged by `activation_permitted`.

### Abilities

An activated ability goes on the stack as an object of `ObjKind::Ability`. It chooses targets through the same `Flow::Casting`, then `finish_ability_targets` leads to `finish_activation`, which pays. Triggered abilities choose targets the same way and have nothing to pay.

### What must stay true

- **Offered means castable.** The offer and the payment must agree. Both take the cost from `cost_of` and the usable mana from `basis_sources`; a cost change added to only one of them offers a cast that is then undone, or hides a legal one. `cost_of` adds up the parts in `casting/costs.rs`; a new cost change is a part there, read by `cost_of`.
- **Offered means it can be finished.** An action in a priority decision has some way through its announcement and payment; a cast undone (CR 726) after being offered is a defect, and so is a legal action left out. `Engine::legality_disagreements` looks for both ([the legality check](../development/testing.md#the-legality-check)).
- **Nothing is paid until everything is chosen.** Up to payment, undoing a cast has nothing to pay back.
- **`undo_cast` restores the state before the cast.** The state is copied as the action begins, and the copy put back. A card cast from the hand for its mana cost, and an ability that uses nothing up, are taken back in place instead, since a copy for every action slows a game by 15%: a new per-spell record (like X, divisions, bargains, splices) must be cleared in `forget_choices_for`.
- **The permission is decided once.** `begin_way` records what it allowed and what it adds to the cost. Later steps read that record, since by then the card is a new object in another zone.

## Resolution (CR 608)

`resolve_top` takes the top object of the stack:

1. An ability goes to `resolve_ability`, which first checks its "if" condition again (CR 603.4).
2. `targets_legal` (`casting/targets.rs`) checks each target. If all are illegal (`all_illegal`), `Event::Fizzle` is emitted and the spell leaves the stack with no effect.
3. Otherwise it builds an `EffectCtx` and runs `apply_effects`.
4. A permanent spell enters the battlefield through `put_onto_battlefield`. Any other spell leaves through `leave_stack`, unless something sends it elsewhere: buyback, rebound, an Adventure going to exile.

An Aura spell with an illegal target doesn't resolve, unless it was cast with bestow: then it enters as a creature (CR 608.3b). A mutating creature spell with one also enters as an ordinary creature.

### Effects

These functions and `EffectCtx` are in [`casting.rs`](../../crates/antikythera-core/src/engine/casting.rs), as is `resolve_top`.

| Function | Does |
|---|---|
| `apply_effects` | Runs a list in order. Neighbouring damage instructions that happen together are one event |
| `apply_effect` | Wraps one instruction: holds back entering events so that they happen together, groups simultaneous damage |
| `apply_effect_now` | Matches the effect and calls its handler. Every effect has an arm in this one match |
| `recipients` | Turns a `Recipient` ("target 1", "you", "each creature") into the objects and players affected |

### The resolution context

`EffectCtx` ([`context.rs`](../../crates/antikythera-core/src/engine/casting/resolution/context.rs)) is what a resolving spell or ability knows: what its instructions are given, and what one of them tells the next. One is built for each resolution and passed to every handler.

| Field | Holds | Set by |
|---|---|---|
| `source`, `controller` | What the effect comes from, and "you" | Whoever builds the context. "That player does X" swaps `controller` for the nested instruction |
| `targets`, `legal`, `division` | The targets, which are still legal, and how much each gets | The stack object. Handlers read them through `recipients` |
| `trigger_obj`, `trigger_player`, `trigger_other` | What set off a triggered ability: "that creature", "that player", "that Aura" | The trigger |
| `trigger_amount` | "That much": the triggering event's amount, or what an earlier instruction counted | The trigger, then handlers |
| `x` | X of the spell, or of an instruction that sets it | The cast, then handlers |
| `counts`, `source_left` | Whose counts a `Num::Count` indexes; whether the ability's source had left, as a new object it can't find | The ability |
| `did` | Whether the last instruction did anything, for "if you do" | Handlers |
| `created`, `created_tokens`, `revealed`, `chosen`, `couldnt` | What the last instruction made, moved, revealed or chose, and who couldn't do it | Handlers |
| `echo_free` | That echo's cost is paid with nothing | The echo trigger |

- **Take it by `&` or `&mut`.** A handler that only reads takes `&EffectCtx`; one that leaves something for later instructions takes `&mut EffectCtx`. The signature says which. A handler that needs none of it takes no context.
- **Build it with `EffectCtx::new(source, controller)`**, and set what differs with struct update syntax. A new field is then one line in the struct and one in `new`.
- **What goes in it** is state several families read or write between instructions. The fields are ids and small values, never borrows of the state: a handler holds the state mutably. What one effect needs is an argument of its handler. What must outlast the resolution is on the state.

"This way" text reads a separate record on the state, opened by `begin_this_way`. It starts with what was moved to pay the costs, so a spell can refer to the creature sacrificed for it.

### Effect families

`apply_effect_now` is a dispatcher. An arm passes the context and the effect's fields to a handler named after the effect: `Effect::GainLife` goes to `gain_life_effect`. Handlers are methods of `GameState`, and all have the same shape:

```rust
pub(in crate::engine::casting) fn gain_life_effect(&mut self, ctx: &EffectCtx, amount: Num, who: Recipient)
```

They are grouped by family:

| Module | Effects |
|---|---|
| [`effects/counters.rs`](../../crates/antikythera-core/src/engine/casting/resolution/effects/counters.rs) | Counters put on, taken off, moved and doubled; poison and energy |
| [`effects/damage.rs`](../../crates/antikythera-core/src/engine/casting/resolution/effects/damage.rs) | Damage, fights and bites |
| [`effects/life.rs`](../../crates/antikythera-core/src/engine/casting/resolution/effects/life.rs) | Life gained, lost, set and exchanged; winning and losing the game |
| [`effects/hand.rs`](../../crates/antikythera-core/src/engine/casting/resolution/effects/hand.rs) | Drawing, discarding, revealing a hand, cards put or exiled from a hand |
| [`effects/library.rs`](../../crates/antikythera-core/src/engine/casting/resolution/effects/library.rs) | Mill, scry, search, shuffle, looking at and digging through the top cards |
| [`effects/zones.rs`](../../crates/antikythera-core/src/engine/casting/resolution/effects/zones.rs) | Returning to hand or the battlefield, exiling, cards leaving graveyards |
| [`effects/destroy.rs`](../../crates/antikythera-core/src/engine/casting/resolution/effects/destroy.rs) | Destroying, regenerating, sacrificing |
| [`effects/tokens.rs`](../../crates/antikythera-core/src/engine/casting/resolution/effects/tokens.rs) | Tokens, token copies and emblems |
| [`effects/control.rs`](../../crates/antikythera-core/src/engine/casting/resolution/effects/control.rs) | Control of permanents and of a player's turn |
| [`effects/combat.rs`](../../crates/antikythera-core/src/engine/casting/resolution/effects/combat.rs) | Tapping and untapping; who attacks and blocks |
| [`effects/mana.rs`](../../crates/antikythera-core/src/engine/casting/resolution/effects/mana.rs) | Adding mana, and limits on spending it |
| [`effects/stack.rs`](../../crates/antikythera-core/src/engine/casting/resolution/effects/stack.rs) | Countering, changing targets, what a spell on the stack is given |
| [`effects/copy.rs`](../../crates/antikythera-core/src/engine/casting/resolution/effects/copy.rs) | Copying spells, casting copies, becoming a copy |
| [`effects/play.rs`](../../crates/antikythera-core/src/engine/casting/resolution/effects/play.rs) | Permission to cast or play cards, bans, cost changes, casting while resolving |
| [`effects/characteristics.rs`](../../crates/antikythera-core/src/engine/casting/resolution/effects/characteristics.rs) | Power and toughness, abilities, types, colors, protection |
| [`effects/turns.rs`](../../crates/antikythera-core/src/engine/casting/resolution/effects/turns.rs) | Extra and skipped turns, phases and steps; rule changes; replacement effects |
| [`effects/flow.rs`](../../crates/antikythera-core/src/engine/casting/resolution/effects/flow.rs) | Conditions, repetition, "for each", delayed and reflexive triggers |
| [`effects/optional.rs`](../../crates/antikythera-core/src/engine/casting/resolution/effects/optional.rs) | "You may", "unless", and payments made while resolving |
| [`effects/choices.rs`](../../crates/antikythera-core/src/engine/casting/resolution/effects/choices.rs) | Choices and votes |
| [`effects/random.rs`](../../crates/antikythera-core/src/engine/casting/resolution/effects/random.rs) | Coin flips, die rolls, clashes |
| [`effects/faces.rs`](../../crates/antikythera-core/src/engine/casting/resolution/effects/faces.rs) | Transforming, flipping, melding, face-down permanents |
| [`effects/keyword_actions.rs`](../../crates/antikythera-core/src/engine/casting/resolution/effects/keyword_actions.rs) | Other keyword actions and designations |

- **Short arms stay.** An arm of three lines or fewer has nothing to move but a call.
- **Order is in the match.** Where an effect has several arms, the first that matches runs, and each handler's comment says which case it takes.
- **Helpers follow their family.** A method only one family calls is in that family's module, after its handlers and private to it: `search_library_of` in `library.rs`, `choose_act` in `flow.rs`, `cast_free` in `play.rs`. One that several families or the casting side call stays in `casting.rs`, and so does one called only from an arm left in the match.
- **Many fields, one argument.** A handler for an effect with many fields takes the whole effect and destructures it. Its `unreachable!` covers only the variants the match never sends it.

### What must stay true

- **A handler can run more than once.** A question in the middle of an effect replays the whole action ([Decisions](decisions.md#questions-in-the-middle-of-an-action)). Depend only on the state and the answers.
- **An illegal target is skipped, not removed.** `ctx.targets` keeps its order and `ctx.legal` says which to act on, so "target 2" stays target 2.
- **Set `ctx.did` honestly.** "If you do" and "when you do" read it.
- **Change the board through the pipeline** ([Events](events.md)). Otherwise replacement effects and triggers miss the change.

[Adding a mechanic](../development/adding-a-mechanic.md) follows one effect through these steps, and lists its handler's [invariants](../development/adding-a-mechanic.md#invariants).
