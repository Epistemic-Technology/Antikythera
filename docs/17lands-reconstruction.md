# Reconstructing complete games from 17lands observations

Design proposal, 2026-12-24. Based on `reconstruct-17lands` at `e314a8638`.
Implementation references are to `crates/antikythera-reconstruct/src/` on that
branch. This describes the next architecture, not capabilities already shipped.

## The deliverable is a game

Given one public record, produce **one continuous, legal history from the
kept hands to the end of the game**. A viewer should be able to watch it,
rewind it, and understand how the position arose. A human and an agent asked
about turn eight should see the same history through turn eight, not two
independently plausible reconstructions of that position.

Aim for every game. Count a game once, not once per turn reached. A prefix,
a plausible board after a gap, and a replay that contradicts an observation
are useful debugging artifacts, not completed games. Neither a better predictor
score nor an attractive board display compensates for a discontinuity.

The evidence generally cannot identify the unique historical game. We need a
**witness**: one legal sequence that explains the evidence, not proof that no
other sequence fits. Label it as a reconstruction. Present concrete actions,
not a cloud of possible states. Keep the alternatives and reasons for choosing
among them in the audit record. Face-down cards remain face down to viewers.

## What counts as complete

Require a fresh replay to pass all of the following checks:

1. **One start.** Respect the recorded deck, opening information, mulligans,
   play/draw and card counts. Start play from a feasible post-mulligan setup.
   Do not present unrecorded mulligan decisions as observations.
2. **One chain of legal transitions.** Every cast, target, payment, block,
   trigger and zone change follows from the preceding state. No loading a new
   board to get past a failed turn. Every copy of a card has a consistent origin.
3. **One possible hidden history.** Draws, searches, reveals, discards, mills,
   scries and shuffles are compatible with the same underlying cards. A hidden
   card cannot change identity when an effect inspects it. Unseen filler need
   not be historically identified, but the hidden setup must admit a legal
   concrete completion under the declared format assumptions.
4. **All reliable observations.** Project the replay back to source-shaped
   events and snapshots and compare them at the right boundaries. Check the
   terminal events too, not just the winner. Record source normalization rules
   and assumptions by version. An unexplained mismatch is not a normalization.
5. **An ending.** Reproduce the recorded outcome. For a concession, fit the
   actions observed in the last partial turn and place an explicit concession
   at a compatible point, without inventing the rest of the turn. Distinguish
   inferred concessions from observed endings. A living loser alone is not
   proof of concession. If all we have is a truncated prefix, say so.

Report verified natural endings and consistent inferred endings separately.
Keep relaxed fits, open endings, source truncations, unsupported mechanics,
proven contradictions and budget exhaustion distinct. A failed bounded search
is not evidence that the record is impossible.

## Architecture: bidirectional constraints, forward execution

Today the ledger reads ahead, the search tries concrete decisions, and the
engine finds out which consequences fit. Keep that engine and the fast path.
Change what the search remembers: maintain a model of **all turns and the
relationships between them**, not just a concrete prefix and a list of actions
still due. Later observations can then narrow earlier choices before the engine
spends time exploring their consequences.

This is not running Magic backward. A creature dying does not have a unique
inverse. Instead, ask which earlier possibilities still have support in what
happened later. Keep all supported possibilities until a concrete decision is
needed. Antikythera alone decides whether the resulting sequence is legal.

### First example: a card that reappears

Suppose the opponent discards an unnamed card on turn three, mills two on turn
five, then returns a previously unseen creature from their graveyard on turn
eight. If those are the only possible entries, the creature's origin is one of
three slots. Do not assign it to the last discard just because that often works.

- **Forward:** the discard effect permits only noncreature cards in this example.
  Neither milled card has yet been identified. Track all three slots through
  subsequent zone changes.
- **Backward:** the return on turn eight requires a creature in the graveyard.
  Assuming unchanged card characteristics, remove the discard from its possible
  origins. If another effect already exiled the first milled card, only the
  second remains.
- **Forward again:** assign the creature to that library slot before the mill.
  Replay any effects that saw it, including triggers that depended on its type.
  That card is no longer available for another draw unless it changed zones
  again. These consequences may resolve other unknowns.

If both mill slots still fit, try one and retain the other as an alternative.
If an unmodeled route into the graveyard is possible, keep an unresolved origin
rather than claiming the modeled alternatives are exhaustive. Resolve that
origin to a legal event before accepting the game.

### Representation

Extend `ledger.rs` into a set of linked facts. Start with a small vocabulary:

| Item | Meaning |
| --- | --- |
| Card track | A physical copy across zones, distinct from a name or transient engine object ID |
| Occurrence | A sighting or event slot at a particular time, with possible tracks |
| Domain | Remaining values for an identity, origin, target, payment or ordering |
| Constraint | A relationship among facts, with source evidence and preconditions |
| Reason | Why a value was removed, including any branch assumptions it depends on |

Distinguish physical cards from tokens and copies. A card returning to the
battlefield may be the same physical card but a new game object; do not carry
its old counters or attachments across by default. Equal names do not establish
equal identity. Track only as much library order as is constrained, including
known top and bottom segments and the effects of actual shuffles.

