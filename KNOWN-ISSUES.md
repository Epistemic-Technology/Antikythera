# Known issues

Defects: things that exist and do the wrong thing, in the engine, the card
language, a card, a tool or the scenario runner. They are ordered by how much
each matters to someone playing a game. One entry per issue: the fault, when
it happens, the cards, and the rule or code it concerns.

- What goes elsewhere: a card with no file, or a feature or wording that
  can't be written yet, goes in the
  [coverage backlog](docs/coverage-backlog.md). A form that passes the gate
  with the wrong meaning goes here, in section 6, even if no card uses it.
  What the scenario runner and tools can't do, and what is slow, go in
  section 7.
- Fixing an issue: delete its entry in the same commit, and un-skip or add
  its scenario.
- Finding one: add an entry in the same commit as whatever exposed it, in
  the section its effect on play puts it in and under its rules area. Say
  what happens and what should; leave out how or when it was found.
- An entry's bold title is its identifier. Skipped scenarios and
  `scenarios/xmage/VERDICTS.tsv` cite it word for word, and
  `crates/antikythera-scenario/tests/skips.rs` checks the skips. Change a
  cited title only together with what cites it.
- A related entry in the backlog is linked as "Backlog:", with its title and
  section.
- Lessons about running coverage waves are in
  `scripts/coverage/process-notes.md`.

| Section | Entries |
|---|---|
| 1. Wrong in ordinary play | 0 |
| 2. Wrong in a specific interaction | 111 |
| 3. The engine chooses for the player | 17 |
| 4. Multiplayer only | 17 |
| 5. Unconfirmed | 3 |
| 6. Card-language traps | 155 |
| 6. Card-language traps | 158 |
| 6. Card-language traps | 161 |
| 7. Tools and performance | 63 |

## 1. Wrong in ordinary play

A crash or hang a game can reach, or a commonly played card giving a wrong
result with no unusual setup. Fix these first.

None open. Modern archetypes are tested by `scenarios/modern/`; faults they
find go here until fixed.

## 2. Wrong in a specific interaction

The rules are broken, but it takes a particular pairing of cards, an unusual
line of play, or a rarely played card. Within each area the entries that
touch the most played cards come first.

### Casting and costs

- **Herigast's granted emerge isn't offered for a card with an alternative
  cost of its own.** "Each creature spell you cast has emerge. The emerge
  cost is equal to its mana cost." gives the spell a second emerge cost
  (ruling: either may be paid), but a granted alternative cost is offered
  only to a card without one (`granted_alt_castable`): Elder Deep-Fiend
  under Herigast can't be cast for {8} less a sacrificed creature's mana
  value, only for its own {5}{U}{U} emerge cost. Shares its cause with Force
  of Will under Leyline of Mutation: an own and a granted alternative cost
  both offer `Choice::CastAlt(ability)`, so the two can't be told apart; a
  fix needs a distinct choice (or a follow-up "which alternative cost"
  question, first option the card's own).
- **A play permission over exiled cards with a spell filter judges the whole
  card.** `PlayExiled` and linked-exile permissions ("cast <filter> spells
  from among cards exiled with this") read the card's printed
  characteristics, not those of the face being cast (CR 715.3a-b). The
  "from among them" impulse permission is right.
- **A spell or ability is offered when no choice of X and targets can finish
  it.** The offer asks whether each target has a candidate and whether the
  least cost can be paid; it doesn't search the combinations. The action is
  begun and reversed (CR 733.1) when a choice can't be made, so nothing
  illegal happens, but it shouldn't have been offered (CR 601.2c). Found by
  the legality check (`aky scenario --legality`), which reports each:
  targets that limit each other (Bioshift, Incriminate, Cannibalize, Run
  Away Together, Rivals' Duel, True Polymorph, Betrayal at the Vault,
  Dissension in the Ranks); a target or cost tied to X (Spell Blast,
  Disembowel, Stolen by the Fae, Lazav, the Multifarious, Likeness Looter,
  Geth, Hearth Kami, Aryel, Knollspine Invocation, Fabrication Foundry,
  Ruthless Technomancer, Chthonian Nightmare, March of Otherworldly Light);
  a target the spell's colour can't have (Doom Blade under Autumn's Veil or
  Display of Dominance, Murder at Karplusan Strider); and a required player
  target under Leyline of Sanctity (Searing Blaze).
- **"Distribute ... among up to N targets" can't be activated with no
  target.** Ajani, Sleeper Agent's −3 and Vivien, Arkbow Ranger's +1 are
  offered with no creature to target, and the activation is reversed when
  the counters can't be divided. With "up to", no targets is a legal choice
  (CR 115.1b, 601.2d): the ability should go on the stack and its cost be
  paid. Found by the legality check; scenarios/m5/compleated.scn has the
  board.
- **A static free cast is offered from the hand only, and not for split,
  Adventure or modal double-faced halves.** Omniscience, Dracogenesis,
  Weftwalking.
- **A resolving effect that casts a card free never offers its prototype.**
  Cascade or "you may cast it without paying its mana cost" into Blitz
  Automaton gives the 6/4 only, and judges its mana value as 7; the prototyped
  spell should be offered too, judged by its own characteristics (CR 718.3,
  702.160). A static permission does (`free_cast_options`). A fix adds
  `prototype_face` to the faces `cast_free` tries (`effect_cast_faces`); the
  two options would show the same name.
- **A card with its own alternative cost is not offered a permanent's granted
  one.** Force of Will under Leyline of Mutation is offered only its own
  alternative cost. Same cause as Herigast's granted emerge above
  (`granted_alt_castable` refuses `def.alt_cost.is_some()`).
- **"A cost that contains {C}" or "{X}" is judged on the printed cost.** It
  should be judged on the cost as paid.
- **Two permissions for the top card of the library: only one is used.** With
  Vivien, Monsters' Advocate and Bolas's Citadel, the top creature card is
  cast for mana only; the player isn't offered the life payment (CR 601.2b). A
  top card castable for life or for mana is always cast for mana.
  `MultipleAsThoughEffectsTest`.
- **A graveyard cast permission with a spell filter judges a modal
  double-faced card by its front face.** Danitha, New Benalia's Light ("you
  may cast an Aura or Equipment spell from your graveyard") with Halvar, God
  of Battle in the graveyard: its back face Sword of the Realms, an
  Equipment, isn't offered. Only the face being cast is judged (CR 712.11c),
  as a permission for exiled cards does (`PlayableExile::faces`).
  `CastFromGraveyardOnceTest`.
- **Bruenor Battlehammer's free equip waives only the mana.** "Pay {0} rather
  than pay the equip cost" leaves Demonmail Hauberk's sacrifice to be paid (CR
  118.9). `BruenorBattlehammerTest`. `FirstEquipFree` only zeroes the mana
  part of the equip cost; the other cost parts are still built and paid.
- **A cast limit judging the spell about to be cast ignores a Leyline's
  types.** `spell_cant_be_cast`, `printed_matches` read the printed card.
  Reachable with Leyline of Transformation and "can't cast more than one
  <type> spell each turn". Both now take the mana value (with X) as an
  argument; the types still come from the printed `def`, not the object.
- **Undead Sprinter gets its counter from any flashback cast from the
  graveyard.** "If you do, this creature enters with a +1/+1 counter" is
  judged as "cast from the graveyard with flashback" (`CastInfo::flashback`
  and `cast_from() == Graveyard`), so a granted flashback, or another
  permission that casts it with flashback from the graveyard, gives the
  counter too.
- **Squee, Dubious Monarch's graveyard cast counts as an escape.** Effects
  that look for an escaped spell or permanent see Squee cast from the
  graveyard.
- **A rewound cast from outside the game or the graveyard goes to the hand
  with its use spent.** A spell cast from outside the game (The Holodeck) or
  under a graveyard permission and rewound for want of a legal target goes to
  the hand, and its once-a-turn use stays spent. It should return to where it
  was with the use restored.
- **A one-shot cast permission is removed as the cast begins, before
  payment.** Tarrian's Journal // The Tomb of Aclazotz: the permission is used
  up when the cast starts rather than when it is completed.
- **A linked permission's riders attach to the linked card, not the
  permission.** The finality rider (Intrepid Paleontologist) and "mana of any
  type can be spent" apply to any cast of the card from exile while its
  permanent is under the caster's control, not only a cast using that
  permission.
- **An effect's graveyard-cast rider is combined with any other permission's
  for that card.** Bilbo, Thief in the Night; Flotsam // Jetsam: the most
  generous rider wins rather than the rider of the permission actually used.
- **A creature that "can't be sacrificed" can't be returned for a return
  cost.** Beam me up picks its creature with the sacrifice machinery; the same
  holds for every `ChosenCost::Return` cost (web-slinging, sneak).
  `sacrifice_candidates` has no `ChosenCost` argument to skip the "can't be
  sacrificed" check for a return; about 30 callers.
- **Web-slinging isn't offered with an untapped creature whose mana ability
  makes several mana.** Birds of Paradise can be tapped for the cost and then
  returned; Bloom Tender has to be tapped for mana before the spell is cast.
  `web_slinging_returns` looks only at plain sources (`mana_sources`).
- **A target-keyed cost increase is counted in the offer only when every
  target is taxed.** Sphinx of New Prahv's increase is counted in the priority
  offer only when every legal target of a required target spec is taxed; a
  spell whose targets are all taxed another way (an up-to spec) may be
  offered, find no payable target, and be undone.
- **An optional waterbend cost is offered without counting restricted mana.**
  The offer checks mana sources and tappers only; it should count restricted
  mana as kicker's check does.
- **"Scotty can't be beamed up" excludes every permanent that grants beam me
  up.** It should exclude only the one that gave the spell its way of being
  cast.
- **Fires of Invention's free casts are offered only from the hand.** "You
  may cast spells with mana value less than or equal to the number of lands
  you control without paying their mana costs" names no zone, so a card
  another effect lets you cast from exile or a graveyard (without an
  alternative cost of its own) could also be cast free; the engine offers
  the free cast only for cards in the hand.
- **A "choose three, you may choose the same mode more than once" spell
  isn't offered when one of its modes has no target.** Wretched Confluence
  with no creature on the battlefield and no creature card in the graveyard
  can't be cast, though its first mode three times needs only players (CR
  700.2d). `scenarios/m5/legacy-faults-open.scn`.

### Mana and payment

- **Damping Sphere doesn't see a mana multiplier's extra mana.** Its
  replacement is applied to what a land's own ability makes, before any
  multiplier: a Forest under Nyxbloom Ancient and Damping Sphere makes
  {G}{G}{G}, though the tripled event is a tap for three mana and should
  make {C} (CR 616.1e).
- **A mana multiplier is foreseen by payment only when each mana the permanent
  makes is of one known kind.** `Replaces::TappedForMana` (Nyxbloom Ancient,
  Mana Reflection, Virtue of Strength). A dual land is tapped as one mana and
  the extra goes into the pool afterwards, so a spell that needs the extra
  can't be cast with it; an activated mana ability making one of several
  kinds, tapped while paying, gets no extra; restricted mana from a `mana ...
  only to` ability is not multiplied.
- **Rider mana can't pay a cost an effect asks for.** Mana with "When you
  spend this mana to cast ..." is not usable for ward, "unless its controller
  pays" or cumulative upkeep.
- **"Spend mana as though it were mana of any type" leaves Phyrexian symbols
  as they are, and misses costs added during the cast.** It does not reach a
  kicker or buyback cost added during the cast.
- **Chromatic Orrery covers spells and activated abilities only.** Not ward,
  echo or "unless its controller pays".
- **Mana kept "until end of turn" and firebending's mana assume the player's
  other mana is spent first.** `PlayerState::turn_mana`, `combat_mana`:
  spending the kept mana in an earlier step leaves other mana in the pool to
  be kept instead.
