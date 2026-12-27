# Payment by hand

Decided 2026-12-26.

## What the rules require

A player pays a mana cost by activating mana abilities (CR 601.2g, 602.2b)
and then spending mana from the pool, each in the way they choose (CR
601.2h). They may also activate a mana ability whenever they have priority or
are asked for a mana payment (CR 605.3a), choose which creatures convoke
taps (CR 702.51a), and announce how hybrid and Phyrexian symbols are paid
(CR 601.2b). Which lands stay untapped, and what floats, decides games.

## Decision

- **Off by default.** The engine pays, by the canonical plan, as before.
  `Engine::set_pay_by_hand(player, true)` turns payment by hand on for one
  player. Agents that search or play many games keep the smaller tree, and
  the default costs one test for each action and each payment.
- **One step at a time.** Each payment asks `DecisionKind::PayMana` until it
  is complete. The first option, `Done`, leaves the rest to the engine. The
  others tap a permanent for one mana, which is spent at once
  (`TapForMana`), spend a mana from the pool (`SpendMana`), or activate any
  other mana ability (`ActivateForMana`). A payment listed as one option per
  complete plan would have too many options to read.
- **Only steps that can be finished.** A step is offered only if the rest of
  the cost can still be paid after it, so a payment never has to be undone
  (CR 733). A mana spent pays a symbol of its own kind first, then generic.
  The rest is the whole cost: life, and what is tapped, sacrificed or
  discarded for its other parts, are kept (CR 118.3, 119.4).
- **No empty questions.** Permanents that nothing tells apart are one
  option, and where one tap or one mana is the only way to go on, it isn't
  asked.
- **What an ability does is found by doing it.** An activation, and a tap
  under Mana Flare and the like, is carried out on a copy of the state, one
  copy for each way of answering what it asks. The option says what mana it
  makes. An ability the planner can't foresee can therefore still pay.
- **Lands can be tapped at priority** by a player who pays by hand
  (`Choice::TapForMana`), also for restricted mana.
- **Two other costs ask too**: the creatures a teamwork cost taps, and the
  permanents "remove counters from among" takes them from (CR 601.2h).
- **The record says who paid by hand** (`GameRecord::by_hand`, `MatchRecord::by_hand`), so a replay
  asks the same questions. It is left out when nobody did; older records
  read as before.

The code is in `engine/casting/by_hand.rs`.

## Left out

- What may be cast is still judged by the planner. A spell that only an
  ability it doesn't use can pay for (an altar's, Doubling Cube's, one in a
  graveyard) isn't offered until the mana floats. Listing those would mean
  a search of every mana ability for every card in the hand at each
  priority.
- A mana cost of an ability activated during a payment is paid by the
  engine. To choose there too, activate it at priority.
- Mana in the pool isn't marked as made by a snow source, so {S} is paid
  only by a tap.
