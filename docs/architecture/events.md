# Events, triggers and state-based actions

How a change to the game happens, what can alter it, and what reacts.

```
propose ──► replacement and prevention ──► perform ──► emit ──► triggers ──► log
            (replace.rs)                   (objects.rs) (state.rs) (triggers.rs)
```

## Proposing a change

Changes that can be replaced are `Proposed` values passed to `propose` in [`replace.rs`](../../crates/antikythera-core/src/engine/replace.rs): damage, life gain and loss, draws, zone changes, putting counters on a permanent, and destruction. Taking counters off isn't one of them: `remove_counters` in `objects.rs` does it and emits the event.

1. `candidates` finds the replacement and prevention effects that apply. They come from permanents' current abilities, the entering permanent's own abilities, cards that work from a graveyard, and effects stored by resolved spells (`GameState::replacements`).
2. If several apply, the affected player chooses which goes first (CR 616.1). Each applies at most once to an event (CR 614.5).
3. The result may be a different event, several events, or none. New events are checked again (CR 616.2).
4. `perform`, in [`objects.rs`](../../crates/antikythera-core/src/engine/objects.rs), makes what is left happen.

Regeneration, damage redirection and "can't be prevented" are handled here too. Creating tokens has replacements of its own, in the same file.

If nothing in play can replace an event, `propose` goes straight to `perform`.

## Emitting

Every event goes through `GameState::emit`, which finds the triggered abilities that watch for it and then logs it. Triggers work the same with logging off. Without an `emit`, nothing can react to a change.

`emit` holds back entering events while an instruction is putting permanents onto the battlefield, so that they all enter before any of them is reported.

## Triggered abilities

`detect_triggers` in [`triggers.rs`](../../crates/antikythera-core/src/engine/triggers.rs) compares the event with each watcher's `TriggerSpec`. It reads *current* abilities, so a permanent that has lost its abilities doesn't trigger.

- **Leaving the battlefield looks back** (CR 603.10). The object that left is read from `lki`. When several leave together, `begin_together` first saves the whole battlefield, so that they see each other leave.
- **Delayed triggers** wait in `GameState::delayed_triggers`.
- **State triggers** (CR 603.8) are checked at priority, not on events.

Abilities that triggered wait in `pending_triggers` until a player would get priority.

## Before anyone gets priority

`GameState::run` repeats this at `Flow::Priority` until there is nothing left to do (CR 117.5, 704.3):

1. Begin any cast an effect allowed.
2. Check state-based actions (`sba_loop` in [`sba.rs`](../../crates/antikythera-core/src/engine/sba.rs)), repeating until none applies. Each pass is one event.
3. Check state triggers.
4. Put waiting triggers on the stack, the active player's first. A player with several chooses the order.

Then the player with priority gets a decision.

## What must stay true

- Move objects with `move_object` or `propose`, not by editing a zone. They make the new object, save the old one and emit the event.
- Several things that happen at once need `begin_together` and `end_together`, or the last to leave won't see the first.
- A change that a state-based action might act on must mark it (`cbump` or `sba_touch`; see [the cache](game-state.md#the-cache)).
