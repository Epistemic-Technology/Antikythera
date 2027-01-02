# Loops

How the engine handles CR 732 (taking shortcuts) and CR 104.4b (a loop of mandatory actions is a draw). The code is in [`engine/loops.rs`](../../crates/antikythera-core/src/engine/loops.rs). Decided December 2026.

## What the rules ask

- A loop of mandatory actions is a draw (CR 104.4b, 732.4).
- A player may propose to repeat a sequence of choices a number of times. It must be predictable, and can't depend on the outcome of a random event (CR 732.2a).
- Each opponent accepts it or names a place where they will do something else (CR 732.2b). Play goes to the last place named, and the player who shortened it must then make a different choice (CR 732.2c).

## What counts as a loop

The same choices made twice in a row, coming back to the same place in the turn (step, stack, player to act) with nothing the player making them used up: not life, energy, mana, cards in hand or graveyard, permanents, untapped permanents, or counters. What grows (tokens, life, mana) and what happens to the opponent may differ. So six activations of firebreathing aren't a loop, since the lands stay tapped.

A loop is made of whole actions: casting a spell, activating an ability, passing so that something resolves. "The player with priority may suggest a shortcut", and it ends where a player has priority (CR 732.2a), so each time round begins and ends at a decision with priority, and the question is only asked there. What is chosen in the middle of an action is repeated with it, but never makes a loop of its own: exiling alike cards for one delve or escape cost, sacrificing alike tokens for one X, or paying for one spell by hand with alike creatures or Treasures. When triggers alone keep a loop going and the player only chooses their targets, it begins at the pass that lets one resolve.

"The same choice" is the same option, or one that looks the same by card, controller, zone and tapped status and stands in the same place among those alike. That covers a card that is blinked and comes back as a new object, and "the newest token".

The engine doesn't prove that the next time round will work. It takes the choices one at a time through the ordinary step function, and stops as soon as one isn't on offer, so nothing illegal can happen and a trigger nobody expected gets its decision.

A loop isn't offered when anything in the cycle used the random generator (shuffles, coins, dice), drew a card, changed a library other than by milling, or was a scry or surveil. Milling is allowed: the cards are unknown but the choices don't depend on them, and tournament practice allows it. Nor is a loop offered in which the opponent also acts at priority.

## The questions

1. The player is asked how many more times to repeat it, up to 1,000 for one loop in a turn (`LoopCount`). Declining settles it for the turn.
2. If the opponent had priority in the cycle they accept, or name a smaller number (`LoopResponse`). With more than one place where they had priority they then choose which (`LoopPlace`): in response to Kiki-Jiki, or to the Exarch's trigger.
3. The repetitions are carried out. An opponent who stopped the loop has priority without the option to pass, unless passing is all they can do. In that case they aren't asked about that loop again this turn. Nobody can stop the same loop more than ten times a turn.

The questions stand between two decisions of the game and don't touch its state. They are answered through `Engine::step` and recorded like any other, so records replay. An older record with a loop in it won't: the version check and the trace report that.

The repetitions don't count towards the 1,000 resolutions that end a turn in a draw.

## Draws

A position is compared whole, except for what only grows, such as the turn's history. When it comes up five times and no player chose anything in between, the game is a draw. Passing isn't choosing: a player who could have broken the loop had the chance each time round. Five and not two, because some abilities count how often they have resolved this turn.

A mandatory loop that changes something is left to run. Either it ends the game (Exquisite Blood and Sanguine Bond), or it reaches the cap of 1,000 resolutions, which stays as the backstop and is a draw. While the life of some player above 0 keeps falling to a new low the cap is put off, 500 resolutions at a time and at most 20 times a turn: such a chain ends by itself, and one life at a time from 600 takes 1,200 resolutions. A player who keeps choosing a loop by hand and never takes the shortcut reaches the cap as well. Triggered abilities that set each other off as they are put on the stack (two Scalelord Reckoners, each targeting the other) never let anything resolve or a player have priority: their rounds are counted against the same cap (`GameState::trigger_rounds`), and that too is a draw (CR 104.4b).

## Cost

Nothing is recorded until a turn looks like a loop: an ability activated twice, a card of one name cast three times, or twelve resolutions. Until then each step makes a few comparisons, and each action is counted in a small fixed table. After that each real choice stores a summary of the position until the turn ends.

This is why a loop is offered after the third time round and not the second.

## Left out

- Loops across several turns, and shortcuts that aren't loops ("pass until your end step").
- CR 732.3, a loop both players keep going: neither is asked, and the cap ends it.
- Declining a loop doesn't force a different choice.
- Mana from a `mana` line of a card file isn't offered by hand (see KNOWN-ISSUES), so a loop needs an `activated {T}: add ...` line to make floating mana. Devoted Druid has one.
- Two effects that follow prevented damage and set each other off (two Channel Harms) happen inside one event and keep their own limit of 50.