Separate **hard constraints**, **hypotheses** and **ranking preferences**.
A preference for casting late or keeping blue mana open orders candidates; it
cannot eliminate an otherwise legal line. Only use hard deductions where the
source semantics and rule preconditions are established. The branch's finding
that a spell killing a creature during combat can count as a combat kill is a
warning against equating a source column with a rules concept.

### Solver loop

1. Build domains from all observations, including the final partial turn. Link
   each constraint to the facts it reads. Queue the constraints once.
2. Narrow domains in either direction. When a domain changes, queue only its
   dependents. Stop when nothing changes. An empty domain is a conflict under
   the current assumptions; nonempty domains do not prove a game exists.
3. Give the forward engine the supported options for its next decision. Use
   the existing search order first. When alternatives remain, prefer choices
   constrained by several later observations over arbitrary timing variations.
4. Feed engine events back into the model. Keep facts learned under a choice
   local to that branch. Save a reversible trail of domain changes alongside
   engine checkpoints. On a conflict, undo both together.
5. If the reasons identify an earlier wrong commitment, return directly to
   it. Otherwise use ordinary backtracking. Never prune a whole family of
   lines on a suspected cause. Widen heuristic cutoffs before reporting that
   no candidates remain.
6. On reaching an ending, materialize the witness and verify it independently.
   If verification fails, retain the discrepancy and resume search.

The existing position table needs particular care. Two identical engine
states with different outstanding obligations or hidden-card domains need not
have the same legal continuations. Include relevant residual constraints in
the key, or disable merging where equivalence is uncertain. Extend the
branch's `--check-table` comparison to cover this case.

### Where to propagate next

- **Mana between untaps.** Match ordinary sources to all known costs in the
  interval. A later blue instant can rule out an earlier payment only if no
  other legal source could supply blue. Include treasures, untaps and alternate
  costs or fall back to ranking rather than pruning.
- **Persistent battlefield choices.** Track possible Aura targets and counter
  placements through later attacks, deaths and triggers. For example, four
  damage from an unblocked 3/3 can settle a prior counter placement only after
  other damage sources and modifiers have been ruled out.
- **Combat and timing.** Use observed participants, deaths and damage to rank
  pairings and timing windows. Let the engine evaluate interactions. Collapse
  two orders only when their consequences and outstanding obligations agree.

Do not write a second rules engine. A narrow propagator that declines to infer
anything on complicated turns is useful if it is sound on ordinary ones.

## From a search trace to a replay people can watch

`record.rs` records `Arrange` and `Bind` alongside choices. Those are useful
search operations, not actions a player took. Replaying them successfully
shows that the search can repeat its result. It does not by itself show that
one initial library order and legal intervening changes explain those draws.

Treat the search trace as a draft. Resolve deferred bindings back to their
origins. Construct initial hidden zones and explicit outcomes for genuine
random events, then rerun from the start without arbitrary midgame repairs.
For example, a card put on the bottom cannot become the next draw merely
because the observation names it. A shuffle, search or other legal explanation
must intervene if other cards remain above it. Re-resolve decisions by their
meaning if concrete cards change engine option numbering. Replay must check
legality, not silently select a different option at the same index.

Generate the source comparison from that fresh run, independently of the
search's own agenda. Keep the verified start, decisions, random outcomes,
checkpoint offsets, engine and adapter versions, and a separate audit trail.
Prefer a deterministic, minimally speculative line among fitting alternatives;
never break ties using predictor scores. Persist the chosen record so every
viewer sees the same game. Both the viewer and prediction prompts should be
projections of that record up to the requested moment. Hide private information,
future actions and the result until appropriate. A single reconstruction label
and an optional audit view are preferable to uncertainty markers on every move.

## First implementation sequence

The branch already has synthetic tracing, combat checks, wider fallback passes,
a position table and replay tooling. Its reported 1,509 of 1,588 development
positions reached is not a whole-game completion rate. Establish that baseline
again on a pinned revision before attributing gains to a new solver.

1. **Build the whole-game verifier and scorecard first.** Run existing records
   through it. Count terminal omissions, hidden-zone inconsistencies and source
   discrepancies separately from search failures. Keep examples of each.
2. **Prototype the complete propagation loop for hidden-card origins.** The
   handoff attributes 9 of 23 synthetic losses in one investigation to hidden
   cards. That is a reason to try this first, not an estimate of gains on real
   games. Cover discard, mill, graveyard return and competing copies. Make the
   solver explain every exclusion. Test rollback and cache equivalence.
3. **Compare with the old search under equal budgets.** Use the same full games,
   not just the same target turns. Count verified gains and regressions by game,
   CPU time, and wrong visible facts in synthetic games. Keep separate held-out
   games. Measure both whether the known line survives and whether a different
   legal witness fits.
4. **Expand based on conflicts.** Add the next relation that explains repeated
   failures. Keep source interpretation fixes and engine bugs separate from
   search improvements. Use unresolved segments for diagnosis, never splice
   them into the published replay.

Minimum regression cases: a later return forces an earlier mill; either of two
origins fits; two demands compete for one physical card; a scry constrains a
later draw; a shuffle releases that constraint; an early payment prevents a
later cast; the winner is right but a terminal action is missing; and a player
concedes in the middle of a turn. In each case test the replay, not only the
solver's success flag.

[State evaluation](17lands-state-evaluation.md) is one downstream use. The
reconstruction is worth doing even if a predictor scores exactly the same on
raw observations.
