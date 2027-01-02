# Scenario file syntax

Scenario files (`*.scn`) hold rules tests: set up a board, script actions at
points in the turn structure, run the engine, and assert on the result. The
runner drives the engine through its ordinary decision interface, so every
scripted action is checked against the engine's own list of legal options.
An action that is not legal fails the scenario; so does an action whose point
in the game is never reached.

Players are `A` (index 0) and `B` (index 1). Comments start with `#` or
`//`. Card names are quoted (a quote inside a name is `\"`: `"Dr. Leonard \"Bones\" McCoy"`). One statement per line.

```
scenario "name" {
  <setup lines>
  <scripted actions, run_to, and assert lines in any order>
}
```

## Setup

| Line | Meaning |
|---|---|
| `life A 15` | Starting life (default 20). |
| `lenient combat` | A scripted attacker or blocker that may not be declared is left out instead of failing the scenario, also when no attack or block could be declared at all, as XMage's tests declare them, and one a requirement forces to join is added, and of several creatures of a name one that may attack is taken; a queued `no` under an attack tax ("can't attack you unless their controller pays") declares no attackers, and an attacker with no `at` attacks the player; converted tests use it. An unscripted division of an attacker's combat damage is then XMage's default too: lethal damage to each blocker in order, the rest to the player (trample) or the last blocker; queued `answer A: x N` lines there are the amounts for its blockers in order, as XMage asks for them. |
| `pay_by_hand A` | A is asked how costs are paid: also which creatures a teamwork cost taps and which permanents "remove counters from among" takes them from (`choose "Grizzly Bears"`, one at a time; `choose done` taps no more). A `pay` or `tap` line of a player implies it. |
| `lenient targets` | An unscripted target that may be the opponent is, rather than the first legal one, and an optional one that may not is declined, an unscripted X is the greatest that can be paid, Phyrexian mana is paid with life, a queued target that isn't legal waits while a later one is or while there is only one legal target (which is taken), an ability's targets left off its `activate` line are chosen so, an unscripted target of a source that destroys, exiles or damages is a permanent of the opponent's where one is legal, a queued card that a library search doesn't offer but the library holds declines that search (it is a later one's: "a card named X and/or a card named Y"), a queued permanent's name says yes to a "you may" (XMage asks which to sacrifice), a face-down creature answers to its card's name, as XMage's test player chooses; a `none` queued for a target the engine didn't ask for is dropped, and an `activate` whose source offers nothing takes the only other activation there is (a transformed or granted ability), and a `cast` that can't be paid for has the mana abilities on offer activated first (one that costs life, Boseiju, Who Shelters All), and a `from graveyard mutated` cast of a card by then in the hand is cast from there, and a `from graveyard` cast that isn't offered takes the only cast from a graveyard there is, and an `activate` naming a card that is now another face of its permanent (a crafted Sunbird Standard) activates that permanent; and a `cast` aimed only at players that no scripted target of it could take is left uncast; the question-by-question differences are bridged too: a queued target the only legal one isn't leaves the only one taken, a `none` at a pick that can't be skipped waits (or ends an "any number" pick), a `no` to one zone of a search of several is dropped, numbers of each color queued for mana "in any combination of colors" are spent a mana at a time, a `yes` after a `no` still pays a Phyrexian symbol with life, a `yes` to a copy with nothing named takes the greatest mana value, an unscripted sacrifice for an activation takes the least mana value, and one `no` left over after a spell was copied is let go; converted tests that depend on it use it. `lenient targets own` is the same, except that an unscripted target that may be the player is (a spell that helps its target, which XMage's player aims at itself). |
| `poison B: 2`, `energy A: 3`, `rad B: 3` | Starting poison, energy or rad counters (`assert poison B 2`, `assert energy A 2`, `assert rad B 1` check them). |
| `battlefield A: "Grizzly Bears", 2 "Forest", "Hill Giant" tapped, "Flight" on "Grizzly Bears", "Phantom Tiger" with 2 +1/+1` | Permanents A controls. `N "name"` repeats; `tapped` taps; `on "name"` attaches an Aura to that permanent (either player's); `with N +1/+1` (or any counter kind: `-1/-1`, `+1/+0`, `-0/-1`, `oil`, `arrowhead`, ...; a two-word kind with an underscore, `double_strike`, here and in `assert counters`) puts counters on it (`with 2 -1/-1 and 1 +1/+1`: several kinds). Permanents count as controlled since the turn began, so they may attack. A token's name ("Soldier", "Food") sets up a token (CR 111.1): it ceases to exist once it leaves the battlefield. Where several token definitions share a name ("Wolf"), the definition's own key names one (`"2/2 green Wolf creature"`); the permanent is still named "Wolf" in assertions. Timestamps follow listing order, player A first. |
| `sideboard A: "Lightning Bolt", 2 "Serra Angel"` | Cards A owns outside the game (CR 400.11a: the sideboard), for "a card you own from outside the game" (North Wind Avatar, Extrapolate the Impossible, Turtles Forever). They are not objects until an effect brings one in; such a choice is `choose "Serra Angel"` like any other card choice. |
| `hand A: "Lightning Bolt"` | Cards in hand. |
| `graveyard A: ...`, `exile A: ...` | Likewise. Only `battlefield` takes `tapped`, `on` and `with`; elsewhere they are an error. |
| `library A: "Top Card", "Next Card"` | The library, top card first, in exactly this order. Without this line the player gets 40 Plains so draws succeed. `library A:` with nothing gives an empty library. |
| `start turn 2 B precombat_main` | Where play begins: turn number, active player, and step (default `untap`). Default `start turn 1 A`. There are no mulligans; the starting player skips the draw step of turn 1 (CR 103.8a), so nothing triggers at its beginning and `run_to turn 1 draw` stops at the main phase. Each player has begun the turns they would have if the players had taken turns in order from turn 1, ending with this one ("your first, second, or third turn of the game": `start turn 5 A` is A's third turn, B's second). |
| `opening hand` | Before play begins, each player, starting with the active player, is asked about each card in their hand with "If this card is in your opening hand, you may begin the game with it on the battlefield." (CR 103.6a): `turn 1 A: accept "Leyline of Sanctity"` puts it onto the battlefield, `decline` keeps it in hand; unscripted, it is put onto the battlefield. Without this line hands are not asked about. |
| `seed 7` | RNG seed (only matters if something random happens: shuffles, die rolls, coin flips, cards chosen at random). The same seed gives the same outcomes, so a scenario picks one for the result it tests. |
| `skip "reason"` | Parse but do not run. The reason has to take one of the forms in `tests/skips.rs`, which also fails when the scenario passes. |

The same zone may be listed more than once; the lines accumulate.

In a hand, library, graveyard or exile a card is always the whole card,
even when listed by its back face or by one door of a Room: it has its
front face's name there (CR 712.8a) or both doors' (`"Unholy Annex //
Ritual Chamber"`), and either door can be cast by name. On the battlefield
the name given is the face that is up. An `assert ... contains` finds the
card by either name; `lacks` reads the name as written.

There is no setup line for a commander, so of an ability about commanders
only its restriction can be tested.

## Scripted actions

```
turn <N> [<step>] <player>: <action>
illegal turn <N> [<step>] <player>: <action>
```

An action fires the first time its player is offered a matching decision
during that turn and step. With additional combat phases (CR 500.8),
`turn 2 declare_attackers combat 2 A: attack "X"` fires only in the
turn's second combat phase (counted from 1; any combat step, and the
main phase that follows it until the next combat begins). `turn 1 upkeep
2 A: ...` likewise fires only in the turn's second upkeep step, which may
come after its main phases (Obeka, Splitter of Seconds); without the
number an upkeep line is for one before the turn's draw step, and an
`illegal` one fails if the scenario began after that and the turn gets
another upkeep. `illegal` inverts the check: the action must
*not* be among the legal options when the point is reached; the default
choice is taken instead. Either way the point must be reached, or the
scenario fails. An `illegal` cast or activation with `targeting` also
passes when the action is legal but one of the scripted targets is not,
or is never asked for (checked by taking the action on a copy of the
game, with the scripted mode and X). With `mode N` it also passes when
that mode can't be chosen (CR 700.2a), and the targets are judged for
that mode only. What a legal `cast` line scripts besides (`kicked`,
`gift`, `conspired`, `other_cost`, `sacrificing`, `dividing` and the rest)
is passed over when the engine does not offer it, and the spell is cast
without: assert what it should have done. An `illegal` cast with `sacrificing` or `discarding`
passes when that object isn't offered for the cost; a cost the cast
never asks for fails the scenario.

