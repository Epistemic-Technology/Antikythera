# Engine architecture

Why the engine is built the way it is. How it works now is in [`docs/architecture`](../architecture/overview.md). Decided October and November 2026, partly after reading two other Rust engines, [MTG-Ichor](https://github.com/lcmaier/MTG-Ichor) and [rustmage](https://github.com/altf4/rustmage).

## Build rather than wrap Forge or XMage

Both are built around a user interface and can't be copied mid-game or stepped from outside. Neither is fast enough for large-scale simulation, and Forge's GPL licence would cover anything linked to it. They are used as references, and XMage as a source of tests.

## The rules are the specification

Code cites the Comprehensive Rules section it implements. When the engine disagrees with another one, the rules text settles it, not a majority.

## A step function, not callbacks

The engine runs until it needs a choice, then returns. It never calls the player.

- Any decision can be copied and explored, which search needs. In MTG-Ichor, which calls out for decisions, only about a third could be.
- The same engine serves Python, MCP and the command line without knowing about them.
- The cost is that everything in progress must be stored in the state, as `Flow`.

## Replay an action to ask in the middle of it

A replacement effect can need a choice while an event is happening, where the step function can't stop. Turning every effect into a queue that can pause would have meant restructuring all of them. Instead the engine goes back to a copy of the state and repeats the action with the answer.

- Handlers stay ordinary code.
- The cost is a copy of the state (about 3 µs when this was built) before any action that might ask, and handlers that must be safe to repeat.

## Copy the state, don't undo

The state is flat, with no references inside it, so copying is cheap: 2.8 µs in the first version, against a target of 5. An undo log would have to cover state-based actions and layers too. rustmage saves its whole state on every action, which costs it 27 to 32% of its speed; the engine copies only when it may need to.

## Work out characteristics, never store them

Power, types and abilities are calculated from the card and the effects in play each time something changes. The layer interactions in the rules then come out right without special cases. rustmage changes stored values in a fixed order and has no way to handle effects that depend on each other.

One calculation covers the whole battlefield, so that later effects in a layer see earlier ones. Speed comes from [caching it](../architecture/game-state.md#the-cache).

Control is stored, because the whole engine reads it.

## Copies change the definition

A copy points at the definition it copies, and isn't an effect in the list. Triggers, the legend rule and everything else then treat it as that card.

## One way for things to happen

Every change that can be replaced goes through `propose`, and every event through `emit`. This was put in before any replacement effect existed. rustmage has separate paths for each kind of event and needed workarounds for replacing zone changes.

## New object, new id

An object that changes zones gets a new id, as in the rules (CR 400.7), and ids are never reused. Code holding an old id finds nothing, not the wrong card.

## Randomness inside the state

The first design returned shuffles and coin flips to the caller as choices made by "chance", as OpenSpiel does. That wasn't built. The generator is part of the state, which makes games repeatable, and `determinize` reseeds it so that search doesn't foresee the future.

## Two players

Only two-player games are supported. Turn-order rules are written for any number, but nothing tests that.