- **The first of several casts from one effect can strand the next by its land
  choice.** "You may cast that card" / "You may cast any number of the copies"
  queue in `ExileCasts::pending` and are cast one after another, each offered
  because it was payable alone. Divination paid with a Mountain leaves
  Lightning Bolt unpayable though both fit the lands (the casts pop
  last-offered first and the mana solver doesn't look ahead). A cast the mana
  left can't pay is skipped (CR 707.12).
- **Payment foresees `add produced` mana only when each mana the permanent
  makes is of one known kind.** A spell that needs "one mana of any type that
  land produced" from a permanent whose ability lets each mana be one of
  several kinds ("Add two mana in any combination of colors"), or one under a
  multiplier too, isn't seen as payable with it. Rakdos Carnarium's {B}{R} is
  foreseen.
- **Snow mana floating before the cast doesn't count as {S} spent.** The pool
  doesn't remember a mana's source, so "{S} spent" riders (Tundra Fumarole)
  miss snow mana already in the pool, as the `{S}` cost payment does.
- **Mana floated before an activation loses its Treasure and source marks.**
  It counts as spent on the activation but not as Treasure mana or by source
  (`ActivationSpent`).
- **Spent-on riders that trigger go on the stack above the spell.** Hall of
  the Bandit Lord's and Guildmages' Forum's riders are put on the stack above
  the spell the mana was spent on.
- **Spells that say "spend only mana produced by ..." can't use mana already
  in the pool or two mana from one source.** Imperiosaur, Myr Superion and
  Security Rhox refuse pool mana even when it came from a matching source, and
  can't use mana abilities that payment can't plan: Myr Superion can't be cast
  with Palladium Myr's {C}{C} (CR 106.6). `SpendOnlyManaProducedByTest`.
- **Kruphix's "becomes colorless instead" mishandles some mana.** Kruphix, God
  of Horizons ignores firebending's combat mana and drops other players'
  restricted mana, as Ozai's red form does.
- **An equipped creature that is not an artifact can pay Lotus Ring's granted
  "Sacrifice this artifact" cost.** The granted ability is written `sacrifice
  this`, so Grizzly Bears wearing the Ring sacrifices itself for three mana;
  by Oracle the cost cannot be paid unless the creature is an artifact.
  `cards/l/lotus-ring.card`. Needs a typed "sacrifice this artifact" cost in
  the DSL and core; no current cost form checks the source's type.

- **K'rrik's life can't pay a cost paid as a spell or ability resolves.**
  "For each {B} in a cost, you may pay 2 life rather than pay that mana"
  (K'rrik, Son of Yawgmoth) is applied to spells and activations
  (`activation_pay_life`), not to a cost paid on resolution: extort's {W/B}
  is paid with mana or not at all, though its ruling covers any cost. A fix
  asks about the symbols where a resolving effect pays mana.
  `PhyrexianManaTest.testKrrikTriggeredAbility`.
- **Soul Barrier's damage is always dealt; nobody is asked to pay.** In `this
  deals 2 damage to that player unless they pay {2}`, "they" is taken as the
  clause's subject, the enchantment (CR 118.12a). `unless that player pays
  {2}` plays right but prints other words, so it doesn't pass the gate.

### Targets

- **The Flagbearer rule is approximated.** It forces only the last eligible
  target, a group of "any number of" targets counts as one, and a forced "up
  to one" target can't be declined.
- **A card being offered for casting is judged as an ability's source by
  protection from spells and by hexproof from abilities.** Target legality
  tells a spell from an ability by whether its source is on the stack
  (`legal_target` in state.rs, for `Untargetable` and `protected_from`), and
  as casts are listed the card is still in its owner's hand. Murder is
  offered with only Emrakul, the World Anew (protection from spells) to
  target, and the cast is reversed when the target is chosen (CR 702.16b,
  601.2c); it is not offered with only Volatile Stormdrake ("hexproof from
  activated and triggered abilities") to target, which it may target (CR
  702.11d). A fix tells the listing of a cast from that of an activation.
- **`change target of <spell> to <recipient>` takes the recipient's first
  object and no player.** Captured by the Consulate's redirection can't pick
  among several objects and never retargets to a player.

- **"Another target card" in a graveyard leaves out the source's own card
  when it died with the creature that triggered it.** Jackdaw Savior and
  an Air Elemental die together: the trigger for the Air Elemental can't
  target the Jackdaw Savior card, though that card is a new object with no
  relation to the ability's source (CR 400.7; only the trigger for Jackdaw
  Savior's own death finds it, CR 400.7e).
  `JackdawSaviorTest.test_Simultaneous`.

### Triggered abilities

- **"Whenever you activate this creature's outlast ability" knows the
  ability by its text.** `ActivationKind::OutlastThis` matches an ability of
  the source whose text starts "Outlast ", so an outlast ability granted to
  Herald of Anafenza without that text wouldn't trigger it.
- **Ward abilities are recognized by shape, so a non-ward trigger worded like
  ward is treated as ward.** `triggers.rs` `is_ward`: under Nowhere to Run,
  Frost Titan's "counter it unless that player pays {2}" stops triggering,
  and a Lightning Bolt at it resolves. `scenarios/unconfirmed/triggers-open.scn`.
  A fix needs a ward marker on the compiled trigger (a `TriggerSpec`
  variant or a field).
- **A leaves-the-battlefield trigger granted by a permanent that leaves at the
  same time is missed.** The pre-check looks at the departing object's own
  grants, not at grants that left with it: Vampiric Sliver dying together with
  a creature another Sliver damaged gives no counter. Two Expedition Diviners
  dying together work. `scenarios/unconfirmed/triggers-open.scn`.
- **Which instructions are one event is judged by their kind, not by the
  card's wording.** Two instructions in a row that both create tokens, both
  exile or both return cards to hand are one event for "one or more" triggers,
  as a card's "and" makes them (Bestial Menace, Silence the Believers); so are
  two that a card separates with "then" or a full stop, which should be two
  events. Other kinds joined with "and" are still one event each. Life lost at
  once is one loss for "whenever you lose life".
- **`CountersSpell` takes the top of the stack as the counterer.** A "whenever
  a spell or ability counters a spell" trigger names whatever is on top of the
  stack, which need not be the object that countered. Baral, Chief of
  Compliance and Lullmage Mentor carry this trigger.
- **"Whenever you activate an ability of a creature" misses automatic mana
  payment.** The engine taps a creature's mana ability to pay a cost without
  activating it as an ability, so the trigger doesn't fire (CR 605.3a says it
  should). Elrond, Moon-Reader. `ElrondMoonReaderTest`.
- **"With the greatest power among creatures that player controls" ignores
  creatures dying in the same event.** Kraven the Hunter compares the dying
  creature's last known power only with the creatures its controller still
  controls; creatures leaving in the same event (a wrath) aren't compared, so
  each may count as the greatest (its ruling looks at the board immediately
  before). `lki_status_ok` would need the event's batch of leaving objects.
- **"Deals 4 or more damage" is judged per recipient.** Spinneret and
  Spiderling: combat damage split among several recipients doesn't add up. The
  fix is a batched damage trigger summing one combat damage event across
  recipients.
- **"Whenever you cast a spell using mana produced by this" sees only the
  permanents payment tapped for the spell.** `SpellFrom::ManaFromThis`
  (Tecutlan, Barracks of the Thousand): mana made with it earlier (by hand, or
  kept in the pool) and then spent doesn't count. `BarracksOfTheThousandTest`.
- **Molten Firebird sets "you skip your next draw step" at the end step, not
  as the dies trigger resolves.** The only form that gates Match puts the skip
  inside the delayed return (`delayed this: return this to battlefield at
  beginning of the next end step and you skip next draw step`), and the card
  is written that way, so the skip is created when the delayed trigger
  resolves.
- **"If this ability has been activated four or more times this turn" counts
  every counted ability of the source.** It should count only that ability's
  activations. `activated_once` keeps (ObjId, AbilityId) pairs, but the
  condition's context has no ability id to filter by.

### Replacement and prevention

- **The order of a permanent's own "As this enters, choose ..." and another
  replacement is never offered.** CR 616.1: the entering permanent's
  controller chooses. A chosen creature type or color the permanent's own
  static reads is applied first (`GameState::choose_entering_early`), so
  Roaming Throne choosing Bear gets Metallic Mimic's counter, with no option
  to apply the Mimic first; a chosen land type (Multiversal Passage) is
  applied last, as the permanent enters, so another replacement reading it
  as it enters (none known) sees none. Offering the order needs the choice
  modelled as a replacement candidate (`propose_with`).
- **The order of a doubling and a "plus one" counter replacement is fixed
  when other entering counters join them.** On one event, or a permanent's
  own entering counters, the player orders Doubling Season and Hardened
  Scales (`apply`; Walking Ballista for X=1 gets 4 or 3). With a third
  replacement adding counters of the same kind as it enters (Grumgully,
  the Generous), Walking Ballista for X=1 gets 5 whichever order is
  scripted, where Grumgully, then Hardened Scales, then Doubling Season
  gives 6 (CR 616.1): only two `Replaced` events are logged, so
  Grumgully's counter seems to be added outside the order chosen, and the
  parts (`Enter::counters`, `more`, `own_kind_plus`,
  `own_kind_doubled`) are doubled or increased separately. Player
  counters (Innkeeper's Talent on poison) are scaled in a fixed order
  (`player_counters`).
- **Choosing the order of two "enters" replacements of one permanent panics.**
  "choice Replacement ... does not fit flow Priority" as the permanent spell
  resolves. "Enters with counters" replacements commute and skip the choice;
  "as this enters, <effects>" asks as the permanent enters and does not
  commute with a second enters replacement of the same permanent, so the pair
  would hit the panic. No such pair is known in the corpus.
- **Vraska, the Silencer's returned card enters as a creature.** It becomes a
  Treasure after it has entered, so "whenever another creature enters"
  triggers. `VraskaTheSilencerTest`. Same cause as Assimilate below: the
  `Animate` (or `Assimilated`) after the `ReturnToBattlefield` is a
  separate effect, applied once the card is on the battlefield and its
  enters event has been seen. A fix needs the return to know the
  characteristics it enters with: the compiler folding the following
  "it's a ..." into the return, and
  `move_object_now` putting the effect on the new object before the
  enters event, as `copy_eot_pending` does for Cursed Mirror.
- **Back for Seconds's bargained card passes through the hand.** "put one of
  those cards ... onto the battlefield instead of putting it into your hand"
  is applied after the return (`ChooseAct::ThisWayHandToBattlefield`), not as
  a replacement, so an ability that triggers on a card put into a hand sees
  the card (no such card is in Standard with it now).
- **Wilt-Leaf Liege misses a discard an opponent causes outside a
  resolution.** "If a spell or ability an opponent controls causes you to
  discard this card" is judged by the top of the stack while a resolution is
  running (`this_way` is `Some`). A discard caused by an opponent's static
  ability or cost outside a resolution would not count; no Standard card makes
  you discard that way.
### Continuous effects and characteristics

- **A split card's halves aren't compared as names by "same name" effects.**
  Names are compared by definition, so a half on the stack ("Ready") doesn't
  match the whole card in another zone ("Ready // Willing"), which has both
  names (CR 709.4a). Test of Talents leaves the other copies, and Mindreaver
  can't target the spell. Nor does naming one half ("Driven") for Cabal
  Therapy match the card in a hand (CR 201.4b). `SearchNameExileTests`,
  `RoomCardTest`, `DiscardTest`.
- **The Necrobloom's dredge grant survives losing its abilities.** "Land
  cards in your graveyard have dredge 2." is `CardDef::land_dredge`, read
  from each of the player's permanents' definitions as a draw is replaced
  (`GameState::dredge`), not a static ability the layers apply: under
  Humility or Dress Down the land cards still have dredge 2 (CR 613.1f
  should remove it).
- **"Until end of combat" made outside combat lasts to the end of the turn's
  next combat.**
- **A card off the battlefield gets its characteristic-defining power and
  toughness as if entering.** `layers::off_battlefield_pt` runs a layer
  pass to layer 7a with the card judged as it would enter (CR 604.3 has the
  ability work in every zone, and only it), so a battlefield effect that
  would apply to the card on the battlefield applies to it first: under
  Humility a Tarmogoyf in a graveyard or library has lost the ability and
  has its printed power. Inside a layer pass such a card has its printed
  values, so Sutured Ghoul counts Tymaret, Chosen from Death's toughness as 0
  instead of its owner's devotion to black (its ruling has the ability apply).
- **Vanish into Memory on a melded permanent discards for one card's
  toughness.** Both cards return (CR 712.21c), and "its toughness" then names
  two creatures; the rules don't say which. The engine uses one card's (3,
  Gisela, for Brisela); XMage's `MeldTest.testMeld3` discards at least 7. Not
  settled which is right: a sum or a choice are the other readings.
- **Teferi, Mage of Zhalfir's flash grant follows the controller, not the
  owner.** "Creature cards you own ... have flash" is the cost changer's spell
  grant: it covers spells its controller casts and owns, not a card its owner
  casts while another player controls Teferi.
- **The Masamune's granted ability survives the creature losing all
  abilities.** It is modelled as the Equipment's own `TriggerAgain` on the
  equipped creature (as Wizard's Staff is), so a creature that loses all
  abilities still has its death triggers doubled while equipped.
- **Assimilate makes the card a Borg artifact creature only once it is on the
  battlefield.** "Enters" abilities see the plain card (Borg Cube, Death Is
  Irrelevant). It also acts on one card at a time. Same cause and fix as
  Vraska, the Silencer's Treasure above.
- **"Card types among spells you've cast this turn" reads the cast cards'
  printed types.** April O'Neil, Hacktivist: it should read the spells as they
  were on the stack. Only an effect changing a spell's types would differ.
- **"Counts as a card named X" applies to any source of that name, not only
  spells.** Pardic Firecat.
- **A split card's combined mana cost isn't equal to the same cost printed
  whole.** "Different mana costs" compares symbols as they are listed, so
  Turn // Burn ({2}{U} and {1}{R}) and Prophetic Bolt ({3}{U}{R}) count as two
  (CR 709.4b makes them the same). Embodiment of Agonies.
  `EmbodimentOfAgoniesTest`.
- **A blocking rule written `static <group>: has ability { can't block ... }`
  stops applying to a creature that loses all abilities.** "Cowards can't
  block Warriors" is a rule the source makes, not an ability of each Coward
  (CR 509.1b, 613.1f). Boldwyr Intimidator, Kargan Intimidator, Canopy Cover.
  About 40 files have the form with `can't block` or `can't be blocked`; it is
  right only where the Oracle text does grant an ability, and they aren't
  checked.

### Copying

- **A copy of a face-down creature counts as face down.** Face-down status is
  modelled as the definition, which a Clone copies (CR 707.2: status isn't
  copied). `CloneTest`.
- **A copy effect with a duration replaces the definition.** Mirrorweave,
  Mirage Mirror, Shapesharer: it is undone by restoring the old values when it
  ends, not applied as a layer-1 effect with a timestamp (CR 613.2a). A second
  copy effect on the same permanent before the first ends keeps the first from
  being undone.
- **A copy of a copy drops the first copy's exceptions.** Irma copying Synth
  Infiltrator (a Craw Wurm "except it's a Synth artifact") is not a Synth or
  an artifact (CR 707.9b). `IrmaPartTimeMutantTest`.
- **A copy of a token sized by `created pt` is 0/0.** The token (Ritual of the
  Returned, Gemini Engine) has no copiable power and toughness. The fix
  needs copiable power and toughness on the object apart from the one
  `GameObject::sized` X/X value.
- **"As this creature enters, it becomes your choice of ..." isn't a copiable
  value.** Primal Plasma, Corrupted Shapeshifter, Primal Clay, Aquamorph
  Entity: a copy doesn't get the chosen values (CR 707.2 says it should), and
  a copy entering doesn't get to choose. `IdentityThiefTest`.
- **"For each of them" skips a batch member that has left the battlefield by
  resolution.** `Recipient::Batch` should copy it as it last existed (CR
  707.2, 111.4). The batch is found by entry timestamps from the triggering
  object on, at most `trigger_amount` of the filter's permanents. Kambal,
  Profiteering Mayor.
- **A prepared permanent's copy of its spell isn't an object.** The engine
  keeps a `prepared` mark and the spell it was prepared with, and makes the
  copy as it is cast, where CR 722.3c keeps a copy in exile while the
  permanent is prepared. Play is the same and scenario assertions show the
  copy in exile; the game state a player is shown doesn't list it there.
- **A copy of a Licid that is an Aura is an Aura.** The Licid's effect changes
  which definition the permanent has, and a copy effect copies that. By CR
  707.2 the effect isn't copiable: the copy should be the creature. Cards: every
  Licid (Calming Licid).

### Zones and hidden information

- **Dreams of Steel and Oil exiles the hand's card before the graveyard's is
  chosen.** Both cards should be chosen, then exiled together (CR 608.2c);
  the hand's card is already in exile when the graveyard choice is made, so
  an ability that watches for exiled cards sees two events, not one. The
  cards exiled are the same.
- **Mill moves its cards one at a time.** A card whose own replacement
  shuffles it into the library (Nexus of Fate) changes which other cards the
  same mill takes (CR 701.17a: the cards are one event).
- **A search doesn't see flash given to cards in a library.** Teferi, Mage of
  Zhalfir gives creature cards you own flash wherever they are, so Mystical
  Teachings should find one ("a card with flash"); the search reads the
  printed keyword only.
  `AddAbilitiesToNonPermanentsTest.testSearchForCardWithFlashInLibrary`.
- **A filter's mana value sees a face-down exiled card's printed value.** CR
  406.3a says 0. Beseech the Mirror and Discover the Impossible go through the
  same check and need the printed value (CR 406.3b); a fix has to tell those
  casts apart.
- **"The exiled card" matches any card linked to the source.**
  `SameOf::Exiled` (Strata Scythe, Semblance Anvil, Mourner's Shield and
  others) matches any linked card, and a card links its exiles by a text test
  ("as the exiled card", "with the exiled card") rather than by the linked
  ability.
- **"Each player puts any number ... from hand onto the battlefield" enters
  player by player.** Worlds Within Worlds: each player's cards enter as that
  player finishes choosing, in turn order, not all together after the choices
  (CR 101.4; `Effect::EachPutsFromGraveyard` does it right for Exhume). Enters
  triggers see them all either way; an "as enters" choice that reads the
  battlefield or a replacement counting creatures can differ.
- **"From among them" also takes cards the resolution milled.** `CastAmong`
  offers both the exiled and the milled cards when one resolution does both
  (Jace's Mindseeker).
- **Salt Vampire's look at the hand is logged as a reveal.** Every "look at
  target player's hand" is modelled as `reveal_hand`, so the fix is a look
  that only the looking player learns from, for all of them.

### Combat

- **Maximum Carnage's chapter I misses creatures that enter after it
  resolves.** Its ruling: it "affects all creatures until your next turn,
  regardless of whether or not they were on the battlefield at the time the
  ability resolved". Only the creatures there as it resolves are made to
  attack, so a Raging Goblin cast afterwards need not.
  `scenarios/unconfirmed/choices-open.scn`.
- **Ninjutsu and sneak disagree on when the creature is attacking.** A
  ninjutsu creature is marked attacking before its enters event, a sneaking
  one after, so enters triggers that look at attacking creatures see different
  things. The fix: `enter_sneaking` should enter with `attacking_at` set in
  its `Enter`, as `EnterAttacking` does, not call `enter_attacking` after.
  No card is known to show it.
- **Banding gained from an effect can't form a band.** `DefFlags::BANDING` is
  set from printed keywords only, so with no printed banding on the
  battlefield the band step is skipped (CR 702.22c). For the same reason the
  attacking player, not the defending one, divides the damage when a blocker
  has gained banding (`damage_assigner`; CR 702.22j). Helm of Chatzuk, Icatian
  Infantry; Baton of Morale, Formation and Fortified Area grant it the same
  way, as do Soraya the Falconer, Dire Wolves, Beast Walkers and Cooperation.
  `scenarios/m5/legacy-faults-open.scn`.
- **A card revealed from a hand and put into the library isn't known.**
  `GameObject::revealed` isn't kept for the card Vendilion Clique's
  controller chose once its owner puts it on the bottom, though every player
  saw it and knows where it is (CR 701.20a). It affects only what an agent
  may look at. `scenarios/m5/clique-revealed-card.scn`.
- **"Can block an additional creature" doesn't add up.**
  `Combat::block_capacity` reads the keyword once, so two activations of
  Anurid Swarmsnapper still allow only two attackers blocked, not three (CR
  509.1a; the rulings on High Ground and Echo Circlet call it cumulative).
  Luminous Guardian fails too. `scenarios/m5/legacy-faults-open.scn`.

### Card faces, face-down and merged permanents

- **Expose the Culprit's shuffled face-down pile is not hidden.** "in a
  face-down pile, shuffle that pile" doesn't hide the order: an agent can tell
  which cloaked permanent was which card from the order. A fix would
  shuffle `exiled` in `cloak()` with `self.rng`; no scenario can observe the
  order, so one needs a check of the face-down ids' order.
- **A Clone that a mutating spell goes over loses its copy effect.** The
  merged permanent becomes the spell's card with the copy effect gone; CR
  730.2c keeps the copy effect on the merged permanent. Unclear against CR
  730.2a when the spell goes under; a fix needs the copy effect kept as a
  layer-1 effect of the merged permanent, not of the component.
- **Only some effects find every card of a merged permanent that left.** A
  return to the battlefield or hand, a put into a library, and an exile linked
  to its source find every card; any other effect that follows a merged
  permanent after it left does not (CR 730.3).
- **Mutate leaves out face-down and flip components.** A merged permanent with
  a face-down or flip card among its components is not handled.

### Turn structure

- **An optional loop ends the game in a draw instead of stopping after a
  chosen number of repetitions.** The game is drawn once 1,000 spells and
  abilities have resolved in one turn (`MAX_RESOLUTIONS_PER_TURN`), which is
  right for a loop of mandatory actions (CR 104.4b). A loop a player could
  leave should be given a number of repetitions and then stop (CR 732.2a); the
  engine has no shortcuts, so a player who never stops draws too. The baseline
  agents stop themselves first (`ActivationGuard`: any one ability at most 50
  times a turn). Planned for v1 as loop
  shortcuts (docs/v1-requirements.md): the player names a number of
  repetitions up to 1,000 and each opponent may shorten it.

### Players and life

- **Damage in two instructions in a row is one event.** Damage instructions next to each other in a resolution are taken
  as one ("deals 2 damage to any target and 1 damage to another target",
  `apply_effects`), so two sentences that each deal damage ("~ deals 2
  damage to target creature. ~ deals 2 damage to you.") gain life once for
  a lifelink source, and trigger "whenever this deals damage" once; dealt one
  after the other, they are two events (CR 120.3f, 608.2c). No card with a file is known to reach it.

### Keyword mechanics

- **Convoke records leave out some creatures and spells.** "Creatures that
  convoked it" (Venerated Loxodon) leaves out creatures with mana abilities,
  and is recorded only for spells with convoke of their own, not a granted
  one. Every card that reads "convoked it" has convoke itself, so the granted
  half is not reachable; the mana-ability half needs the payment plan to
  tell a creature tapped for convoke from one tapped for its mana.
- **Suspend's triggers watch counter removal narrowly.** The time-counter
  trigger of a suspended card sees removals through `remove_exiled_counters`
  only, and the last-counter trigger is judged when triggers are detected
  rather than as the counter is removed. Backlog: "A trigger on a time counter
  removed in exile" in [Triggered
  abilities](docs/coverage-backlog.md#triggered-abilities).
- **Waterbend from an activated ability is counted before its costs are
  paid.** It is counted as the ability is announced (`activate`, like the
  loyalty and exhaust tallies), not once the cost is paid
  (`finish_activation`, after `Event::Activated`). No scripted line shows a
  difference: a cast is offered only when payable, and a waterbend paid with
  X = 0 is still a waterbend cost paid (CR 701.67c).
- **A granted embalm on a card with X in its mana cost pays X as 0.** No
  card makes X above 0 useful yet; a fix needs an X question when the embalm
  cost is the card's own mana cost and it has X.
- **Cumulative upkeep sacrifices a permanent its controller has lost.** If
  another player gains control of it with the trigger on the stack and the
  cost isn't paid, `cumulative_upkeep_effect` sacrifices it all the same; the
  trigger's controller can't sacrifice what they don't control (CR 701.21a).
  Illusions of Grandeur exchanged with Puca's Mischief.
  `CumulativeUpkeepTest`.
- **Only one instance of replicate can be paid.** The spell's own replicate
  cost, or one granted, is asked for once; each instance should be paid and
  should trigger separately (CR 702.56b). Two Hatchery Slivers.
  `ReplicateTest`.
- **Soulbond's pair survives one player taking both creatures.** `unpair`
  asks only that both have one controller, so after Insurrection the two stay
  paired; another player gaining control of either unpairs them (CR 702.95e).
  Trusted Forcemage. `SoulbondKeywordTest`.

### Choices and prompts

- **`x where <count> N or more` counts again as the condition is checked.**
  The Destruction of Praxis: the count is taken a second time for the
  condition instead of once. Neither it nor Thassa's Oracle can make the two
  counts differ, so no scenario observes it.
- **"The rest" and "not chosen this way" read the resolution's last choice
  only** (`Recipient::Rest`, `StatusQuals::unchosen`, from `this_way`). One
  choice gathers every player's picks (`ChooseFor`, `PlayerChooses`), so no
  card reaches it: each card using them (Cataclysmic Gearhulk, Ajani, Nacatl
  Avenger -4, Liliana, Dreadhorde General -9, Tragic Arrogance, Razia's
  Purification, Single Combat, Consuming Tide, The Eternal Wanderer,
  Duneblast, Mount Doom, Archfiend of Depravity) makes one choice and reads
  it next. A card choosing twice before "the rest" would read the second.
  `scenarios/m5/player-choices.scn`.
- **A state trigger is judged only as a player would get priority.** A state
  true for a moment inside one resolution is missed (CR 603.8): with
  Porphyry Nodes and a single creature, Momentary Blink exiling and returning
  it should trigger "When there are no creatures on the battlefield" (its
  ruling), and doesn't.

## 3. The engine chooses for the player

The result is legal. A choice or an order the rules give a player is made by
the engine, or a legal play is available only by activating something by
hand first.

### Casting and costs

- **A card with its own escape is offered only that escape beside Underworld
  Breach.** Kroxa or Uro under Breach can't use Breach's usually cheaper
  escape (`cast_way_of`, `alt_base_cost` take `def.escape` first); the
  player chooses which applies. A fix offers the granted one as its own
  choice (as `Choice::CastPermitted` is beside a card's own way) and marks
  the spell, since `AltCast::Escape` alone is read as the card's own
  escape by `cast_way_of`, `alt_base_cost` (ways.rs) and the exile of
  other cards as it is paid (casting.rs, "Escape a grant gives").
- **Of several ways or permissions to cast one card from a graveyard, the
  engine picks one.** Of several granted graveyard ways one is offered
  (flashback, then jump-start, retrace, mayhem). A permission to cast from
  the graveyard (Lurrus of the Dream-Den) is offered beside a card's own way
  as its own choice (`Choice::CastPermitted`), and so is a flashback given to
  a card with flashback of its own (`Choice::CastFlashback`); split cards with an aftermath
  half aren't offered through one. Among permissions
  (`GrantedWay::Cast`, `Effect::GraveCastTurn`) the one with the fewest riders
  is used (no added cost first, then no finality counter), and a
  once-each-turn permission (`GraveRider::once`) ranks after a second source's
  unlimited one. A card's own sneak cost is likewise used ahead of a granted
  one. CR 601.3 lets the player choose.
- **The cheapest of several granted flashback costs is used.** The player
  should choose which flashback cost to pay.
- **Of several permanents granting an alternative cost, the first is used.**
  Leyline of Mutation with Conspiracy Unraveler: the player should choose
  which to use. `granted_alt` returns the first that applies and the
  choice isn't kept on the spell (`granted_alt_rest`, `granted_emerge`
  look it up again), so a fix offers one `Choice::CastAlt` per grant and
  records the grant used on the spell.
- **Teamwork's creatures are chosen for the player.** A spell cast using
  teamwork taps the least powerful untapped creature that is enough alone,
  else the most powerful first, creatures that make mana last
  (`teamwork_tappers` in state.rs); the player chooses which creatures to
  tap as the cost is paid (CR 601.2b, 601.2h). Go Nuts! with Agent Maria
  Hill, Silvercoat Lion and Grizzly Bears: she is tapped (and her "tapped
  for teamwork" ability triggers) where the two others would do.
- **Which creatures convoke taps is chosen for the player.** Payment taps
  creatures for a spell with convoke as it plans the mana; the player isn't
  asked which creatures to tap, or whether to tap any (CR 702.51a, 601.2h).
  With Hoarding Broodlord giving two spells convoke, the first is paid with
  the creature the player meant to keep for the second.
- **"Pay {0} for the first equip each turn" is always taken.** Kíli: the
  player may choose to pay the normal cost. `static_activation_cost` zeroes
  the cost before the activation is offered, so a fix offers both
  activations (or asks as the cost is paid); paying the full cost matters
  only for "if you paid" checks, so the entry is minor.

### Mana and payment

- **"Remove counters from among creatures you control" picks the creatures.**
  Novijen Sages takes its two +1/+1 counters from the creature with the most
  (`counters_among` in state.rs); the player chooses (CR 602.2b). Nine
  cards have such a cost. A fix asks as the cost is paid, as "remove a +1/+1
  counter from a creature you control" does (`choose_cost_picks`).
- **Which lands pay a cost is chosen for the player.** A plain mana ability
  (`{T}: Add {W}`) isn't offered to activate by hand, and payment taps the
  lands it picks: Restoration Angel is cast with a Plains and three Mountains
  where four Plains could pay, and {2}{U} taps three Islands, leaving none
  for a blue spell cast in response. The player chooses which mana abilities
  to activate (CR 601.2g, 605.3a). Nor can a land be tapped for its own
  sake: Pooling Venom's land can't be tapped to make its controller lose
  life. Only an attack or block tax asks which lands.
- **Life for colored mana is paid only when the mana falls short.** With
  Defiler of Vigor and two Forests, Grizzly Bears is cast for {1}{G}; the
  player isn't asked whether to pay 2 life for the {G} (CR 601.2b). A
  Phyrexian symbol is asked about (`PhyrexianLife`), and so is K'rrik's.
- **Waterbend's payment is chosen for the player.** Flexible Waterbender's
  {3} taps three lands though artifacts and creatures could be tapped
  instead (CR 701.67); the player isn't asked which.
- **A payment that activates other mana abilities doesn't seek the mana that
  makes the spell uncounterable.** The caster is asked whether Cavern of
  Souls' restricted mana pays (`Flow::ChoosingUncounterable`), and a plain
  payment then spends it (`prefer_uncounterable`); but a payment that has to
  activate other mana abilities (the ability planner, `ability_plan`)
  doesn't make the swap, so there the spell is uncounterable only if that
  plan happened to tap the Cavern for colored mana.
- **Payment never activates most restricted or rider mana abilities; the
  player must activate them by hand first.** Payment uses only `{T}: add
  {C}{C} only to ...` (Eldrazi Temple: a cost of {T} alone and fixed mana;
  mana it doesn't need stays in the pool). Not used: an `add` with `only to
  ...` or `spent on ...` giving mana of any color, with a cost besides {T} or
  with a count; a mana ability with a rider the planner doesn't know
  (`rest_ok`: Twitching Doll, Pyramid of the Pantheon, Redshift, Rocketeer
  Chief, Temple of Cyclical Time); "Choose a player. That player adds ..."
  (Spectral Searchlight, Valleymaker); "Tap three untapped Elves you control:
  Add {G}{G}{G}" (Heritage Druid) and "Tap an untapped Druid you control: Add
  {G}" (Seton, Krosan Protector); a granted `activated {T}: add {G}{G}`; a
  granted mana ability with a spend restriction (Clement, the Worrywort's
  Frogs). Authors: prefer the `mana {U} or {R} only to ...` line form over
  `activated {T}: add ... only to ...` for plain restricted mana.
- **Payment never activates Doubling Cube or Titans' Nest.** Doubling Cube and
  Titans' Nest's graveyard ability aren't used during payment; a player must
  activate them first.
- **Payment can't foresee a triggered mana ability that adds mana for a
  restricted-mana source.** Roxanne, Starfall Savant's "one mana of any type
  that artifact token produced" is not counted for a permanent whose mana
  ability makes restricted mana (a Powerstone token): a cast that needs the
  extra mana is not offered, though tapping by hand works.
- **A mana ability's Phyrexian symbols are paid without asking.** The player
  should choose mana or life (an activated ability that isn't a mana ability
  asks, `Flow::ChoosingPhyrexian`; `finish_activation` skips mana
  abilities). No card has such a mana ability: none of the Oracle texts in
  `data/scryfall/oracle_cards.jsonl.gz` has a Phyrexian symbol before ":
  Add", so nothing can test or meet this.


### Replacement and prevention

- **A finality counter's exile is not offered as a replacement choice.** It is
  applied when the zone change is performed, so another effect that moves a
  dying permanent elsewhere always wins; CR 616.1 gives the affected player
  the choice. A fix makes it a candidate of `candidates` (replace.rs) for a
  zone change from the battlefield to a graveyard, in place of the
  redirect in `move_object_now`.

### Copying


### Zones and hidden information


### Combat


### Counters and tokens


### Card faces, face-down and merged permanents


### Choices and prompts

## 4. Multiplayer only

Right with two players, wrong with three or more.

### Targets

- **A target "of an opponent's choice" is chosen by the next opponent in
  turn order.** The controller should choose the opponent first (Arena's
  ruling: a different opponent each activation), and that opponent the
  target. `TargetChooser::Opponent` in `Flow::Casting` asks the next player
  in the game. Evangelize, Arena, Magus of the Arena, Mausoleum Turnkey.

### Triggered abilities

- **"One or more of your opponents" is one opponent at a time.** Contaminant
  Grafter ("deal combat damage to one or more players") triggers once for
  each player dealt damage; Molten Lavamancer names only the first opponent
  damaged, which its "only once each turn" hides.
- **"When one or more of your opponents are dealt combat damage" names only
  the first opponent as its triggering player.** `OpponentsDealtCombatDamage`
  joins all combat damage dealt at once as one batch (`join_batch`): with
  several opponents dealt damage in one step it triggers once, as written, but
  its triggering player is the first opponent only. Fblthp, Impossibly Lost.
- **Chancellor of the Annex's revealed trigger meets only the first
  opponent's first spell.** "When each opponent casts their first spell of
  the game" is one delayed trigger that waits for the next spell an opponent
  casts, once (`TriggerSpec::Next`); each opponent's first spell should be
  met.

### Zones and hidden information

- **"They own" is read as "an opponent owns".** Binding Negotiation's "put a
  face-up exiled card they own into their graveyard" compiles to
  `ChooseAct::ExileFaceUpToGraveyard` with the filter's `who` Opponents, not
  the target opponent: the same in a two-player game, wrong with more
  opponents.

### Combat

- **Adeline's tokens all attack one opponent in multiplayer.** Adeline,
  Resplendent Cathar's tokens attack what the source attacks, else an opponent
  (`CreatedAttack`), not each its own opponent.
- **"Defending player" conditions read any opponent in multiplayer.**
  `defending player graveyard N or more` (Vantress Gargoyle) is true for any
  opponent, as `defending player poisoned` is. Two-player games are exact.

### Players and life

- **"You may have an opponent gain 3 life" gives it to every opponent.**
  Invigorate's cost is `each other player gains` in other words
  (`AltCost::one_gains`); its caster should choose one opponent.
- **"For each opponent, ..." happens once, assuming two players.** Hapatra,
  the Desert Frost, Lich's Relic, Riptide Gearhulk, Celebrate the
  Mountain-king, The Theorist, Jace Beleren.
- **"An opponent" as a recipient compiles to each opponent.** `an opponent
  gains control`, `an opponent draws` affect every opponent: right with one
  opponent; with more, the caster chooses one (Akroan Horse, Baleful Mastery,
  Wishclaw Talisman).
- **"An opponent chooses" is put to the next opponent in turn order.** The
  controller should choose which opponent: Murmurs from Beyond ("an opponent
  chooses one of them"), Tasigur, the Golden Fang, "an opponent chooses"
  among searched cards, and `pick ... by opponent` and the opponent's guesses
  and casts of `whole` (Wake to Slaughter, Gollum, Scheming Guide, Allure of
  the Unknown). One target per player likewise assumes two players.
  Backlog: "Another player making the choice an effect needs" in [Choices and
  randomness](docs/coverage-backlog.md#choices-and-randomness).
- **"Each opponent may ... or ..." and "unless that player sacrifices" act on
  every opponent inside each payer's turn.** Right for two players only.
- **`player lost 4 life this turn` and `player discarded this turn` are "you
  or any one opponent".** They are an `Or` of `TurnWho::You` and
  `TurnWho::Opponent`; there is no per-player "any player" (`TurnWho::Anyone`
  sums across players).
- **"You have protection from each of your opponents" assumes two players.**
  Absolute Virtue.
- **"Except for tokens you control" assumes two players.** It is filled in as
  "nontoken, or controlled by the other player" (Ajani Unrelenting).
- **"Choose another player" is always the first opponent.**
  `Recipient::AnotherPlayer` ("Choose another player. That player gains
  control of ...") compiles to the opponent; with more than two players the
  effect's controller should choose. Discerning Financier.
- **"Then choose an opponent" takes the one opponent.** Memories Returning and
  Sauron's Ransom: no choice is offered, which assumes two players. Backlog:
  "A chosen or secretly chosen player" in [Choices and
  randomness](docs/coverage-backlog.md#choices-and-randomness).

## 5. Unconfirmed

No accepted card is known to be affected, the case is untested, or the entry
is too vague to act on as written. Confirm with a scenario before fixing;
an entry that can't be reproduced should be deleted.

- **A cast from exile or the top of a library that is undone puts the card in
  its owner's hand.** `undo_cast` (`engine/mod.rs`) returns a card cast with
  flashback to the graveyard and any other card that isn't a copy to the hand,
  without reading the zone it was cast from (`CastInfo::cast_from`). A cast is
  undone when no legal target, value of X or additional cost is left, or the
  cost can't be paid, once the card is on the stack; the card should then go
  back to where it was (CR 733.1). Section 2 has the same fault for other
  zones: "A rewound cast from outside the game or the graveyard goes to the
  hand with its use spent".
- **"This creature or equipped creature" as a leaves or dies trigger's
  subject.** It still sees only the equipped creature, not the source (the
  attack, block and damage forms see both). No card known.
- **`aky-cards ingest` drops the XMage commit from `data/sources.lock`.**
  Without `--locked`, `ingest_latest` writes a new `Lockfile` holding only the
  Scryfall and MTGJSON files, so the `xmage` entry (`Lockfile::xmage`, which
  is filled in by hand) is lost each time. The commit the converted tests came
  from is then no longer pinned, and `aky-cards convert-xmage` writes "commit
  unknown" at the top of each file, as every file in `scenarios/xmage/` now
  says. The entry should be carried over from the file being replaced. The
  last commit recorded was d9b802438a24661ed9a5761f37360096a866adc9.

## 6. Card-language traps

A form that passes the gate (its rendered text matches Oracle) but compiles
to a different meaning. The cards named were written another way or left
out, so no game is affected; these matter to whoever writes a card with the
same wording. The fix is usually for the compiler to refuse the form. Cards
with no file because of one of these are listed under "Forms that gate with
the wrong meaning" in the
[backlog](docs/coverage-backlog.md#wording-families-and-the-rest), or under
the feature they also need.

### Casting and costs

- **A graveyard permission's `lands tapped` rider doesn't tap the land.**
  `CastRider::land_tapped` is read only for a land played from exile
  (Lightstall Inquisitor, right); the same rider on a permission over
  graveyard cards would let the land enter untapped.
- **A cast rider that adds a subtype without `finality` drops the subtype.**
  "Is a Vampire in addition to its other types" is applied only on the path
  that puts a finality counter, which Tarrian's Journal always has.
- **A third "This spell costs ... less to cast if ..." line on one card
  overwrites the second.** `CardDef::cond_cost2` holds two; no card has three.
- **A bare `X` in a spell with no {X} and no X cost reads 0.** "deals X damage
  ... and you gain X life, where X is ..." gates with the X doing nothing;
  write the count twice (Profane Prayers, Feast of Flesh, Lantern Flare).
  There is no compiler check (X has many sources: faces, additional costs, "X
  is" riders) and the corpus isn't audited.
- **`permanent` before `spell` or `card` is filler: `white permanent spell`
  means any white spell, and `search legendary permanent card` finds any
  legendary card.** `format` writes `permanent` as the noun of any filter with
  no card type (`green spell` round-trips as `green permanent spell`), so
  giving the word its meaning needs `format` to drop that filler first. Write
  `noninstant nonsorcery ... permanent spell` (the Defilers) or `legendary
  noninstant nonsorcery card` (Sisay, Weatherlight Captain).
- **`count that many land sacrificed this way` counts cost sacrifices too.**
  On Genesis Device only its `land` filter keeps the Device itself out of the
  count; a card whose cost sacrifice matches the filter would count it.
- **A third `additional cost or` line on one card overwrites the second.**
  `CardDef::additional_or` holds one alternative, so `additional cost
  sacrifice creature` / `additional cost or discard 1 card` / `additional cost
  or pay 4 life` renders (and pays) only the first and last. Dusk Mangler is
  written with a cost part of its own.
- **`cast free it` from the graveyard gates and does not work.** Thunderblade
  Charge, whose trigger casts it from the graveyard without paying its mana
  cost, is written `cast free this`.
- **A creature type chosen for a spell is chosen on resolution rather than on
  cast.** Selective Snare's type should be chosen as the spell is cast; the
  card is not in. Backlog: "The type chosen as the spell is cast" in [Choices
  and randomness](docs/coverage-backlog.md#choices-and-randomness).
- **`you control 3 tapped Pirate or Vehicle` applies `tapped` to the Pirates
  only.** The Indomitable gates, but three untapped Vehicles allow the cast.
- **`unless they sacrifice another creature` on an Aura allows the enchanted
  creature.** "Another" is read relative to the Aura: Unnatural Hunger
  gates, but its enchanted creature can be the one sacrificed.
- **A front face's `cast only if` also blocks casting the Adventure face.**
  Twice Upon a Time // Unlikely Meeting gates, but with `cast only if you
  control 2 Doctor` on the front, Unlikely Meeting can't be cast until its
  caster controls two Doctors. The card is not in.
- **`flashback {R}{R}, sacrifice X Mountain` sacrifices one Mountain whatever
  X is.** Firecat Blitz with X 3 makes three tokens for one Mountain. The card
  is not in.

### Mana and payment

- **`if spent treasure` in an activated ability reads the mana spent to cast
  the permanent, not the mana paid to activate.** `StaticCond::ManaSpent`
  reads the source's cast. Write `if activation spent treasure` instead, as
  Jetmir's Fixer and Forsworn Paladin do.
- **`add X mana any combination count where total power attacking creature`
  adds no or too little mana.** Klauth, Unrivaled Ancient: `keep mana add X
  mana any combination count where total power attacking creature only to cast
  spells` gates Match, but with two attackers of total power 6 nothing is
  castable. `count equal total power attacking creature` adds the right mana
  but renders "add mana in any combination of colors equal to the total power
  of attacking creatures", not "add X mana ... where X is the total power
  ...". Not confirmed; the card is not written.
- **A granted `activated {T}: add {C}{C} on costs with x` on lands makes an X
  spell uncastable.** Nexos gates Match, but with it and a Mountain and a
  Forest, Blaze isn't offered, even for X 0. The card is not in.

### Targets

- **`for each opponent, ... target creature that player controls` has no
  target**, though it prints right; write `that opponent controls` (The Horus
  Heresy).
- **`exile 2 target ...; delayed target 1: return those cards` returns only the
  first.** It prints "Return them ..."; write `delayed exiled them: return the
  exiled cards ...` (Temporal Tribulation).
- **`choose target creature you control; each other creature you control ...`
  in a permanent's ability leaves out the source, not the target.** Write
  `each creature you control except target 1` (Loki, Lord of Misrule).
- **`all Aura attached to target 1` after a variable target group takes
  only the group's first target's Auras.** `AttachedTo::Target` names one
  target; write `attached to them` (`AttachedTo::Targets`), as Silence the
  Believers is written. The compiler should refuse the `target N` form for a
  group.
- **`linked player` remembers one player.** Soul Scourge or Laquatus's
  Champion with its enters trigger doubled or copied (Panharmonicon,
  Strionic Resonator): only the player targeted last gains the life when it
  leaves.
- **`except for artifact, land, or Phyrexian` with commas excepts only the
  first.** `destroy all other permanent except for artifact, land, or
  Phyrexian` gates Match ("except for artifacts, lands, and Phyrexians") but
  destroys lands: what follows the first comma isn't excepted. Write `except for artifact or land or
  Phyrexian`, as The Argent Etchings is written. The compiler should refuse
  the comma form.
- **Two variable target groups in one ability, or a group joined to a plain
  target as one subject, are not handled.** A group written first is compiled
  last (`TargetMap::group`), and an optional target joined to it as one
  subject moves with it (`TargetMap::ups`). No accepted card has either case.
- **`target player owns` is judged in an effect's group and a count only.**
  `that_owns` (Hurkyl's Recall, which is in and uses it in the working place)
  is ignored by other readers: greatest-power counts and chosen acts compare
  controllers instead of owners.
- **A group filtered by `those players control` matches every player's
  permanents.** `ThatPlayer::Targets` is honoured by `CountExpr::Permanents`
  only; for a group (`each creature those players control`) `that_player_in`
  returns no restriction. No card known.
- **A qualifier before `creature or enchantment` covers both types.** In
  `Spirit or a with disturb creature or enchantment`, `or` followed by a
  card type joins the types (`any_types`), so "with disturb" restricts the
  enchantment too, and it prints "Spirit or creature or enchantment with
  disturb". Write `or an enchantment` to start a side of its own, as
  Thraben Exorcism is written ("Spirit, creature with disturb, or
  enchantment").
- **A trailing `if target N is ...` covers the whole sentence.** `mill 2 cards
  then destroy target 1 if target 1 is ...` checks before the mill and skips
  the mill when the check fails. Write `if target N last is` (the last clause
  only). An accepted card written the first way with a `then` before the
  checked clause may mean the wrong thing; not swept.
- **After `untap up to 2 target creature`, neither `they` nor `target 1 each`
  reaches the targets.** `they gets +2/+2` in a spell is the triggering player
  (`TriggeringThey`), and `target 1 each get +2/+2` after `untap 0 to 2 target
  creature` pumps nothing. Write `targets 1 to 2 gets +2/+2`, which works and
  prints "They each get"; Join Forces and Synchronized Strike are written that
  way.
- **`it` after `gain control of target creature` in a spell is the spell, not
  the creature.** Write `target 1 gains haste` (Grab the Reins). The compiler
  should refuse the first form.
- **`owner of target spell or red or green permanent` means any spell, or a
  red or green permanent.** The colours should restrict the spell too. Aether
  Gust is written `choose target spell or thatare red or green permanent`
  instead.
- **A bound in a reflexive or cost-X target is 0.** "Mana value of the
  discarded card" (Argentum Masticore), "power of amassed Army" (Grishnákh,
  Brash Instigator) and "less than X" from a sacrifice cost (Scrap Welder) all
  read 0 when the target is chosen. None is written. Backlog: "A bound in a
  reflexive or cost-X target" in [Targets and
  filters](docs/coverage-backlog.md#targets-and-filters).
- **`up to that much target` in a reflexive trigger after "sacrifice one or
  more" offers no targets.** Swashbuckler Extraordinaire: `sacrifice one or
  more Treasure chosen; when you do, up to that much target creature gains
  double strike` passes the gate, but after sacrificing 2 Treasures the
  reflexive trigger resolves with no targets offered and no double strike
  (`that much` after a sacrifice count seems to be 0). Unchecked report; card
  not written. Backlog: "'Up to X targets' in a reflexive trigger" in [Targets
  and filters](docs/coverage-backlog.md#targets-and-filters).
- **`its controller chooses target creature one of their opponents controls`
  gates as a target the Aura's controller chooses.** The dying creature's
  controller should choose. Necrotic Plague, not written. Backlog: "A target
  or card 'of an opponent's choice'" in [Targets and
  filters](docs/coverage-backlog.md#targets-and-filters).
- **`enchanted by aura you control` matches nothing outside a static ability's
  affected set and an attack ban.** `StatusQuals::aura_yours` (Archon of the
  Wild Rose and Eriette of the Charmed Apple use it where it works). A target
  or group with it would need the judging player passed to `status_ok`.
- **The enclosing ability's group index leaks into a reflexive ability when
  the group is its last target.** With no remap, `self.many` still holds the
  enclosing index while the reflexive's sentences compile, so a reflexive
  `target N` equal to it compiles as "the group to the end of the list" of the
  reflexive's own targets. Harmless with one reflexive target; no card known.
- **`target enchanted creature` accepts a creature with no Aura.** `enchanted`
  isn't judged there. Write `target creature with aura` (Ramses Overdark, Nyx
  Herald). The compiler should refuse the first form.

### Triggered abilities

- **`put 1 +1/+1 counter on the batch` does nothing after a combat damage
  trigger.** Vulture, Feathered Fiend has a procedure for it.
- **After `whenever creature deals damage to enchanted permanent`, `it` and
  `that creature` are the damaged permanent**, printed as if they were the
  creature. `procedure destroy damaging creature` is the other one
  (Liliana's Talent).
- **`triggered when this dies if enchanted` never triggers**, though it prints
  "if it's enchanted": the condition looks at the permanent once it is gone.
  Gunner Conscript waits for a form that looks back (CR 603.10a).
- **`exile that card and create ...` in a card-to-graveyard trigger exiles
  nothing.** In "Whenever a creature card is put into an opponent's graveyard
  from their library, exile that card and create a 2/2 black Zombie creature
  token." `that card` beside a `create` in the same sentence names the
  created object, not the triggering card, so the card stays in the
  graveyard. Undead Alchemist is written `exile it and create ...`.
- **`that creature` in a reflexive ability after an attach names the host.**
  `Effect::Reflexive` gives the ability the last permanent the resolution
  attached something to when it created nothing. Curse of the Werefox and
  Novel Nunchaku mean the host; a card meaning another creature would be
  wrong.
- **A count bound in a trigger's object filter restricts only in a cast
  trigger.** "With mana value equal to this creature's power" is filled in a
  cast trigger; other trigger kinds don't fill the bound, so they match
  without it. No non-cast trigger has one.
- **A back-reference after a target in a trigger names the triggering object,
  not the target.** `that creature` after `choose target creature that player
  controls` in a combat damage trigger, `that card` inside `if that land is
  ..., ...` after a graveyard-card target, and `it` after `tap target
  permanent` all name the triggering object. Write `that target 1` / `target
  1`, as Ashling, the Extinguisher, Emeria Shepherd and Frost Titan do. The
  compiler should refuse the first forms.
- **`that card` in a dies or put-into-a-graveyard trigger does not name the
  card that was put there.** `return that card ...` in `whenever equipped
  creature dies` returns nothing, and `put that card onto battlefield` in
  `whenever permanent an opponent controls is put into a graveyard` names
  nothing. Write `triggering card` (Oathkeeper, Takeno's Daisho; Prince of
  Thralls). The compiler should refuse the first form.
- **`delayed this: return that card` on a dies trigger does not return the
  card that died.** Write `delayed triggering it` (Liesa, Forgotten
  Archangel).
- **`that much` in an activated ability or a spell reads 0.** With no
  triggering event there is no amount (`Num::ThatMuch`), so `deal that much
  damage` deals 0. Repeat the count instead, as Dragonspark Reactor does. The
  exception is after "remove all <kind> counters" (Ashling the Pilgrim's form,
  which works). The parser refuses `that much` only in triggers without an
  amount.
- **`it` after `whenever this deals damage to an opponent:` is not the
  source.** "remove all -1/-1 counters from it" removed nothing; `from this`
  works and also prints "from it" (Witherscale Wurm is written that way).
  `whenever this deals combat damage to a player: ... from it` works (Ammit
  Eternal).
- **`whenever equipped creature dies if this is Human` tests the Equipment,
  not the creature that died, and prints "if it's a Human".** Write the
  condition in the effect instead: `whenever enchanted creature dies: if it
  was Human, ...` (Avacyn's Collar and Slayer's Plate are written that way).
- **`attached to that creature` in a `delayed this:` ability means the source
  itself.** Write `delayed that creature:` instead (Gift of Immortality is
  written that way). The compiler should refuse the first form.
- **In a trigger, `each other player` is the controller's opponents, not the
  players other than the triggering player.** Write `each other than that
  player` for the latter (Zenith Chronicler does). The corpus's `each other
  player sacrifices` cards mean the opponents, which is right.
- **`it` in a delayed "whenever a creature blocks this turn" trigger does not
  bind to the blocking creature.** Battle Cry: `delayed this: whenever
  creature blocks this turn, it gets +0/+1 until end of turn` gates Match, but
  neither blocker nor attacker gets +0/+1. `that creature` renders differently
  and `triggering it` is rejected (no triggering object in a delayed trigger).
  Unchecked report; card not written.
- **`and it doesn't untap` after a group tap in a delayed trigger names the
  object the trigger is about, not each tapped creature.** Triton Tactics:
  `delayed targets 1 to 2: at end of combat this turn, tap each single
  creature that was blocked by one of those creatures this turn, and it
  doesn't untap next untap step` gates, but the attacker untaps. The card is
  not written. Backlog: "Targets chosen by combat history" in [Targets and
  filters](docs/coverage-backlog.md#targets-and-filters).
- **`return one of them` is not wired for a batched dies trigger.** Rinoa,
  Angel Wing: `triggered do once each turn whenever one or more attacking
  creature you control die: you may return one of them to battlefield tapped
  with 1 flying counter` gates Match, but the trigger resolves and returns
  nothing. Unchecked report; card not written.
- **A delayed "they phases out at the beginning of the next end step" on up to
  two targets never phases them out.** Vronos, Masked Inquisitor: +1 `delayed
  up to 2 another target planeswalker you control: they phases out at the
  beginning of the next end step` gates Match, but the planeswalkers never
  phase out. Forms that do phase out render "Choose up to two ... It phases
  out". Unchecked report; card not written.
- **`Recipient::TriggerSpellCreatures` keeps creature targets only.** A
  trigger whose recipients are a spell's "artifact or creature" targets drops
  the artifacts (Vesuvan Duplimancy is written `that targeted artifact or
  creature`).
- **After `you may discard any number cards chosen`, the ability's `that much`
  becomes the number discarded.** Right for Miasma Demon; a trigger with its
  own amount ("whenever you gain life, you may discard any number of cards
  ...") would lose it after the discard. No card known.
- **`CountExpr::BatchPower` ("the total power of those creatures") is right
  only as a token's `sized` amount.** There it compiles to the trigger's
  amount (the `LeavesBatch { power }` sum); elsewhere it would read the
  triggering object's power, which a batch has none of.
- **`count each <filter> sharing type with it` reads the triggering creature
  in a trigger, else the source.** Only Shared Animosity uses it, where that
  is right; another use of "it" would read the wrong object.
- **`you own` in a trigger's filter is ignored by enters and other trigger
  kinds.** It is honoured for returned, dies and leaves triggers only. No card
  uses it elsewhere.
- **`delayed target 1: when that creature dies this turn, return it to
  battlefield ...` returns nothing.** Cryptek gates, but the creature stays
  in the graveyard. `return triggering card` works and prints "that card",
  not "it".
- **`that player may ... if player other than you ...` reads "you" as that
  player.** At the beginning of each player's end step, Ludevic,
  Necro-Alchemist gates, but the draw is offered when that player, not the
  ability's controller, is left out of the count (CR 109.5): on an
  opponent's turn the offer is the wrong way round. The card is not in.
- **`its` in a cast trigger's "that creature enters with" is the source, not
  the spell.** Runadi, Behemoth Caller: `that spell enters with count where
  its mana value minus 4 additional +1/+1 counters` prints as Oracle does but
  reads Runadi's mana value, so no counters are put. The card is not in.
- **`on it` in a spell-cast trigger is the spell cast.** Adaptive Training
  Post: `if this has fewer than 3 charge counters, put 1 charge counter on it`
  prints as Oracle does, but no counter reaches the source. The card is not
  in.
- **`that creature` after `whenever creature dealt damage by enchanted this
  turn dies` is the creature that died.** Vampiric Embrace gates Match, but
  the enchanted creature gets no counter. The card is not in.
- **`it deals damage equal power of it to each blocking creature` deals none
  in a combat damage trigger.** Electryte gates Match. Close to "`it` after
  `whenever this deals damage to an opponent:` is not the source". The card is
  not in.
- **`choose opponent; that player sacrifices 1 creature` makes nobody
  sacrifice.** The first row of Myrkul's Edict; the card is not in.
- **`that player` under `whenever you cast your first spell during each
  opponent's turn` is you.** Blightwing Bandit's `impulse 1 remains look then
  face down from that player any type it` gates Match but exiles from your own
  library, not the active opponent's. The card is not in.
- **`x` in a delayed "when you next cast a spell" trigger isn't the cast
  spell's X.** Brass Infiniscope: `you gain half down x life` gates Match but
  gains 0 for a Blaze with X 3. The card is not in.
- **`choose another target player; this deals damage ... to chosen player` in
  a cast trigger deals no damage.** The Lord of Pain, with `equal mana value
  of that spell`, prints as Oracle does and does nothing. The card is not in.
- **`triggered whenever creature of chosen type dies` never triggers.**
  Species Specialist, choosing Bear: its controller's Grizzly Bears dies and
  nothing goes on the stack. It also prints "this creature or another creature
  of the chosen type". The card is not in.
- **`creature you control with mana value 4 or greater dies` ignores the mana
  value.** Caldaia Guardian gates Match but triggers on a Grizzly Bears. The
  card is not in.
- **`whenever another equipped creature you control attacks` is read as the
  attached creature's trigger.** `another` and `you control` are dropped, with
  `enchanted` for `equipped` and `dies` for `attacks` too, and with or without
  `another`. The gate refuses it (it prints "Whenever equipped creature
  attacks"), but the parser should. Write `another creature you control with
  equipment` (Rhuk, Hexgold Nabber) or `creature you control with aura`.
- **`this and deal N damage unless you sacrifice ...` puts only the damage
  under "unless".** `sacrifice this and deal 6 damage to you unless you
  sacrifice 1 Island` sacrifices the source at once and then asks. Write `you
  may sacrifice 1 Island chosen; if you don't, sacrifice this and deal ...`
  (Elder Spawn).
- **`you and another target player each draw 1 card` makes you draw twice.**
  The second player is compiled to you, and no target is chosen. `you and
  target opponent each draw 1 card` works (Splinter, Aging Champion).

### Replacement and prevention

- **`dealt damage by enchanted this turn` is read only by replacement
  effects and dies triggers.** Kumano's Blessing and Scythe of the Wretched
  use it there; anywhere else the condition is not judged.
- **`it` in a replacement of damage to the equipped creature isn't that
  creature.** Panther Habit: `prevent and { put that much +1/+1 counters on it
  }` gates Match, but the creature gets no counters. The card is not in.

### Continuous effects and characteristics

- **`creature you control thatare orlist Rat or Squirrel` applies `you
  control` to the first type only.** Write it after the list (Swarmyard
  Massacre).
- **`attached only to` on an Aura is not enforced.** `AttachOnly` limits what
  Equipment may be attached to; on an Aura the restriction is ignored. Only
  Equipment use the form.
- **A static ability's hand, exile or library condition can go stale.**
  `StaticCondition::NoCardInHand`, `EachHandEmpty` and a hand condition nested
  in and/or/not are not in `hand_reader`, and a static granted by another
  permanent that reads exile or a library doesn't set `EXILE_STATIC` or
  `LIBRARY_STATIC`, so the static isn't recomputed when that zone changes. No
  card has such a condition on a static ability.
- **`StatusQuals::attacking_you` and `damaged_you` don't restrict outside
  targets, effect groups and a static condition's count.** In a static
  ability's affected set or a trigger's subject they match without the
  restriction. No card uses them there yet.
- **`<each player> gains control of <group>` without `they own` gives every
  object to the first player.** `GiveControl` takes one player. No card.
- **`you control N unowned permanent` in a static ability isn't judged by
  owner in the layers' count.** No card uses it.
- **`count each spore counter on it` in a static over a group counts the
  source's counters.** "Each Fungus creature gets +1/+1 for each spore counter
  on it" renders right, but `it` there is the static's source; each affected
  creature's own counters are `count each spore counters on affected`
  (Thelon of Havenwood) or `... on them` ("on them"). The compiler doesn't
  refuse `on it` in a group static.
- **`it is black Zombie in addition` after a card returned from those put
  into a graveyard this way changes nothing.** Necromantic Selection uses
  `that card is ...`, which works.

### Copying

- **`copy of that created token` means the token just created, and `create
  tapped token copy of that created card` after a discard creates nothing.**
  Both gate Match where a chosen token or the discarded card is meant. The
  forms that mean it: `procedure other tokens become chosen token`
  (Brudiclad, Telchor Engineer) and `create tapped token copy of triggering
  card with exceptions` (Hashaton, Scarab's Fist).
- **`copy that spell times x` in a delayed trigger reads the copied spell's X,
  not the source's.** Storm King's Thunder: `copy that spell times x new
  targets` gates Match, but X is the copied spell's X (a Bolt cast with X 0
  gives no copies), not Thunder's. No form lets the delayed trigger read its
  source's X. Not checked; card not in.
- **`copy exiled card may cast free` in a delayed combat-damage trigger does
  nothing.** Surge to Victory: `delayed this: whenever creature you control
  deals combat damage to a player this turn, copy exiled card may cast free`
  gates Match and the power pump works, but the delayed trigger resolves
  without copying or offering to cast the exiled card (`copy target 1` does
  nothing either). Not checked; card not in.
- **"The exiled card" in the granted leaves trigger of a token copy's `except`
  block isn't linked to the card the creating ability exiled** by the plain
  exile-and-copy forms; `procedure exile it and copy as Spirit` links it
  (Hofri Ghostforge).
- **`exile 1 creature card from your graveyard chosen; create token copy of
  it` copies the spell, not the card.** Mordor on the March exiles the card
  and then makes a token copy of itself. The card is not in.

### Zones and hidden information

- **`delayed this: ..., return those cards to battlefield` returns the source
  itself.** Write `delayed exiled them: ...` (Planar Guide).
- **After `you may put 1 ... card onto battlefield chosen; if you do`, `it` is
  not the permanent put.** `if it is Equipment card, you may attach it` never
  attaches; write `that token` in both places (Vault 101: Birthday Party).
- **`for each <permanent> destroyed this way its controller: deal 1 damage to
  that player ...` does nothing**, and prints "its controller stenchs of Evil
  deals ...". The block works with `create` and the like (Stench of Evil).
- **"Exile a creature you control" as an activation cost links nothing.** The
  exiled card is not linked to the permanent whose cost exiled it, so "the
  exiled card" after such a cost would find nothing. The Soul Stone and the
  other cards with the cost don't refer back.
- **A secret choice of anything but a creature type is visible.** "secretly
  choose" marks the permanent `OBJ_SECRET_CHOICE`, and
  `GameState::determinize` redraws only a `ChoiceKind::CreatureTypeIn`
  choice; another kind would be seen by every player. A Killer Among Us is
  the only secret choice.
- **Reveal-until digs don't count for "cards revealed this way".** `dig N
  until` records nothing for the count. No such card asks.
- **`impulse ... by <who>` with `next end step` ends at the holder's end
  step.** `PlayUntil::YourNextEndStep` ends at the end step of the
  permission's holder (`PlayableExile::player`), not of the effect's
  controller. No card combines the two.
- **`those cards still exiled` as a recipient finds nothing without the count
  too.** A delayed ability remembers its resolution's exiled cards only when
  `CountExpr::ThoseStillExiled` is among the card's counts; `put those cards
  still exiled into graveyard` with no condition or count moves nothing. The
  compiler should refuse the form.
- **"that card" outside a delayed ability parses as the created object, so
  `return that card ...` in a dies trigger returns nothing.** In "whenever a
  creature dies" or "is put into your graveyard" with nothing created, `return
  that card to your hand` / `to battlefield` is `Recipient::CreatedObject`: it
  gates Match and does nothing. Write `return it` (Athreos) or `triggering
  card`, which also prints "that card" (Angelic Renewal). A parse error there
  would catch it; a binding fix needs to know which of about thirty effects
  set the created object.
- **`delayed each ... you control:` or `delayed them:` after an untargeted or
  chosen group exile returns nothing.** `exile each creature you control;
  delayed each creature you control: return those cards ...` binds no cards,
  and `delayed them:` likewise. Write `delayed exiled them: return those cards
  ...`, as Ghostway and Nahiri's Resolve (`exile any number ... chosen`) are
  written.
- **`may cast that card remains ...` after `reveals hand exiling ...` grants
  no permission to cast the exiled card.** Psychic Intrusion: `exiling nonland
  card from graveyard or hand; may cast that card remains spend any color`.
  The card is written with `may cast exiled card remains spend any color`
  instead. The `that card` form does work after `counter target spell to
  exile` (Kheru Spellsnatcher).
- **An optional exile in a trigger is linked for "the exiled card" only under
  `you may` (`link_exile`).** Under `if you do` or a condition it isn't
  linked, so the return gets nothing.
- **`exile it` after `if the discarded card was ...` exiles the source.** It
  should exile the discarded card; `exile it from graveyard` is the form to
  write (Leonardo da Vinci, written that way). Accepted cards have not been
  swept for the bare form.
- **`it gains ...` after `if revealed creature card, put it onto battlefield`
  does not reach the card put.** Doors of Durin: `it gains trample until your
  next turn if you control Dwarf` after the put gates and grants nothing.
  Write `that card gains ...`, which prints "it" and works.
- **`delayed it: sacrifice it` after a put does not sacrifice the card that
  was put.** Write `delayed that card` (Incandescent Soulstoke).
- **`it` after an untargeted graveyard put in a spell (`it gains haste`) names
  nothing.** Write `that token`. The compiler should refuse the first form.
- **`it` after `return this to battlefield` in a graveyard trigger (`it gains
  haste`) doesn't name the returned card.** Write `this gains haste`, which
  prints "It" and works (Bloodfeather Phoenix). The gate accepts both forms.
  Reported by a card agent; no card uses the first form.
- **`that player may search` in an activated ability after a target that isn't
  "an opponent controls" makes no one search.** Write `controller of that
  target 1 may search` (Arcum Dagsson). The compiler should refuse the first
  form.
- **`exile top 1 card of each player; if it is ...` doesn't read the exiled
  cards.** The `target player` form does (Scrib Nibblers).
- **`put that card from graveyard into hand` (`PutMilledThatCardToHand`, no
  filter) takes any card the resolution milled or surveilled into the
  graveyard.** Right only after a `surveil 1` guarded by the `if you
  graveyarded ... this way` check (one card at most), as Enlightened Confidant
  is written.
- **`count ... drawn this way` counts every card the resolution put from a
  library into a hand, a searched or returned card too.** `ThisWay::Drawn` is
  a zone pair, not a draw event. Rise of the Deathbringer only draws, so it is
  right there.
- **`topped this way` records only what a scry or surveil left on top.** A
  "put it back on top" by another effect isn't counted.
- **`exiled with this has same` inside a granted `ability { }` compiles to the
  unrelated `ExiledWithShareType`.** The granted ability gets a different
  condition from the one written.
- **A delayed "put that card into hand" never moves a card exiled face down
  from the library.** Necropotence: `delayed this: put that card into hand at
  beginning of your next end step` gates Match, but the card exiled face down
  from the top of the library is never put into hand (no zone change). Only
  `return the exiled card to hand` works, and it prints "Return the exiled
  card to its owner's hand", not Oracle's "Put that card into your hand".
  Unchecked report.
- **`that creature` after putting a creature card from hand onto the
  battlefield resolves to an earlier target.** Cauldron Dance: `put creature
  card from hand onto battlefield; that creature gains haste indefinitely;
  delayed that creature: sacrifice` gates Match, but `that creature` is the
  earlier reanimated target, so the hand creature gets no haste and, with an
  empty hand, the reanimated creature is sacrificed. `that card` binds right
  but prints "It gains haste". Unchecked report.
- **`return that card to your hand` has no referent in a trigger that works
  from the graveyard.** `if you do, return that card to your hand` gates
  Match, but the mana is paid and the card stays in the graveyard. Write `if
  you do, return this to hand`, which prints "return it" too (Pyre Zombie).
- **A second independent `if it is creature card` re-checks a card the first
  branch already moved.** Bison Whistle (written as a `procedure` instead):
  the form gates Match, but the second check sees the card already put onto
  the battlefield and moves it again (Appa went to the battlefield, then to
  hand). The card language has no else-if form. Unchecked report.
- **A bite from a card just exiled from a graveyard deals no damage.**
  Selfless Exorcist: `exile target creature card from a graveyard; that target
  1 bites this` gates Match, but the exiled card deals no damage to the
  Exorcist. Unchecked report.
- **`other` in a mass return from the graveyard does not exclude the creature
  sacrificed to pay for it.** The Promise of Kahless: `return all andlist
  other Klingon or Warrior creature card from your graveyard` gates Match, but
  a sacrificed Skilled Battlecarver itself returns to the battlefield.
  Unchecked report.
- **A status quality on an `or` alternative of a library card isn't judged.**
  "Land or double-faced card" (Overgrown Pest) does not test the double-faced
  half when looking at library cards.
- **"Reveal X" cards as a quantity gates and does not work.** Nightshade
  Assassin's "reveal X black cards from your hand".
- **`it gains ...` after `search ... card to battlefield` doesn't reach the
  card found.** Savage Order gates Match, but the Dinosaur isn't
  indestructible. Close to "`it gains ...` after `if revealed creature card,
  put it onto battlefield`". The card is not in.
- **`for each creature exiled this way its controller: reveal until creature
  card; put that card onto battlefield` puts one card in, under your control.**
  Every player reveals, but only the last card found moves. Chaos Mutation has
  no file because of it.
- **`exile target card from a graveyard and put 1 memory counter on it` puts no
  counter on the exiled card.** The Animus has no file because of it.
- **An overload cost on a spell that exiles a target card from your graveyard
  does nothing when paid.** The overloaded effect finds no cards. Mizzix's
  Mastery has no file because of it.

### Combat

- **`that player controls` in an attack trigger's count is the attacking
  player, not each damaged opponent.** Mjölnir, Storm Hammer: the damage dealt
  to each opponent should count the tapped creatures that opponent controls.
  The card is written `count equal theirs opponent tapped creature` instead.
- **`each other creature they control` after a player chooses a creature does
  not exclude the chosen creature.** Goblin War Cry: `target opponent chooses
  creature they control; each other creature they 1 control can't block this
  turn` passes the gate, but the chosen creature cannot block either: `other`
  is not relative to the chosen creature. The card uses `each unchosen
  creature they control gain can't block`, as Eunuchs' Intrigues does.
- **`bites twice itself` prints "deals twice that much damage to itself"
  wherever it is written, but means twice its power.** That is "twice that
  much" only right after the `bites itself` it replaces (Cut Propulsion);
  outside an "instead" the wording would be wrong.

### Counters and tokens

- **A group of `other` tokens excludes every token the resolution created.**
  `group_into`: "Create two tokens. Then exile all other tokens" would keep
  both created tokens, where only the one the sentence names should be kept.
  Abyssal Harvester makes one, which is right.
- **`they` right after `create N "..."` does not reach the created tokens.**
  `create ...; they gain haste until end of turn` (or first strike) prints
  "They gain ..." but `they` is a group named before, or the triggering spell
  or player (`Recipient::TriggeringThey`) in a spell, cast trigger or
  activated ability, so the tokens don't get the ability. Write `those tokens
  gain`, which prints the same and works (Ovika, Enigma Goliath, Mardu Charm,
  Eiganjo Uprising); no corpus card has `create ...; they gain`. The compiler
  should refuse `they` there.
- **`<return ...> with N additional counters if <condition>` makes the whole
  return conditional, not just the counters.** Write the counters as an
  `instead` sentence (Vigor Mortis, Necromantic Summons).
- **`put ... counters on target 1` prints "on it" and means the first
  target.** Where Oracle's "it" is not the first target the form gates with
  the wrong object; write `on it` (The Elderspell is written that way).
- **`tap target creature and put 1 stun counter on it` in a spell's mode puts
  no counter on the target.** It gates Match ("Tap target creature and put a
  stun counter on it.") but `it` is not the target there; write `... on target
  1` (Set Phasers to . . . is written that way). Not checked outside a mode.
- **`controller of that creature creates` after an exile gives the token to
  the trigger's controller.** Amphin Mutineer: `exile up to 1 target
  non-Salamander creature; controller of that creature creates 1 ...` gates
  Match, but the 4/3 blue Salamander Warrior token goes to the trigger's
  controller, not the exiled creature's controller. The working form `its
  controller creates` renders "Its controller" instead of "That creature's
  controller". Not checked; card not in.
- **`count that many [land] returned this way` does not count lands returned
  to the battlefield.** Vengeful Regrowth: `create count that many [land]
  returned this way "4/2 ..."` gates Match, but 0 tokens are created after
  returning 2 lands. `count each land returned this way` counts right but
  renders "for each land returned this way". `count that many land put onto
  battlefield this way` prints the same and counts right (the card is in).
- **"That created token" in a reflexive ability after a return is the returned
  card.** `ctx.created` is overwritten by the return, so the back-reference
  names the wrong object (Ratonhnhaké꞉ton, not in). Backlog: "One-off
  wordings" in [Wording families and the
  rest](docs/coverage-backlog.md#wording-families-and-the-rest).
- **`put 1 +1/+1 counter on 1 chosen creature ...` inside a nested effect list
  may compile without its choice.** The compiler refuses it in `cumulative
  upkeep:` but not in other nested lists.
- **A sized token whose definition is 0/N keeps toughness N.** Right for X/1
  tokens, wrong for an X/X token defined 0/N. No card is affected: all sized
  tokens are defined 0/0, or 3/3 for Ghalta and Mavren.

- **`each of them` after `choose ... chosen` names the tokens created
  earlier, not the chosen objects, except in `put ... counters on each of
  them`.** `choose up to 2 creature you control chosen; each of them phases
  out` renders "Them phase out" and phases nothing out (`CreatedThem` is
  `Recipient::CreatedTokens`; only `AddCounters` is rewritten to
  `ThoseObjects`). `those permanents` (Temporal Firestorm) names the chosen
  ones.
- **`put ... counters on this` after a `create`, or `on it` after a
  `manifest`, isn't the new permanent.** After `create 1 "0/0 ..."`, `on this`
  is the source and the token dies: write `on that token` (Recon Craft Theta).
  After `manifest`, `on it` is the spell: write `on that card` (Wildcall).

### Card faces, face-down and merged permanents

- **`as this transforms: <effects>` takes no snapshot.** An effect there that
  asks a question would be a mid-event decision `may_need_mid_decision`
  doesn't know about. Sephiroth's Super Nova makes an emblem, which asks
  nothing; the compiler should refuse asking effects there.
- **`transform it` after `exile target creature; then if 3 cards exiled with
  this, ...` is the exiled target, not the source.** Write `transform this`,
  as Profane Procession // Tomb of the Dusk Rose is written. The compiler
  should refuse the first form.
- **A Saga chapter's `exile 1 creature ... target opponent controls chosen` is
  removed for want of a target.** The chapter ability should target the
  opponent and have that choice made on resolution (Fall of the Impostor, not
  in). Backlog: "You choosing the greatest-power creature a target opponent
  controls" in [Choices and
  randomness](docs/coverage-backlog.md#choices-and-randomness).
- **`exile that card if it is instant or sorcery card` judges the face-down
  creature, not the card.** Cryptic Pursuit: a manifested Lightning Bolt that
  dies stays in the graveyard. The card is not in.

### Players and life

- **`for each player, deal count equal half down life damage to that player`
  reads the controller's life total and prints "half your life total".** Each
  player should be dealt half their own life. Heartless Hidetsugu is written
  another way: `this deals count equal half down that players life damage to
  each player` (it has no scenario).
- **`they control` in a per-player damage count is read as the opponent, not
  each damaged player.** Acidic Soil (not in): `deal count equal land they
  control damage to each player` gates Match, but with A on 4 lands and B on 5
  it deals 5 to both. The form that counts per damaged player prints "that
  player controls" instead of "they control". Unchecked report.
- **`for each player, deal count equal creature they control damage to that
  player and each creature that player controls` deals no damage.** Incite
  Rebellion (not in): the form gates Match but deals nothing when both players
  have creatures. The `their creature` form that counts per player prints
  "that player controls" instead of "they control". Unchecked report.
- **"Each opponent who didn't" tracks only discard and sacrifice, not putting a
  land onto the battlefield.** Kynaios and Tiro of Meletis (written as a
  `procedure` instead): `each player does you may put land card from hand onto
  battlefield then each opponent who didn't draws 1 card` gates Match, but an
  opponent with no land in hand never draws. Unchecked report.
- **"that player" outside a trigger, with no earlier target naming a player,
  means nobody.** (A targeted spell, or a permanent or graveyard card of an
  opponent, does name one.) It falls back to the triggering player, which does not exist
  there, so the effect applies to no one. The form still gates.
- **`you lose X life` in an ability with a count reads the source's own X.**
  It gates and loses 0 life. Write `lose count where ... this life`.
- **`toughness of that target 1` after `target player sacrifices 1 creature`
  is 0.** Target 1 is the player, so no life is gained. Write `toughness of
  that sacrificed creature` (Consuming Vapors).
- **`them` after `tap this and all <group>` leaves out `this`.** Rohgahh of
  Kher Keep: after `then an opponent gains control of them` only the Kobolds
  change control. The card is not in.
- **`any number of target opponents each discards hand, then draw 7 cards` has
  the caster draw the seven.** Wheel and Deal has no file because of it.
- **`deal 4 damage to any target unless that player pays {2}; if they do, ...`
  never asks.** The full damage is dealt and then the "if they do" damage too.
  Rhystic Lightning has no file because of it.

### Keyword mechanics

- **`exile this; put 3 time counters on this` in a spell puts no counters on
  the exiled card.** `this` doesn't follow the card into exile, so it is never
  suspended. Write `exile this suspended 3` instead, as Cyclical Evolution,
  Arc Blade and Reality Strobe do (`scenarios/agents/arc-blade.scn`).
- **`times kicked` reads multikicker kicks only, so a plain kicker counts 0.**
  `times that spell kicked` takes the larger of the two. No corpus card.
- **`kicked first`, `kicked second` and `kicked twice` compile on a card with
  one kicker and are never true.** `static_cond` can't return an error, so the
  form is not refused. No corpus card.

### Choices and prompts

- **`other than that creature` in an untargeted choice excludes nothing.**
  `SameRef::NotTriggering` is judged only for targets
  (`GameState::trigger_rel_ok`); in `you may sacrifice 1 permanent other than
  that creature chosen` (`Effect::ChooseAct`) and in `SacrificeChosen` the
  triggering creature can be chosen. No card uses the form untargeted; Saw is
  written with `other than enchanted`, which `ChooseAct` honours.
- **"Each player who does" after "each player may" only splits off a following
  draw.** Step Between Worlds and Turtles in Time work because the draw is
  split off the `PlayerMay`; any other verb there would run inside each
  player's "may".
- **`spell { choose one { ... } then return ... chosen }` skips the chosen
  mode.** The return's options are computed first and the mode never runs
  (Blood on the Snow is written with the return in each mode).
- **An `otherwise` after an `if ... revealed this way` check isn't the negated
  check.** The `otherwise` branch does not run exactly when the check fails.
- **A sentence holding the word `chosen` is read as a `... chosen` act.**
  `return <N> ...` with `chosen` in the next eight words and `puts all ...`
  with it in the next twelve (`parse.rs`) take the controller-chooses forms,
  so a later phrase such as "of the chosen kind" gives a misleading error.
  Abundant Harvest is written `card of selected kind` for that reason.
- **An "If you do" after a target check reads the check, not an earlier
  optional action.** With `if target 1 is ...` between the optional action and
  `if you do`, the "if you do" tests the target check. No card has that order.
- **A nested "repeat this process" takes the wrong list as the process.**
  `Effect::RepeatProcessWhile` wraps everything before the sentence whose
  condition holds `repeat this process`; with a condition inside a condition
  (`if A, if B, repeat this process`) the outer condition's list would become
  the process. No card known.
- **`you may discard N cards; if you do` accepts fewer than N.** With one card
  in hand, `you may discard 2 cards; if you do` takes the one card and carries
  on. Write `discard 2 cards chosen` (Old One Eye). Ill-Timed Explosion still
  has the bare form, with `when you do`; it matters only when its own draw
  comes up short.
- **`otherwise` after two `if` sentences negates only the second.** Misfortune
  Teller: `if target 1 was creature, ...; if target 1 was land, ...;
  otherwise, you gain 3 life` gates Match, but exiling a creature card also
  gains the 3 life. The card is not in.

### Wording only

No card behaves wrongly, but what a form prints and what it does can differ
without the gate noticing. A wording the gate only rejects goes in the
[backlog](docs/coverage-backlog.md#wording-families-and-the-rest).

- **`put exiled card into your hand` puts the card into its owner's hand.**
  Ugin, the Ineffable prints "your hand"; the card goes to its owner's, which
  is where the rules send it anyway.
- **The render rule for the `instead` return sentence ("that creature enters
  with ...") checks only its own shape.** It does not check that the sentence
  before returned the same target, so another card with that shape would print
  the phrase wrongly. Right for Vigor Mortis and Necromantic Summons.
- **Restriction keywords in a mixed keyword grant print nothing for some
  keywords.** They go through `restriction_phrase`, which returns "" for some;
  lure prints, the rest are not audited.

## 7. Tools and performance

The scenario runner, the converter, scripts and speed. No game result is
wrong. What the runner can't express is here too, not in the backlog.

### Confirmed

- **The scenario runner can't decline a cast of a card exiled during the same
  resolution** (cascade and other "exile until" effects using
  `offer_exile_cast_by`): it looks the card up in the state before the
  action, where it doesn't exist yet. Tibalt's Trickery names the card as it
  was in the library; the others don't.
- **A model in the bench can name only a card it knows.** A card name
  choice has every card name in the pool as options (CR 201.4); interfaces
  list the first 60 (`Decision::listed`: the other players' cards the chooser
  can see, then the chooser's own). The MCP `act` tool and `aky play` take
  any other name as text; the bench's prompt takes a number, so its models
  choose among the listed names. The Python env and the review UI get all
  27,000 options.
- **A search sees the opponent's real sideboard.** `determinize` resamples
  hidden zones but leaves `PlayerState::sideboard` as it is, so a search
  agent playing against Karn, the Great Creator knows what can be fetched.
- **`illegal ... trigger "X" targeting player B` fails instead of passing**
  for a divided "any number of targets" ability (Fury) or when two triggers
  wait together (an evoked Subtlety).
- **The Python observation leaves out a controlled player's hand.** Under
  `Effect::ControlPlayer` the observer may see the controlled player's
  hand (CR 723.4), but the fixed layout has slots for the observer's own
  hand only.
- **The greedy agent takes the usual default for a controlled player's
  yes-or-no and ordering decisions** ("you may", pay or be countered,
  scry, optional costs), as it would for itself. Its lands, casts,
  activations, targets, attacks, blocks, discards and sacrifices are
  chosen against the controlled player.
- **A controlled player's card-name choice lists that player's own cards
  first.** The names are ordered for the player whose decision it is, so
  the controlling player sees which names are in the controlled player's
  library.
- **Scenario runner: a `discard` line with no step named panics the engine
  instead of failing the scenario.** The line defaults to `cleanup`; left
  unnamed, it panics at a priority decision.
- **Scenario runner: a token's bare name picks the first definition in file
  order.** A new token named like an old one changes what earlier scenarios
  set up (a 0/0 blue Zombie took the place of the 2/2 black one in four
  scenarios). Until the runner refuses an ambiguous name, name the token by
  its description in setup lines (`"2/2 black Zombie creature"`).
- **Scenario runner: a token's description works in setup lines but not in
  `assert battlefield A contains`.** The assert matches the token's name
  ("Merfolk", "Soldier"), so `assert battlefield A contains "1/1 blue Merfolk
  creature"` or `"2/2 red Soldier creature with firebending 1"` fails with
  "copies ... is 0" even when the token is there. The same description is
  accepted in `battlefield A:` setup lines.
- **Scenario runner: an object moved earlier in the same resolution is named
  "?" in a choice and can't be picked by name.** A permanent the resolving
  spell just put onto the battlefield (Call of the Death-Dweller; Another
  Round's second pass offers `sacrifice "?"` for the creature the first pass
  returned, so `choose "Elvish Visionary"` cannot pick it), or a card moved
  into a library earlier in the resolution (Spin into Myth). The Another Round
  scenario relies on the unscripted first option there.
- **Scenario runner: an `illegal trigger` line with `mode N` can't test an
  unavailable mode.** `illegal ... trigger "X" mode M` fails the scenario
  ("mode M is not available") instead of passing. (`illegal cast` and
  `illegal activate` do check the mode.)
- **Scenario runner: an `illegal trigger` line can't be checked when the
  trigger has no legal target.** The trigger is removed unasked before the
  line is checked.
- **Scenario runner: `battlefield` setup doesn't apply "enters with
  counters" or "enters prepared".** `PrepareTest`.
- **Scenario runner: a Saga set up on the battlefield has no lore counter and
  no first chapter.** `battlefield` setup doesn't make it enter (CR 714.3a),
  so its first chapter triggers in its controller's first precombat main
  phase. The converted XMage tests that set a Saga up expect it one chapter
  further on, as XMage's setup does put the counter on.
- **Scenario runner: queued targets are taken in the order the engine asks
  for them.** A spell with several groups of targets asks for them in the
  order of its card file, which is not always the printed order XMage asks
  in (Graceful Takedown: the creature bitten, then the "up to one other",
  then the enchanted creatures), and `lenient targets` doesn't reorder a
  converted test's `target` lines.
- **Scenario runner: a bare token with toughness 0 named in setup dies at the
  first state check.**
- **Scenario runner: a back face set up directly is not a real double-faced
  card.** `battlefield A: "Esper Terra"` makes an object with no front face:
  "Exile Esper Terra, then return it to the battlefield (front face up)"
  returns it as Esper Terra. Transforming the front face inside the scenario
  (Terra's Trance) works. A setup limit, not a card bug, but it can make a
  scenario look like an engine failure.
- **Scenario runner: an emblem can't be set up.** The Masamune's "or an emblem
  you own" (`TriggerAgain::emblems`) has no scenario: the runner has no emblem
  setup line and no corpus card makes an emblem with a death trigger. The
  creature half is tested.
- **Scenario runner: a scenario starting mid-game has no record of earlier
  turn ends.** "Entered since your last turn ended" (Premature Burial) can't
  be set up.
- **Scenario runner: Dathon, His Heart Open's counter choice is by index.** It
  is `choose "N"` by the order of the permanent's counter list, not by kind
  name.
- **Scenario runner: `choose done` isn't asked after every candidate is
  picked.** In a `tap any number ... chosen` decision the scenario's closing
  `choose done` has nothing to answer once all candidates are taken.
- **The priority listing is 40% of a random-deck game.** Inclusive, with
  nothing large alone: `card_grant_options` at 17k instructions a call while a
  grant is in force, `cheapest_target_mana`, and `castable`'s `ability_plan`.
- **The layer pass is about a third of a random-deck game.** About 157 passes
  a game at 20-25k instructions each (1.2k in the mono-red mirror), reached
  mostly through `watchers` and `characteristics` in `detect_triggers` right
  after a `cbump`; any `cbump` makes the next `characteristics` call recompute
  every object. Fewer invalidations would be the big win, and risky. The
  pass's own hot spots are `matching`'s inlined `ObjFilter::matches` (about
  190 instructions an object) and `static_masks`. `next_may_not_untap` shows
  at 3.9% only because the turn's first pass lands there.
- **State snapshots are about 9% of a random-deck game, and most meet no
  question.** 478 of 709 snapshots in 20 random games met no question. Most
  are a Pass that resolves ("you may" abilities, `has_mid_choice` spells,
  enters-choice cards); others are two replacements sharing an event kind, and
  a mana ability asking for a color (Scuttlemutt alone about 109; choosing the
  color as a decision before activation would remove them). Narrowing
  `may_need_mid_decision`'s stack check to `stack.last()` looks right but was
  not tried. `GameObject` is still 136 bytes; boxing `ability` (32 bytes) is
  the obvious cut but touches about 130 sites, a merge hazard.
- **One card in play can make every action snapshot the whole state.**
  `may_need_mid_decision` reads global counts, so a single permanent or linked
  exile can turn snapshots on for every action (a linked exile once made
  `GameState::clone` 41% of a random game, and still causes 4,771 of 6,556
  copies in 20 Standard Jund against UW games, 143 of them used). Since
  2026-12-24 a card merely in the pool no longer does this for draw, optional
  and counter replacements; "enters attacking" and coin-flip cards still do,
  during combat or with a spell on the stack. Other unused copies come from
  cards with a chosen cost, a `renamed` flag that is never cleared, and
  replacements of kinds `plain_replacement` doesn't list. Counts are in
  [the 2026-12-24 measurements](docs/history/benchmarks/2026-12-24-snapshots-tokens-mcts.md).
  Nothing guards against a new card doing the same.
- **`may_need_mid_decision` does cost-pick work on every advance.** The
  stack-top `picks_many` check runs on every advance and `pick_cost_cards`
  counts every object ever created: about 2.8k instructions a mono-red mirror
  game.
- **A debug-build game with thousands of tokens does not finish: the layer
  pass is quadratic in the token count.** Horn of Gondor doubling its Human
  Soldier tokens to 5,579 (game seed 698) plays in 39 s in release and does
  not finish in debug; it is not a loop. Each token entering costs a whole
  layer pass when the trigger check reads characteristics. A saved game
  (`file:` decks, seed 330; 3,065 tokens made, 2,296 on turn 39) takes over
  600 s in debug and 0.8 s in release: a profile puts the time in
  `layers::depends` and `dependency_order` over about 2,300 tokens (10% of the
  same game in release). Possibly quadratic in modifications; not traced, and
  probably one cause. Batching the passes of one effect's token creations, or
  an incremental pass for a plain token, would fix the first.
- **Start-up takes about 0.9 s with cores free, 1.6 s on one, and peaks at 570
  MB (2026-12-24).** What remains is each ability stored twice, Oracle text
  printed for every card, and `ast::Filter` (640 bytes) held inline; going
  lower needs the engine's card types changed or a cache of the compiled pool
  on disk. See [the performance log](docs/history/performance-log.md).
- **`Engine::new` is about 5% of a mono-red mirror game.** Not investigated
  further.
- **`GameRecord::from_engine` clones every deck card's name for every game.**
  About 3% of a mono-red mirror game. In the harness, keep `CardRef`s, or
  build the record only for saved games.
- **`GameState::replaceable` is too big to inline into `propose`.** The
  shield-counter arm pushed it over: 31.8k calls in 200 mirror games at about
  26 instructions each (+9.7k a game, 0.46%), codegen rather than work. A
  sticky "a shield counter was ever placed" gate gained nothing and moving the
  arm out of line gained 0.2k; no fix was found.
- **The template author spreads a wrong-meaning form to every card with a
  matching line.** `aky-cards author` copies statements from corpus cards
  whose rendered line matches, and its line index substitutes numbers, colors,
  card types, subtypes, keywords and counter kinds one to one. One
  wrong-meaning corpus card therefore gives its form to every card of the same
  word shape, and fixing that card does not fix the copies: rerun the author
  for the cards written from the same line, with other words too.
- **A `target/` shared with a deleted worktree embeds an empty card pool.**
  When a scratch worktree shares the main checkout's `target/`, the
  `antikythera-dsl` build script is left pointing at the worktree's path;
  after the worktree is deleted the build embeds an empty pool, with no error,
  until `cargo clean -p antikythera-dsl`.
- **Merged branches can collide silently on shared walks.** A new effect that
  nests effects must be added to the module-level `walk` /
  `Effect::with_nested` in card.rs, and a new life cost must go through
  `GameState::pay_life`; nothing fails when one is missed. (Flag bits and
  table lengths are checked by `crates/antikythera-core/tests/tables.rs`.)
- **The agents and the Python bindings read mana value from the definition.**
  `GameState::mana_value` gives a copy with no mana cost 0, a melded permanent
  the sum of its front faces and a transformed permanent its front face's, but
  `antikythera-agents/src/greedy.rs` and `antikythera-py/src/encode.rs`
  (heuristics and features) read the definition. By design the definition is
  also read in `printed_matches` (a ban judging a card before it is cast),
  cost changes judged on the face being cast, `bend_cap` and granted-cost
  comparisons.
- **The optional additional cost is implemented twice.** Behold's "you may
  behold" and the path for collect evidence and blight are separate code; a
  fix to one does not reach the other.
- **The census scripts are written for Pauper only.**
  `scripts/coverage/census/` still names Pauper throughout and has not been
  run over the union of the target pools with a count per format.
- **`model-author --prompt-only` fails when any card file doesn't parse.** One
  unparseable file in `cards/` stops the command outright.
- **Scenarios can't take a mulligan or use Serum Powder.** The runner always
  keeps the opening hand (`DecisionKind::Mulligan` answers `Keep`), so
  "Any time you could mulligan and this card is in your hand, ..." (CR
  103.5, Serum Powder) has no scenario; `scenarios/modern/played-untested-2b-1.scn`
  tests only its mana ability.
- **Scenario runner: `illegal ... choose X` at a sacrifice or put-from-hand
  choice acts as `choose X`.** Outside library searches (fixed) and named
  choices, `choose_offered` takes an illegal line naming an offered option as
  the answer instead of failing; Deadly Brew's scenario in
  `scenarios/m5/this-way-conds18.scn` relies on this.

- **`run_through turn N cleanup` stops after the next turn's untap step.**
  The runner stops only at a decision, and the cleanup step has none, so
  what is asserted there is seen after the next player has untapped. A
  converted test that stops at XMage's cleanup step and checks what is
  tapped fails. `MorningtidesLightTest.test_ReturnsTappedUnderOwners`.
- **Scenario runner: a fused spell's targets can't be scripted.** `cast_needs`
  reads the split card's root definition.
- **Scenario runner: `play` takes the library's top card before one of that
  name in a graveyard.** With Mountain on top of the library and in the
  graveyard, `play "Mountain"` under Muldrotha, the Gravetide names the
  library's card, which can't be played, and the line fails.
  `MuldrothaTheGravetideTest`.
- **Scenario runner: a converted `target ...: none` doesn't decline a "may
  sacrifice".** XMage declines by picking no land; the engine asks yes or no
  first, and unscripted that is yes. With `answer B: no` the test passes
  (Chain of Vapor). `CopySpellTest`.

### Not confirmed or not measured

- **Three scenario-runner limits reported while writing scenarios.** `in
  response to trigger "X"` is taken on `cast` lines only, not `activate`;
  `on oldest` / `on newest` can't be used in setup lines; and an `illegal
  choose` line uses up the decision, so a legal `choose` written after it
  for the same decision never fires.
- **Scenario runner: optional casts and takes can't be declined.** A "you may
  cast the exiled card" (`decline` and `choose done` don't reach
  `cast_among`'s offer), a "you may cast the copy", a "you may choose a card
  from it" or an optional take can't be declined. Those cases are untested.
- **Scenario runner: `illegal` passes on a declined or absent target.**
  `illegal activate ... x N targeting` passes when X has no legal target;
  `illegal cast ... targeting` with two "up to one" targets passes an illegal
  first target as declined.
- **Scenario runner: timing of `illegal` casts and `tapped` setup.** An
  `illegal ... cast "X"` of a card exiled with a permanent is found only while
  the card is in exile, and a line at the same step as the spell that exiles
  it fires while that spell is still on the stack; a permanent set up `tapped`
  untaps in the untap step unless the scenario starts later.
- **Scenario runner: permanents of one name can't be told apart.** A bare
  token name takes the first token of that name ("Spirit" is the 0/0);
  `activate` can't tell two permanents of one name apart.
- **Scenario runner: a card file's `mana` line can't be scripted as an
  action.** The engine doesn't offer it at priority; it taps for the mana
  while paying. A mana ability written `activated {T}: add ...` is offered,
  and `activate` takes it.
- **Scenario runner: `x N` on a spell cast by a trigger isn't passed on.** No
  corpus card pays X for such a cast.
- **Cost reductions on a prepared spell copy have no scenario.** The path is
  untested.
- **Base power is worked out by its own layer pass on every call.**
  `layers::base_power` (Kutzil, Malamet Exemplar; Sovereign Okinec Ahau) is
  not cached: a board full of them in a combat-damage trigger runs one layer
  pass per creature checked. Not measured; results are right.
- **After one player-ability grant every `player_statics_of` call walks the
  battlefield.** The grant count is never lowered once an effect has granted
  an ability that applies to a player (Nog, Ambitious Cadet). Not measured.
- **`StaticCondition::UnspentMana` makes the mana-source cache key vary with
  the pools.** Ozai, the Phoenix King keys the characteristics cache through
  `DefFlags::TOP_STATIC` / `top_key` with the pool sizes mixed in, not a flag
  of its own, so `mana_key` for mana sources also varies with the pools while
  such a static (or a top-card static) is in play. A cache cost, not a wrong
  result; not measured.
- **`GameState::chosen_links` is never pruned.** "The chosen creature" links
  (Zenos yae Galvus // Shinryu, Transcendent Rival) are kept for the whole
  game and carried in every cloned state. A cost in speed and memory; not
  measured.
- **`isnt legendary` makes the game read names from characteristics.** Aeve,
  Progenitor Ooze's condition has a cost in speed, not a wrong result; not
  measured.
- **Older priority-listing costs may still be there.** From earlier
  measurements, not re-measured: `mana_sources` copies its cached list on
  every hit and missed its cache on about a third of calls; `castable` builds
  a whole `CostBasis` per hand card (a per-card "plain cast" bit would skip
  most); `ManaCost::requirements` runs per hand card per listing and the
  80-byte `ManaRequirement` is copied out of `cost_of` (a cached x=0
  requirement on `CardDef` would cut both); `targets_life` runs per offered
  target (about 2.5k a mirror game; a game-level gate needs a per-def bit or a
  pool list).
- **Other hot spots from earlier profiles were not re-measured.**
  `characteristics` returns an 80-byte copy per hit (13% of a mirror game when
  measured); the state-based-action pass scans each permanent's abilities
  twice (`CardDef::enchant()`); `eot_grants` counts activated-ability grants
  for trigger detection; malloc and free were about 15% of a mirror game.
- **The template author's corpus index may join a head and an effect that mean
  something else together.** `corpus_recombine` joins one line's trigger or
  cost with another line's effect. Effects with "that", "it", "they", "this
  way", "defending" or "chosen" don't move, nor heads that work from another
  zone; a head whose meaning depends on its effect some other way would give a
  line that gates Match and means something else. None found in the 42 cards
  written so (each has a scenario).
- **An ability inside its own `except { }` block may still overflow the
  compiler's stack.** A labeled ability is handled (Artisan of Forms: the
  renderer prints "this ability"); other shapes may still recurse, and the
  compiler has no guard.
- **Per-type casting rules may be missing with nothing to detect it.**
  Legendary sorceries had no legend check for a long time and no test or gate
  noticed; other per-type casting rules have not been audited.