Lines at one point are judged in file order. `unmorph`, `unlock` and the
other special actions can be made at any priority, so they wait for the
`play`, `cast`, `activate`, `check` and `wait` lines above them at that
point: their player's own, and for an `illegal` one the other player's
too. An `illegal` one that such a line kept from ever being judged fails
the scenario: put it in a later step. An `accept`, `decline` or `choose`
that answers no decision fails the scenario, and an assertion that fails
first lists the lines above it not used so far.

Several `illegal ... block` lines in one step are judged together, as one
declaration with the legal `block` lines of that step: they pass when the
blocks can't all be made, even if one of them alone could be. To test
that each block is illegal by itself, use a separate scenario for each.

While one player controls another (Mindslaver, CR 723), the controlled
player's decisions are the controlling player's, so their lines are too:
`turn 4 A: cast "Grizzly Bears"` casts B's card during B's turn that A
controls, and `turn 4 A: attack`, `choose`, `trigger` and the rest answer
B's decisions. A `cast` or `activate` line naming a card or permanent of
only one of the two players waits for that player's decision.

| Action | Default step | Notes |
|---|---|---|
| `play "Forest"` | `precombat_main` | Play a land from hand. |
| `cast "Shock" targeting "Hill Giant"` | `precombat_main` | Targets are comma-separated: `"name"`, `B "name"` (controller-qualified), or `player B`. Exactly as many as the spell needs (any number within a variable group's bounds); `targeting auto` takes the engine's first legal option for each (what converted XMage tests use when the test let XMage pick). A target named for an optional place ("up to one target artifact") that the engine passes over, nothing being legal there, fails the line; write `none` for each place left unfilled before a later target. To test a restriction with `targeting auto`, list the illegal candidate first in the setup: it is taken if the engine wrongly allows it. `none` declines an optional ("up to one") target and keeps the later ones in place: `cast "Explosive Entry" targeting none, "Grizzly Bears"` (CR 601.2c); with nothing legal for it the engine declines it unasked, and `none` still holds its place. A target "chosen at random" (Goblin Test Pilot) is picked by the engine and is not scripted. Add `in response to "Spell"` to fire only while an object of that name is on the stack, and `in response to trigger "Gruff Triplets"` only while an ability of a source of that name is (after the creature spell has resolved, while its enters trigger waits); `in response to copy "Agonizing Demise"` only while a copy of that spell is, and `not in response to "Spell"` (or `trigger`, `copy`) only while there is none of it on the stack, whatever else is there; `in response to trigger "Robot Domination" ability 2` waits for the second of its triggered abilities, and `in response to top "X"` for an object of that name on top of the stack. Such a line also waits while what it is aimed at isn't there. Sorcery-speed spells wait for an empty stack and retry at the player's next priority in the same step. A face's name casts that face: an adventure or split half from the hand, or the prepare spell of a prepared permanent the player controls (`cast "Rampant Growth"`, a copy, CR 722.3c), or a modal double-faced card's back face (`cast "Photon, Living Light"`; a land face is `play "Murkwater Pathway"`, CR 712.12). A card named in neither the hand nor exile nor the top of the library may be one of the player's `sideboard` cards a permission lets them play (The Holodeck: `cast "Serra Angel"`, `play "Forest"`), by a face's name too (Wish: `cast "Tear"`), and with `evoked`, `dashed`, `overloaded`, `alternative`, `bestowed`, `face_down` and the like. |
| `cast "Turn // Burn" targeting "Craw Wurm", player B` | `precombat_main` | A split card with fuse cast from the hand as both halves (CR 702.102): the card's whole name, the left half's targets first. The targets may also come from the queue (`target A: "Craw Wurm"`, `target A: player B`). `cast "Burn"` casts the one half. |
| `cast "Abrade" mode 2 targeting "Rod of Ruin"` | `precombat_main` | A modal spell (CR 700.2): `mode N` (1-based) chooses the mode before targets; the targets are the mode's. For a spree spell (CR 702.172), N is the set of modes as bits: `mode 1` the first, `mode 2` the second, `mode 3` both, `mode 4` the third, `mode 7` all three; the targets are the chosen modes' in order. For "choose one or more" and "choose up to N" (CR 700.2), N is the set as bits the same way, "up to N" ending with no mode at all after the sets. For a pawprint spell (CR 700.2i), N numbers the combinations in dictionary order (see the DSL's `pawprint`; for the Seasons, `mode 5` is the first mode five times, `mode 13` the second twice, `mode 15` the third). Unscripted, the first mode with legal targets is chosen. |
| `cast "Twin Bolt" targeting "Grizzly Bears", player B dividing 1, 1` | `precombat_main` | A spell that divides damage or counters among its targets (CR 601.2d): `dividing` gives each target's share, in target order, after `targeting`. Unscripted, the engine's first division. A variable number of targets ("X target creatures", "any number of target ...", CR 601.2c) takes as many as are scripted; the rest are declined. |
| `cast "Blaze" x 3 targeting player B` | `precombat_main` | `x N` chooses X for a spell with {X} in its cost (CR 601.2b); the scenario fails if the player cannot pay for it. Unscripted, X is 0. `replicated N` (in the same place) pays a replicate cost N times (CR 702.56a; `replicated N replicated M` the first and second of a spell with two, CR 702.56b), and `multikicked N` a multikicker cost (CR 702.33c), after `x N` for a spell with both (`cast "Comet Storm" x 3 multikicked 2 targeting ...`); unscripted, none; `illegal ... replicated N targeting ...` checks that N times can't be paid. `paying_life N` (after `x`) pays N of the spell's Phyrexian mana symbols with 2 life each (CR 601.2b, 107.4f: `cast "Dismember" paying_life 1 targeting "Hill Giant"`); the scenario fails if that many can't be (the rest of the cost unpayable, or too little life), and `illegal ... paying_life N targeting ...` checks it; unscripted, as few as the mana allows. |
| `cast "Bone Splinters" sacrificing "Goblin" targeting "Hill Giant"`, `cast "Tormenting Voice" discarding "Forest"` | `precombat_main` | Additional costs (CR 601.2h): what to sacrifice or discard. The order is `from graveyard`, `kicked`, `mode`, `x`, `sacrificing`, `discarding`, `targeting`. Unscripted, the engine's first option. `other_cost` (after `alternative`) pays the second of two additional costs ("sacrifice a creature or pay {3}", CR 601.2b): `cast "Lash of the Balrog" other_cost targeting "Hill Giant"`; otherwise the first that can be paid. |
| `cast "Mardu Scout" dashed` | `precombat_main` | Cast for the dash cost (CR 702.109). (`from graveyard dashed`, and `from graveyard` before the other alternative costs, by a permission to cast it from there. `evoked` likewise casts for the evoke cost, CR 702.74; `warped` for the warp cost, CR 702.185, and `from graveyard warped` from the graveyard by "You may cast this card from your graveyard using its warp ability."; `from graveyard permitted` from the graveyard by a permission to cast it from there, such as Lurrus of the Dream-Den's, rather than by its own way from there such as escape, CR 601.3 or for a flashback cost given to a card with flashback of its own (Snapcaster Mage), CR 702.34a (plain `from graveyard` falls back to either when the card's own way isn't offered); `from graveyard escaped` with the escape a permanent gives it (Underworld Breach) where the card has another way from there too, such as flashback, its own permission or its own escape, CR 702.138a (or the card's only escape; plain `from graveyard` falls back to it the same way); `free` from hand without paying its mana cost by a static permission such as Omniscience's, CR 118.9, or from exile or the top of the library by one that names no zone such as Fires of Invention's (from a graveyard, plain `from graveyard` falls back to it) (`cast "Burn" free`, `cast "Stomp" free` for a half or an Adventure by its own name; `free prototyped` as a prototyped spell, CR 718.3); `sneaked` for the sneak cost during the declare blockers step, CR 702.190, with `sacrificing "Grizzly Bears"` naming the unblocked attacker it returns (`from graveyard sneaked` casts the card from the graveyard that way, Ninja Teen); `impending` for the impending cost, CR 702.176; `webslung` for the web-slinging cost, CR 702.188, with `sacrificing "Grizzly Bears"` naming the tapped creature it returns; `harmonized` from the graveyard for the harmonize cost, CR 702.180, with `tapping "Hill Giant"` naming the creature tapped to reduce it; `alternative` for the alternative cost the card's own text offers, CR 118.9, or one a permanent gives it (Leyline of Mutation; a card exiled with a permission to play it is found there too; the top card of the library, by a permission paying life such as Bolas's Citadel's beside one for its mana cost, CR 601.3), with `sacrificing "Mountain"` naming the permanent it sacrifices or returns; `prototyped`, `blitzed`, and `prowled` are the same, named for prototype, blitz, and prowl, CR 702.160, 702.152, 702.76; for a card with a way of its own, `alternative granted` for the cost a permanent gives it, and `prototyped granted` as a prototyped spell for that cost, CR 718.3.) A bargained spell (CR 702.166) names what it sacrifices with `sacrificing "Ornithopter"`, and then takes the targets "If this spell was bargained, target ..." gives it; unscripted, it isn't bargained. Casualty (CR 702.153) likewise: `sacrificing "Grizzly Bears"` pays it; unscripted, it isn't paid. For "Casualty X" (Ob Nixilis, the Adversary), `x N` before it chooses X, at most the sacrificed creature's power; unscripted, X is that power. |
| `cast "Mardu Scout" any_cost` | `precombat_main` | If the card cannot be cast the plain way, cast it whichever other way is offered (its dash or evoke cost, an alternative cost, without paying). After `from graveyard`. Converted XMage tests use it, since XMage's tests name only the card. |
| `cast "Nimbus Naiad" bestowed targeting "Grizzly Bears"` | `precombat_main` | Cast for the bestow cost as an Aura spell (CR 702.103); the target is the creature it enchants. `from graveyard bestowed` casts it from the graveyard (Detective's Phoenix). |
| `cast "Dreamtail Heron" mutated targeting "Grizzly Bears"` | `precombat_main` | Cast for the mutate cost (CR 702.140); the target is the creature it merges with. As it resolves `accept "Dreamtail Heron"` puts it over the creature (the default), `decline "Dreamtail Heron"` under. `from graveyard mutated` casts it from the graveyard (Brokkos, Apex of Forever). |
| `cast "Electrickery" overloaded` | `precombat_main` | Cast for the overload cost (CR 702.96), without targets; from the hand, or a card in exile the player may play. |
| `cast "Clutch of Currents" awakened targeting "Hill Giant", "Forest"` | `precombat_main` | Cast for the awaken cost (CR 702.113); the land it awakens is the last target. |
| `cast "Baithook Angler" disturbed` | `precombat_main` | Cast the card transformed from the player's graveyard for its disturb cost (CR 702.146); the targets are the back face's. |
| `cast "Burn Trail" conspired targeting player B` | `precombat_main` | Conspire the spell (CR 702.78), tapping the first two creatures the engine offers that share a color with it (`answer A: "Raging Goblin"` names one); unscripted, it isn't conspired. `conspired` is passed over, without failing the scenario, when the engine doesn't offer it; assert the result. A spell with several instances of conspire is asked for each: `conspired` pays the first only. As the copy is made, `choose "Hill Giant"` gives it a new target (CR 707.10c); unscripted, it keeps the spell's. `teamwork` likewise casts a spell using teamwork, the engine tapping the creatures. |
| `cast "Kodama's Might" splicing "Glacial Ray" targeting "Grizzly Bears", player B` | `precombat_main` | Splice cards from hand onto an Arcane spell (CR 702.47), in order (comma-separated), after `discarding` and before `targeting`; the targets are the spell's own, then each spliced card's. Unscripted, nothing is spliced. `illegal cast ... splicing "X"` casts the spell and checks that X is not offered for splicing. |
| `cast "Goblin Bushwhacker" kicked` | `precombat_main` | Pay the kicker (CR 702.33), and a buyback (CR 702.27) or offspring (CR 702.175) cost, or an optional additional cost ("you may collect evidence 6", "you may blight 1"). The engine offers the choice only when the kicker can be paid on top of the cost; unscripted (or unaffordable), the spell is not kicked. "Buyback—Sacrifice a land." takes `kicked sacrificing "Forest"`. `gift` (in the place of `conspired`) promises a gift (CR 702.174): `cast "Into the Flood Maw" gift targeting "Darksteel Relic"`; the targets are those the spell has with the gift promised ("If the gift was promised, instead ... target ..." replaces the others). Unscripted, the gift isn't promised, unless only the promised spell has legal targets. |
| `cast "Atarka Efreet" face_down`, `unmorph "Atarka Efreet"` | `precombat_main`; any step | Cast a morph or disguise card face down for {3} (CR 702.37c), from the hand or, with a permission that covers it, the top of the library, exile (`from exile face_down`) or the graveyard (`from graveyard face_down`); turn the face-down permanent that is that card face up (CR 116.2b). A face-down permanent is named "face-down creature" in assertions. `illegal ... unmorph` checks it can't be turned face up there (its morph cost can't be paid). A morph cost that discards or returns takes the engine's first option. `unmorph "Aurelia's Vindicator" x 2` chooses 2 for the X in its cost (CR 107.3; without `x`, 0). A manifested or cloaked creature card with morph or disguise may be turned face up for its mana cost too (CR 701.40c, 701.58c): when both costs can be paid, `choose "2"` after the `unmorph` line pays the mana cost; unscripted, the morph or disguise cost. |
| `unlock "Widow's Walk"` | `precombat_main` | Special action: unlock that locked door of a Room the player controls by paying its half's mana cost (CR 709.5e). |
| `ignore "Leonin Arbiter"` | any step | Special action: pay that permanent's cost to ignore its "Players can't search libraries." until end of turn (any player, any time they have priority). |
| `suspend "X"`, `foretell "X"`, `plot "X"` | Special actions: suspend, foretell, or plot (CR 702.170a; as a sorcery, so it defaults to `precombat_main`) card X from the hand. `suspend "Fungal Behemoth" x 3` chooses X for "Suspend X" (CR 702.62a; unscripted, 1). A foretold or plotted card is then cast with `cast "X"` on a later turn. |
| `turn 3 upkeep A: cast "X" targeting ...` | A card cast by a trigger as it resolves (suspend, rebound, madness, cascade) is always cast when the trigger offers it; a scripted `cast "X"` there supplies its targets, its `sacrificing` and `discarding` costs (and, for a card a madness trigger casts, its `x N` and `dividing`). A card in the graveyard that nothing offers to cast at priority waits for the effect that casts it ("you may cast target instant card from your graveyard without paying its mana cost"); a card chosen from the hand for such an effect is `choose "X"`. |
| `cast "Firebolt" from graveyard targeting player B` | `precombat_main` | Cast with flashback (CR 702.34) from the player's graveyard, for the flashback cost; the card is exiled as it leaves the stack. An Adventure half's name (`cast "Dread Whispers" from graveyard`) casts that half of the graveyard card, as a permission like "you may cast it from your graveyard as an Adventure" allows. |
| `cast "Starnheim Unleashed" from exile` | `precombat_main` | Cast the copy in exile (foretold, plotted, on an adventure, or playable from there) though one in the hand could be cast too. Plain `cast` takes the one in the hand if it can be cast, else the one in exile. `from exile prototyped granted` casts an airbent card as a prototyped spell for its {2}, CR 718. |
| `attack "X", "Y"` | `declare_attackers` | Several `attack` lines for the same turn combine into one declaration. `attack "X" at "Jace Beleren"` (or `at player B`) says what the creature attacks when the defender controls a planeswalker (CR 508.1a); unscripted, the player. `illegal attack "X" at "Jace Beleren"` attacks with X and checks it can't attack that planeswalker (a goaded creature, CR 701.15b). |
| `choose "Grizzly Bears"` (step `declare_attackers`) | `declare_attackers` | With banding (CR 702.22c), after attackers are declared each attacker with banding in turn leads a band: each `choose` adds the named attacker to the band being formed; unscripted (or `choose done`), the band is closed. A creature blocking one creature of a band blocks the band. |
| `block "Attacker" with "Blocker"` | `declare_blockers` | Several lines combine. The same attacker may be named twice to double-block it, and the same blocker twice for a creature that can block several attackers (CR 509.1a). A lone block by a creature that "can't block alone" is offered and then undone, so assert the result rather than write `illegal ... block`. |
| `choose "Mountain"` (step `declare_attackers` or `declare_blockers`) | `declare_attackers` | An attack or block tax (Ghostly Prison, Archangel of Tithes; CR 508.1h, 509.1g): the permanent tapped for each mana of it, one line per mana, asked while the lands left differ (not for two Plains); unscripted, the engine's payment. An attack target whose tax can't be paid, with the other attackers attacking what costs least, isn't offered. |
| `assign "Attacker" to "Blocker" 2, player B 4` | any combat damage step | Divide combat damage among blockers (and the player, with trample). A blocker blocking several attackers divides its damage among them the same way: `assign "Palace Guard" to "Grizzly Bears" 1` (a recipient left out gets 0). A name written twice names two blockers of that name, in order: `assign "Sire of Seven Deaths" to "Grizzly Bears" 2, "Grizzly Bears" 2, player B 3`. Unscripted divisions take the engine's first option. |
| `discard "Card"` | `cleanup` | Choice when discarding to hand size. Also the card chosen from another player's revealed hand to discard or exile ("You choose a nonland card from it"): `turn 1 precombat_main A: discard "Shock"`. For "discard two cards unless you discard an artifact card", `discard "X"` discards that artifact card and `choose done` (any step) declines it, so the player discards two cards instead (each a `discard` line). |
| `pay with "Plains", "Taiga" for green, pool red` | any step | How the cost of the player's action above it is paid, a step at a time (CR 601.2g-h): a permanent's name taps it for one mana (for convoke or waterbend too) or activates a mana ability of it, `for` giving the mana it makes (all of it, if several: `"Mountain" for red red` under Mana Flare) and `sacrificing "X"` or `discarding "X"` what its cost gives up (`"Phyrexian Altar" for red sacrificing "Grizzly Bears"`); `pool red` spends a mana that is in the pool (`pool restricted red`: one that may be spent only on some things, CR 106.6). An activation's mana goes into the pool, so spend it with `pool`. What the line leaves is paid by the engine. The scenario fails if a step isn't offered, being impossible or leaving the rest of the cost unpayable; `illegal ... pay with` checks that its last step isn't. A payment that can be made in one way only isn't asked about, so a `pay` line for it fails. A scenario with a `pay` or `tap` line has its player pay by hand throughout ([decision](../../docs/decisions/payment-by-hand.md)). |
| `tap "Taiga" for green` | `precombat_main` | Tap a permanent for one mana while its player has priority (CR 605.3a); the mana stays in the pool. Without `for`, the first kind it makes. `activate "Forest"` does the same for a land whose only abilities make mana; `illegal activate` leaves those out (use `illegal tap`). |
| `trigger "Blood Artist" targeting player B` | any step | A triggered ability of that source, or of the card the ability is from if the source now has another name: `trigger "Superior Spider-Man"` is his own "When you do, exile that card" and `trigger "Gravedigger"` the enters trigger of the card he copied. When the player controls several triggers waiting to go on the stack, the scripted ones go first, in file order (the first put on the stack resolves last). `targeting` gives the ability's targets, chosen as it goes on the stack (CR 603.3d), and `dividing 2, 1` after them each target's share of a divided amount (CR 601.2d), as for `cast`. `trigger "Aven Surveyor" mode 2 targeting "Hill Giant"` chooses the mode of a modal triggered ability (CR 700.2, 603.3c; 1-based, before `targeting`); the targets are the mode's. Unscripted triggers take the engine's first option (the first mode with legal targets). `illegal trigger "Kor Hookmaster" targeting "Grizzly Bears"` checks that target is refused; a legal `trigger` line of the same source at the same point then gives that trigger its targets (otherwise the engine's first legal one). With several targets (`targeting "A", "B"`), the legal ones before the first refused one are taken and that one is checked; all legal fails. |
| `surveil "Hill Giant"`, `scry "Forest", "Island"`, `surveil none`, `scry "Forest", "Island" in order top "Swamp", "Plains"` | any step | Which of the cards looked at go to the graveyard (surveil, CR 701.25a) or the bottom (scry, CR 701.22a; fateseal, CR 701.29a, is answered by `scry`), named in any order; the rest stay on top. Unscripted, all stay on top. Then the order of each pile: `in order` puts a scry's cards on the bottom in the line's order (the first named nearest the top), and `top "Swamp", "Plains"` puts the cards kept back on top in that order, the first named on top (cards not named follow them in their order). Without them each pile keeps its order, as unscripted. Of more than four cards, the cards are asked one at a time and a scry always puts them on the bottom in the line's order; `top` answers the order of the kept cards, as do `choose "Grizzly Bears"` lines (one for each but the last). A look that puts the cards back in any order (Ponder) asks only their order: `scry none top "Swamp", "Plains"` for up to four cards, `choose` lines for more. |
| `apply "Furnace of Rath"` | any step | When several replacement or prevention effects apply to one event, the affected player chooses which applies first (CR 616.1): apply the effect from that card. What a resolving spell's own rules or the way it was cast do is `apply "buyback"`, `"rebound"`, `"plot"`, or `"exile for the way it was cast"` (Kess, Dissident Mage's permission; flashback). Unscripted choices take the engine's first option. |
| `activate "Prodigal Sorcerer" targeting player B` | `precombat_main` | Activate an ability of a permanent the player controls (CR 602). `mode N` (after `ability N`, before `x`) chooses the mode of a modal activated ability (CR 700.2; 1-based; the targets are the mode's; unscripted, the first mode with legal targets): `activate "Lost Jitte" mode 2 targeting "Hill Giant"`. `x N` (after `ability N` and `mode N`) chooses X for an ability with {X} in its cost, or "exile X cards" (unscripted, 0). `paying_life N` (after `x`) pays N of the ability's Phyrexian mana symbols with 2 life each (CR 602.2b, 601.2b); unscripted, as few as the mana allows. `ability N` picks the Nth of the permanent's activated abilities (a planeswalker's loyalty abilities, CR 606); `sacrificing "Goblin"` names the permanent paid for a "sacrifice a ..." cost and `discarding "Forest"` the card for a "discard a card" cost; `targeting` gives the ability's targets, and `dividing 5, 3` after them each target's share of a divided amount (CR 601.2d), as for `cast`. A permanent with several activated abilities offers the first whose costs can be paid. Sorcery-speed abilities (equip) wait for an empty stack like sorceries. `in response to "X"` (last) activates it only while that spell is on the stack, and `in response to trigger "X"` only while an ability of a source of that name is. A `mana {R}` line of the card file is not activated this way; the engine taps for it as part of paying costs. A mana ability written `activated {T}: add {R}` can be, and one with a cost besides {T} has to be, before the spell that spends the mana: `activate "Solar Transformer"`, `choose red`, then `cast "Shock" targeting player B`. A card's ninjutsu (CR 702.49) is activated from the hand the same way, `sacrificing` naming the unblocked attacker returned. `activate B "Flailing Soldier"` activates an ability of a permanent that player controls ("Any player may activate this ability.", CR 602.1). |
| `keep oldest "Isamaru, Hound of Konda"` / `keep newest ...` | any step | Under the legend rule (CR 704.5j), which of the player's legendary permanents of that name to keep. Unscripted, the oldest is kept. |
| `accept "Gravedigger"` / `decline "Gravedigger"` | any step | The answer to that card's "you may" as its spell or ability resolves. Unscripted, yes. Also where an owner puts that card "on their choice of the top or bottom" of their library (or "second from the top or on the bottom", or the card revealed by a clash, CR 701.23): `accept` is the top; and whether to pay for "counter it unless that player pays" of that card (ward): `decline "Owlin Shieldmage"`, the permanent with ward (or the countering spell, or the spell being countered), doesn't pay; for "Ward—Sacrifice a creature." (and "unless they sacrifice ..."), `accept "Vein Ripper"` sacrifices, the permanent named by `choose "Grizzly Bears"`, and `decline` doesn't. An echo cost likewise, in the upkeep and asked once: `turn 3 upkeep A: decline "Thran War Machine"` doesn't pay it. As a spell's total cost is paid with Cavern of Souls's restricted mana able to pay it and other mana able to pay instead (CR 601.2g-h), `decline "Cavern of Souls"` keeps that mana out of the payment (the spell can be countered; the Cavern may still pay {C}); unscripted, it is spent. And an effect's "you may cast that card" as it resolves (CR 608.2g, Breaching Dragonstorm, Chandra, Torch of Defiance): `decline "Hill Giant"` doesn't cast it; unscripted it is cast. With Lich's Mirror replacing a loss as a creature its player owns dies in the same check of state-based actions (its ruling), `decline "Lich's Mirror"` by the creature's controller puts the creature into the graveyard instead of shuffling it away; unscripted, it is shuffled. With "flip two coins and ignore one" (Krark's Thumb, CR 705.3) and the coins differing, `accept "Krark's Thumb"` keeps the heads (won) coin and `decline` the tails (lost) one; unscripted, heads. Several copies offered in turn ("You may cast the copies", Infinite Diversity): one `cast "Lightning Bolt" targeting ...` (or `decline`) line each, in order; each cast takes its own line's targets. "You may tap or untap target permanent" asks twice: first the "may", then `accept` to tap or `decline` to untap (`accept "Stinging Lionfish"`, `decline "Stinging Lionfish"` untaps); queued, `answer A: yes`, `answer A: no`. |
| `activate ability "{2}: Transform" targeting ...` | `precombat_main` | Activate the first ability on offer whose text begins so, whatever has it (a token, a permanent's other face, an ability another card gives it, a card in the graveyard). Letter case, italics and an ability word ("Boast —") don't matter, and `{this}` stands for the source's name and for "this creature". For converted tests, which name abilities by their text; a hand-written scenario is clearer with the source's name. |
| `check can_cast "Cyclonic Rift" overloaded` | `precombat_main` | Whether the player may cast the card that way (a way a `cast` line has: `face_down`, `bestowed`, `disturbed`, `alternative`, ...; `from graveyard`, `from exile`). Likewise `can_unmorph "X"`, `can_unlock "Door"`, `can_foretell "X"`, `can_plot "X"` and `can_suspend "X"` for the special actions, and `can_activate ability "{2}: Transform"` for an ability by its text. Each has its `cannot_` form, which also passes when no ability reads so: mind the spelling. |
| `wait` | `precombat_main` | Pass priority until the stack is empty before any later action of this player at the same point fires (so a second spell is cast after the first resolves rather than in response to it). `wait one`: until one object has left the stack. |
| `loop 40`, `loop 3 at 2` | `precombat_main` | A loop (CR 732.2). For the player who has gone round it, how many more times to repeat it, 1 to 1,000: write the first three times out (the engine starts watching at an ability's second activation), then `loop N`. For the opponent, after how many of those to get priority (0 is at once); `at 2` is the second place in the cycle where they have it, unscripted the first. They must then do something other than pass. The player's later actions at that point wait for it. Unscripted, a loop isn't repeated, and an opponent accepts. `illegal turn 1 A: loop 1` checks that no loop is offered. |
| `check life B 18`, `check can_cast "Shock"` | `precombat_main` | An assertion made when the player has priority at this point, after the player's earlier actions there (so after a `wait`, with the stack empty) and before those written after it (an `unlock` or `unmorph` too). Any assertion, and `can_cast "X"` / `cannot_cast "X"` (cast or play the card, or a half by its own name), `can_play "X"` / `cannot_play "X"` (play it as a land) and `can_activate "X"` / `cannot_activate "X"` (an ability of that permanent; `can_activate "X" ability 2`: the second of its activated abilities; `cannot_activate` with one more than it has says that it has no other, and a higher number is an error), which look at what the player may do. |
| `copy "Serra Angel"` / `copy B "Serra Angel"` / `copy nothing` | any step | What a Clone enters as a copy of (CR 707), or nothing. Unscripted, the engine's first option (a copy). |
| `check life B 18`, `check can_cast "Shock"` | `precombat_main` | An assertion made when the player has priority at this point, after the player's earlier actions there (so after a `wait`, with the stack empty). Any assertion, and `can_cast "X"` / `cannot_cast "X"` (cast or play the card, or a half by its own name), `can_play "X"` / `cannot_play "X"` (play it as a land) and `can_activate "X"` / `cannot_activate "X"` (an ability of that permanent; `can_activate "X" ability 2`: the second of its activated abilities; `cannot_activate` with one more than it has says that it has no other, and a higher number is an error), which look at what the player may do. |
| `copy "Serra Angel"` / `copy B "Serra Angel"` / `copy newest "Serra Angel"` / `copy nothing` | any step | What a Clone enters as a copy of (CR 707), or nothing; of several with the name, the `oldest` or `newest`. Unscripted, the engine's first option (a copy). |
| `choose red`, `choose Island`, `choose Merfolk` (or quoted) | any step | A color or type chosen as a permanent enters ("As this land enters, choose a color") or as an effect resolves ("the color of your choice"); also the color of mana of any color, and `choose colorless` for {C} from "one mana of any type" (Reflecting Pool). "The color or colors of your choice" asks a color at a time: `choose blue`, `choose red`, `choose done`. `illegal ... choose Wall` checks that it is not offered. Also what an effect acts on as it resolves ("tap another untapped creature you control", "return up to two lands": `choose "Forest"`, `choose done`), and which alternative of "A or B" (`choose "2"`, 1-based), and X chosen as an effect resolves ("you may pay {X}": `choose "3"`), what an effect has a player sacrifice or return ("return another permanent you control to its owner's hand", "each player sacrifices a creature", the permanent sacrificed for "unless they sacrifice ...") and the card a library search finds (for "up to three ... cards", `choose done` stops finding more), and each card with a name a search of a player's graveyard, hand, and library finds (The End, Unmoored Ego: offered graveyard, hand, library, or for Unmoored Ego hand, library, graveyard; `choose done` stops), and the card put from the hand onto the battlefield by "you may put a creature card from your hand onto the battlefield" (`choose "Grizzly Bears"`, or `choose done` for none; for these a `choose` naming none of the options waits for a later decision). Unscripted, the engine's first option (white; the first type). A card to dredge instead of drawing (CR 702.52): `choose "Greater Mossdog"`; for the draw step's draw, script it in the upkeep (the step whose passing leads to the draw); unscripted, the card is drawn. |

## Queued answers and targets

```
answer A: yes            answer A: no           answer A: done
answer A: x 3            answer A: "Grizzly Bears"   answer A: "red"   answer A: "2"
target A: "Hill Giant"   target A: player B     target A: none
```

A queue line is tied to no point in the game. Each player has a queue of
answers and a queue of targets, in file order, and each decision the
player meets looks at the front of them:

- A target being chosen for a spell or ability takes the front of the
  target queue, which must be a legal target (the first legal one of that
  name, or with `oldest` or `newest` the one that is; `none` declines an optional target). A target scripted on the
  `cast` line itself comes first; `targeting auto` gives way to the queue.
- Any other choice takes the front answer if it can answer it: `yes`/`no`
  a yes-or-no question, `x N` a choice of X, `done` a choice that can be
  ended, and a quoted text the option of that name or description (a card,
  a color, a type, an alternative's number). A card or permanent picked
  without targeting (a sacrifice, a search) may also come from the front
  of the target queue, and so may a copy's new target (CR 707.10c), where
  `target A: newest "Subtlety"` tells two triggers of one source apart. An entry that cannot answer the decision stays, and
  the decision is made as if nothing were queued. The number a
  `cast` or `activate` line gives (`x N`, `replicated N`, `multikicked N`)
  comes before the queue, as its targets do.
- Some answers read as XMage writes them. The cards a scry or surveil puts
  down come from the front of the target queue, and the order of its piles
  is a name at a time (the last put on top is the topmost). `yes` to "unless
  that player ..." does it and `no` doesn't (with two ways to do it, `yes`
  then `no` is the second way); `yes` to an entwine cost takes
  every mode; `yes` then `x N` to "you may pay any amount of mana" pays N. The card a library search finds comes first from the front
  of the target queue when it names one on offer (a `yes` queued before it
  only says a pick follows), and a queued target `none` there finds nothing.
  A name with `yes` after it, for cards exiled to be cast one at a time,
  casts that card and declines the ones offered before it. For "reveal a
  card from your hand or the top of your library", `no` is the top card. Cards named one after another for "any number" are all of them. `"Grizzly Bears[only copy]"` is
  the one that is a copy; a target may be named so too, and
  `"Grizzly Bears[no copy]"` is the one that isn't. Under `lenient combat`, `done` takes the default
  division of combat damage.
- `no` also declines to exploit a creature (CR 702.110) or to pair with
  soulbond (CR 702.95), and puts a discovered card into the hand instead of
  casting it (CR 701.57).
- Proliferate takes one answer for each permanent or player picked, a player
  as `"player B"`, and `done` to stop before every candidate is picked:
  `answer A: "Grizzly Bears"`, `answer A: "player B"`, `answer A: done`.

A queue entry left over at the end fails the scenario, with one exception:
an entry naming an object the engine has since acted on without asking is
dropped. With a single candidate the engine picks unasked (a crew member, a
craft material, the creature to enlist) where XMage asks. This is how XMage's
tests script their choices (`setChoice`, `addTarget`), and converted tests
use it; hand-written scenarios are clearer with the actions above, which
say where each choice belongs.

Step names: `untap`, `upkeep`, `draw`, `precombat_main` (`main1`),
`begin_combat`, `declare_attackers`, `declare_blockers`,
`first_strike_damage`, `combat_damage`, `end_combat`, `postcombat_main`
(`main2`), `end`, `cleanup`.

Unscripted decisions: keep the hand, pass priority, declare no attackers or
blockers, take the first option otherwise (including trigger order, trigger
targets, the order of replacement effects, the legend rule, where the
first option keeps the oldest permanent, modes, "you may" clauses,
"unless they pay" costs, which are paid if they can be, what to copy,
colors and types chosen, and what to sacrifice or discard for a cost; X is
0).

Names resolve against the current state when the action fires. A copy is
named after what it copies (a Clone copying Serra Angel is `"Serra Angel"`
until it leaves the battlefield). Where a player controls several objects
of the same name, `attack` and `block` lines pick distinct ones in order;
targets and assertions must be unambiguous: qualify with `A`/`B` if both
players control one, and with `oldest`/`newest` if one player controls
several (`newest A "Serra Angel"`). A target written `any "Serra Angel"`
is the first legal target of that name. A name that is not on the battlefield
is looked up in graveyards, for "target creature card in your graveyard",
and then in exile (by owner), for "target exiled card with warp".
A `cast` or `play` of a card not in the hand or playable from exile takes
the top card of the player's library of that name, for "You may cast
creature spells from the top of your library".
A target that names an object that is not a legal choice falls back to
an ability on the stack from a source of that name, for "target
activated ability" (`cast "Rust" targeting "Aeolipile"`), and then to a
spell there of that name, for "target spell" with a permanent of the same
name on the battlefield. Of several, that is the newest, or with
`oldest "Aeolipile"` the oldest.

## Running

| Line | Meaning |
|---|---|
| `run_to turn 2 postcombat_main` | Run until the first decision at or after that point (default step `untap`), or the game ends. |
| `run_through turn 1 end` | Run until that step has been played: stop at the pass that would end it (the stack empty, nothing scripted left there), or at the first decision after it if the step gives no priority. |
| `run_to end` | Run until the game is over. |

After a game is restarted (CR 727, Karn Liberated), its points are
written with `game N` before the statement, the first game being game 1:
`game 2 turn 1 A: attack "Hill Giant"`, `game 2 run_to turn 1 upkeep`,
`game 2 run_through turn 1 end`. A later game's points come after every
point of an earlier one; `assert turn 1` reads the current game's turn.

Statements execute in file order; actions are registered up front, so an
action placed after a `run_to` that has already passed its point is an
error.

## Assertions

```
assert life B 17
assert battlefield A contains "Grizzly Bears"      # at least one
assert battlefield A contains 2 "Grizzly Bears"    # exactly two
assert graveyard B lacks "Hill Giant"
assert hand A count 7
assert power "Grizzly Bears" 5          assert toughness B "Hill Giant" 3
assert damage "Hill Giant" 2
assert tapped "Mountain"                assert untapped "Serra Angel"
assert tapped any "Mountain"            # some Mountain is tapped (of several)
assert tapped all "Mountain"            # every Mountain is
assert pt "Grizzly Bears" 2 2           assert pt any A "Grizzly Bears" 3 3     assert pt all "Grizzly Bears" 2 2
assert tapped_count "Mountain" 2        assert untapped_count "Mountain" 1
assert winner A      assert draw      assert game_over      assert not game_over
assert turn 3        assert step precombat_main        assert stack count 0
assert stack top "Blood Artist"         # a spell by name, or an ability by its source's name
assert has "Grizzly Bears" flying       assert has not "Serra Angel" vigilance
assert is "Humility" creature           assert is not "Urborg, Tomb of Yawgmoth" swamp
assert is "Dryad Arbor" green           # types, supertypes, land/creature subtypes, colors
assert is "Mishra's Factory" "Assembly-Worker"   # quote a subtype with punctuation
assert counters "Grizzly Bears" +1/+1 3     assert counters "Jace Beleren" loyalty 5
assert attached "Holy Strength" to "Grizzly Bears"
assert no_abilities "Serra Angel"           # no keyword or other ability it has or was given (a basic land type's mana ability isn't looked at). What an effect says about it ("its activated abilities can't be activated", CR 113.12) is none; an artifact whose activated abilities Karn, the Great Creator or Stony Silence shuts off still has them, and fails: use `cannot_activate`
assert has newest A "Grizzly Bears" haste   # the most recent of several
assert known A "Island"     assert unknown B "Island"   # a card in a library or hand revealed to / looked at by that player, a face-down permanent by its card name, a card exiled face up, or a card exiled face down that the player may look at (CR 406.3)
assert face_down "Shock"     assert face_up "Shock"   # a card of that name in exile is exiled face down (CR 406.3) / face up
```

Zones: `battlefield` (by controller), `hand`, `graveyard`, `library`,
`exile` (by owner). Tokens are named after their definition ("Soldier",
"Goblin") and assert like any permanent; qualify with `A`/`B` when both
players have some.

## Example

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

Run the corpus with `cargo test -p antikythera-scenario` or
`target/debug/aky scenario [paths] [--verbose] [--jobs N]`.

Both run several scenario files at once: `--jobs N`, else the `AKY_JOBS`
environment variable, else one per core up to 8. The reports are printed
in the files' order whatever the number, so two runs can be compared
line by line; `--jobs 1` runs everything on one thread. An engine panic
fails the file it happened in (`ERROR ...: engine panic: ...`) and the
rest still run.

## Designations

Setup: `speed A: 3` gives a starting speed (CR 702.179). Assertions:
`assert monarch A` (or `none`), `assert initiative B`, `assert daynight
day` (`night`, `neither`), `assert speed A 2`, `assert tempted A 1` (times
the Ring has tempted A), `assert ring_bearer A "Grizzly Bears"` (or
`none`), `assert blessing A yes` (or `no`), `assert story A yes` (an enduring
story, CR 702.195), `assert dungeon A "Lost Mine
of Phandelver" "Goblin Lair"` (or `none`), `assert completed A 1`. A
dungeon, an arrow out of a room, and the choice between "lose life" and
"unless they ..." are `choose "2"` (1-based) choices; the Ring-bearer is
`choose "Grizzly Bears"`.
