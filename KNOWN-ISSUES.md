# Known issues

The open-issue list for the engine and the card language, ordered by how
much each issue matters to someone playing a game. One entry per issue: the
fault, when it happens, the cards, and the rule or code it concerns.

- Fixing an issue: delete its entry in the same commit, and un-skip or add
  its scenario.
- Finding one: add an entry in the same commit as whatever exposed it, in
  the section its effect on play puts it in and under its rules area. Say
  what happens and what should; leave out how or when it was found.
- Cards with no card file yet, and the features they wait for, are in
  `docs/coverage-backlog.md`. Lessons about running coverage waves are in
  `scripts/coverage/process-notes.md`.

| Section | Entries |
|---|---|
| 1. Wrong in ordinary play | 0 |
| 2. Wrong in a specific interaction | 190 |
| 3. The engine chooses for the player | 52 |
| 4. Multiplayer only | 15 |
| 5. Unconfirmed | 0 |
| 6. Card-language traps | 132 |
| 7. Tools and performance | 56 |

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
  value, only for its own {5}{U}{U} emerge cost.
- **A play permission over exiled cards with a spell filter judges the whole
  card.** `PlayExiled` and linked-exile permissions ("cast <filter> spells
  from among cards exiled with this") read the card's printed
  characteristics, not those of the face being cast (CR 715.3a-b). The
  "from among them" impulse permission is right.
- **The offer for "costs {1} less for each creature tapped this way" may come
  with no payable X.** It counts every untapped creature as tappable without
  checking that the mana stays payable: with only six Birds of Paradise,
  Explosive Singularity is offered, but every X rewinds the cast to the hand.
  `scenarios/unconfirmed/casting-open.scn`.
- **Carth the Lion's extra loyalty counter is put on before the rest of the
  cost.** Its ruling nets the cost before counters move: with Carth and
  Vorinclex, Monstrous Raider, Liliana of the Veil's -2 should leave loyalty
  2; it leaves 3. `scenarios/unconfirmed/casting-open.scn`.
- **Inferno Trap judges a source as a creature when it first dealt damage.**
  Chandra, Torch of Defiance pings as a planeswalker, then deals combat damage
  as a creature (Sarkhan the Masterless): two creatures have dealt damage, but
  the {R} cost isn't offered. `scenarios/unconfirmed/casting-open.scn`.
- **Karn's Sylex doesn't stop paying life to cycle.** "Players can't pay life
  to ... activate abilities that aren't mana abilities" stops spells and
  fetchlands but not an activation from the hand: Street Wraith still cycles
  for 2 life. `scenarios/modern/faults-open.scn`.
- **A cast ban's mana value counts X as 0 except where an X cap is written
  for it.** Lurrus and Lavinia bound the X offered; other bans by mana value
  (`spell_cant_be_cast`, Sanctum Prelate-like statics) let an X spell
  through or bar it by its X-as-0 value (CR 202.3e).
- **A cast is offered at the cost the card has before it leaves its zone.**
  The cost is fixed with the card on the stack (CR 601.2f). When it is higher
  there than the offer assumed and can't be paid, the cast is reversed (CR
  733.1): Molten Monstrosity with an Empyrial Plate counting the hand. The
  cast shouldn't have been offered; and when the cost is lower on the stack,
  a legal cast isn't offered. Costing every offer as if the card had left its
  zone is the priority listing's hot path.
  scenarios/m5/cost-on-the-stack.scn.
- **A static free cast is offered from the hand only, and not for split,
  Adventure or modal double-faced halves.** Omniscience, Dracogenesis,
  Weftwalking.
- **A card with its own alternative cost is not offered a permanent's granted
  one.** Force of Will under Leyline of Mutation is offered only its own
  alternative cost.
- **X is capped at 30.** `MAX_X` in `casting.rs`: a larger X that could be
  paid is not offered. `TokenLimitTest`.
- **A card cast by "You may cast this card from your graveyard" counts as cast
  with flashback and as having a flashback cost.** Gravecrawler, Skaab
  Ruinator.
- **Sanctum Prelate's ban judges the printed mana value with X as 0.**
- **"A cost that contains {C}" or "{X}" is judged on the printed cost.** It
  should be judged on the cost as paid.
- **A card cast by a granted retrace or jump-start skips its own mandatory
  additional cost.**
- **"The first creature spell each turn costs less" judges earlier spells by
  their printed characteristics.** Not as they were when cast.
- **Two permissions for the top card of the library: only one is used.** With
  Vivien, Monsters' Advocate and Bolas's Citadel, the top creature card is
  cast for mana only; the player isn't offered the life payment (CR 601.2b). A
  top card castable for life or for mana is always cast for mana.
  `MultipleAsThoughEffectsTest`.
- **Bruenor Battlehammer's free equip waives only the mana.** "Pay {0} rather
  than pay the equip cost" leaves Demonmail Hauberk's sacrifice to be paid (CR
  118.9). `BruenorBattlehammerTest`.
- **A cast limit judging the spell about to be cast ignores a Leyline's
  types.** `spell_cant_be_cast`, `printed_matches` read the printed card.
  Reachable with Leyline of Transformation and "can't cast more than one
  <type> spell each turn".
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
- **A target-keyed cost increase is counted in the offer only when every
  target is taxed.** Sphinx of New Prahv's increase is counted in the priority
  offer only when every legal target of a required target spec is taxed; a
  spell whose targets are all taxed another way (an up-to spec) may be
  offered, find no payable target, and be undone.
- **An optional waterbend cost is offered without counting restricted mana.**
  The offer checks mana sources and tappers only; it should count restricted
  mana as kicker's check does.
- **Silver Scrutiny's X cap also binds a flash granted by another source.**
  Its "X is 3 or less" flash is enforced by capping X at instant speed, so
  with flash from elsewhere a larger X is still refused.
- **"Scotty can't be beamed up" excludes every permanent that grants beam me
  up.** It should exclude only the one that gave the spell its way of being
  cast.
- **Fires of Invention's free casts are offered only from the hand.** "You
  may cast spells with mana value less than or equal to the number of lands
  you control without paying their mana costs" names no zone, so a card
  another effect lets you cast from exile or a graveyard (without an
  alternative cost of its own) could also be cast free; the engine offers
  the free cast only for cards in the hand.

### Mana and payment

- **"One mana of any type" offers colors only when a color is possible.**
  Reflecting Pool with a Forest and a tapped Wastes can't add {C} for Warping
  Wail; with Wastes alone it can. `scenarios/unconfirmed/casting-open.scn`.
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
- **Payment foresees `add produced` mana only when the permanent makes one
  kind.** A spell that needs "one mana of any type that land produced" from a
  permanent making several kinds isn't seen as payable with it.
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
  `cards/l/lotus-ring.card`.

### Targets

- **`all Aura attached to target 1` after `any number of target creature`
  takes only the first target's Auras.** Silence the Believers exiles its
  targets "and all Auras attached to them", but an Aura on its second target
  stays. `scenarios/unconfirmed/choices-open.scn`.
- **"Choose new targets" doesn't refuse a change that makes a kept target
  illegal.** CR 115.7d: Redirect may change Run Away Together's target to one
  that makes the other target illegal, and the spell then fizzles; the change
  should be refused. `scenarios/unconfirmed/choices-open.scn`.
- **Only a single target can be changed.** Bolt Bend can't change the targets
  of a spell or ability with more than one.
- **The Flagbearer rule is approximated.** It forces only the last eligible
  target, a group of "any number of" targets counts as one, and a forced "up
  to one" target can't be declined.
- **`change target of <spell> to <recipient>` takes the recipient's first
  object and no player.** Captured by the Consulate's redirection can't pick
  among several objects and never retargets to a player.

### Triggered abilities

- **"Whenever you activate this creature's outlast ability" knows the
  ability by its text.** `ActivationKind::OutlastThis` matches an ability of
  the source whose text starts "Outlast ", so an outlast ability granted to
  Herald of Anafenza without that text wouldn't trigger it.
- **Ward abilities are recognized by shape, so a non-ward trigger worded like
  ward is treated as ward.** `triggers.rs` `is_ward`: under Nowhere to Run,
  Frost Titan's "counter it unless that player pays {2}" stops triggering,
  and a Lightning Bolt at it resolves. `scenarios/unconfirmed/triggers-open.scn`.
- **A leaves-the-battlefield trigger granted by a permanent that leaves at the
  same time is missed.** The pre-check looks at the departing object's own
  grants, not at grants that left with it: Vampiric Sliver dying together with
  a creature another Sliver damaged gives no counter. Two Expedition Diviners
  dying together work. `scenarios/unconfirmed/triggers-open.scn`.
- **A trigger granted by a static whose condition leaves in the same event is
  missed.** CR 603.10a: sacrificing your only Cleric to Relic Vial's own
  ability should still trigger the drain (its ruling); the card is drawn but
  no life is lost or gained. `scenarios/unconfirmed/triggers-open.scn`.
- **A delayed trigger's "if any of those cards remain exiled" is checked only
  on resolution.** Glimpse the Impossible's end-step ability goes on the stack
  even when nothing remains exiled (CR 603.4 makes it an intervening "if");
  delayed step triggers check no intervening "if" as they trigger.
- **Which instructions are one event is judged by their kind, not by the
  card's wording.** Two instructions in a row that both create tokens, both
  exile or both return cards to hand are one event for "one or more" triggers,
  as a card's "and" makes them (Bestial Menace, Silence the Believers); so are
  two that a card separates with "then" or a full stop, which should be two
  events. Other kinds joined with "and" are still one event each. Life lost at
  once is one loss for "whenever you lose life"; "is dealt damage" triggers
  still see one event for each source.
- **"If a ... card is revealed this way" counts a top card kept revealed by
  another effect.** Delver of Secrets transforms even if its optional reveal
  was declined, when another effect keeps the top card of the library
  revealed.
- **`CountersSpell` takes the top of the stack as the counterer.** A "whenever
  a spell or ability counters a spell" trigger names whatever is on top of the
  stack, which need not be the object that countered. Baral, Chief of
  Compliance and Lullmage Mentor carry this trigger.
- **"Whenever you activate an ability of a creature" misses automatic mana
  payment.** The engine taps a creature's mana ability to pay a cost without
  activating it as an ability, so the trigger doesn't fire (CR 605.3a says it
  should). Elrond, Moon-Reader. `ElrondMoonReaderTest`.
- **An intervening `if in graveyard` isn't checked again on resolution.**
  Firemane Angel's trigger resolves though the card has left the graveyard (CR
  603.4).
- **A face-down permanent's "put into a graveyard from anywhere" doesn't
  trigger.** Kozilek turned face down and destroyed does not shuffle its
  owner's graveyard: the ability triggers from the graveyard, not by looking
  back (CR 603.6c). `scenarios/xmage/triggers/UlamogTheInfiniteGyreTest.scn`.
- **Per-object "the first time this turn" counts only while its card is on the
  battlefield.** Captain America, Living Legend; Stalwart Successor
  (`GameState::object_events`): a creature tapped before Captain America
  entered, then tapped again, counts that tap as its first.
- **Rolling with advantage emits only the kept roll's event.** Dice advantage
  (Pixie Guide, Barbarian Class) emits one `RolledDie` event, for the kept
  roll, so the ignored roll is not seen by roll triggers.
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
- **The Earth King's attack trigger counts attackers as it fires, not as it
  resolves.** "for up to that many basic land cards" counts the matching
  attackers as the trigger fires (CR 508.1m); a creature removed from combat
  before it resolves still counts.
- **Geralf, the Fleshwright counts one too few if the triggering Zombie
  stopped being a Zombie.** "For each other Zombie that entered this turn" is
  the filtered entered count less one, whether or not the triggering creature
  is still in that count at resolution.
- **Molten Firebird sets "you skip your next draw step" at the end step, not
  as the dies trigger resolves.** The only form that gates Match puts the skip
  inside the delayed return (`delayed this: return this to battlefield at
  beginning of the next end step and you skip next draw step`), and the card
  is written that way, so the skip is created when the delayed trigger
  resolves.
- **"If this ability has been activated four or more times this turn" counts
  every counted ability of the source.** It should count only that ability's
  activations.
- **An intervening "if" on a delayed trigger is compiled as an effect
  condition.** Stolen Uniform's "When you lose control of that Equipment this
  turn, if it's attached to a creature you control, unattach it" becomes an
  `IfCondition` in the delayed ability's effects (the delayed builder sets
  `condition: None`): the trigger goes on the stack when the Equipment isn't
  attached to your creature and does nothing. It should not trigger. Same
  outcome; only the trigger is visible.
- **Thousand-Year Storm miscounts in an edge case.** The "cast before it this
  turn" count has an edge case with spells cast while its trigger is on the
  stack.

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
- **The order of a doubling and a "plus one" counter replacement is fixed.**
  "Twice that many" (Innkeeper's Talent, Doubling Season) always applies
  before "that many plus one" (Winding Constrictor, Hardened Scales);
  CR 616.1 lets the affected player or controller choose. When the event
  and a permanent's own entering counters are of one kind, the two parts are
  doubled or increased separately.
- **A life floor is applied before LoseLife replacements.** `life floor N`
  (Worship) caps the loss computed from damage before the LoseLife
  replacements, so "loses twice that much life" (Bloodletter of Aclazotz) can
  still take a player below the floor.
- **Choosing the order of two "enters" replacements of one permanent panics.**
  "choice Replacement ... does not fit flow Priority" as the permanent spell
  resolves. "Enters with counters" replacements commute and skip the choice;
  "as this enters, <effects>" asks as the permanent enters and does not
  commute with a second enters replacement of the same permanent, so the pair
  would hit the panic. No such pair is known in the corpus.
- **Blood Sun doesn't stop a land's own entering replacements.** The entering
  check ignores ability-removing statics, so a land still enters tapped or
  with its "as this enters" choice under Blood Sun.
- **"The next time ... enter this turn" is used up at the next priority.** Two
  enters events in one resolution both get the effect; only the first should
  (Storyweave, Mystic Reflection).
- **"If it enters as a creature" is judged by the card's printed types.**
  Teferi's Time Twist should judge the returned card as it would exist on the
  battlefield (CR 614.12).
- **Gather Specimens judges the printed card.** Whether the entering permanent
  is a creature is read from the card as printed, not as it would enter (for
  example as a copy).
- **Essence of the Wild's "enter as a copy" applies after a Clone has
  chosen.** It is applied in the pipeline like any other entering replacement,
  so a Clone picks its copy first.
- **Vraska, the Silencer's returned card enters as a creature.** It becomes a
  Treasure after it has entered, so "whenever another creature enters"
  triggers. `VraskaTheSilencerTest`.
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
- **An "as this enters" choice isn't seen by other replacement effects of the
  same entry.** Metallic Mimic's own "each other creature you control of the
  chosen type enters with an additional +1/+1 counter" and Bramblewood Paragon
  judge a creature entering at the same time against no chosen type (CR
  614.12, 616.1). `MetallicMiminTest`.

### Continuous effects and characteristics

- **The Necrobloom's dredge grant survives losing its abilities.** "Land
  cards in your graveyard have dredge 2." is `CardDef::land_dredge`, read
  from each of the player's permanents' definitions as a draw is replaced
  (`GameState::dredge`), not a static ability the layers apply: under
  Humility or Dress Down the land cards still have dredge 2 (CR 613.1f
  should remove it).
- **"It is ... and loses other card types" keeps the Land type.** Vraska, the
  Silencer's returned Dryad Arbor is still a land; the ruling makes it only a
  Treasure artifact. The form compiles to `BecomeTypes`, which keeps Land, and
  `crates/antikythera-dsl/SYNTAX.md` documents that as intended.
  `scenarios/unconfirmed/continuous-open.scn`.
- **An Aura whose enchant restriction has a game-state condition can be put
  onto the battlefield attached illegally.** `is_legal_attachment` checks
  characteristics only, not `StatusQuals` ("enchant creature with another
  Aura"): Daybreak Coronet put onto the battlefield without being cast may
  attach to a creature with no other Aura; the state-based check then
  removes it.
- **"Until end of combat" made outside combat lasts to the end of the turn's
  next combat.**
- **A card off the battlefield gets its characteristic-defining power and
  toughness as if entering.** `layers::off_battlefield_pt` runs a layer
  pass to layer 7a with the card judged as it would enter (CR 604.3 has the
  ability work in every zone, and only it), so a battlefield effect that
  would apply to the card on the battlefield applies to it first: under
  Humility a Tarmogoyf in a graveyard or library has lost the ability and
  has its printed power. Inside a layer pass such a card has its printed
  values.
- **Nighthawk Scavenger's power outside the battlefield is 1, not 1 plus the
  count.** The printed "1+*" is read as 1 by the gate, and its `cda power plus
  1 ...` counts the 1 too (CR 604.3). No card or scenario depends on it.
- **A spell's conditional keyword is judged once, as it is cast.** Bloodbraid
  Marauder's and Molten Disaster's condition isn't re-read while the spell is
  on the stack.
- **An effect that sets a permanent's card types keeps its old subtypes.**
  `Effect::Animate` with its card types set (`becomes ... indefinitely`
  without `in addition`, `is ... and loses other card types`, `is 3/3 Robot
  artifact creature with flying`) keeps the old subtypes of the card types it
  keeps: Bonesplitter returned by Brilliance Unleashed is a 3/3 Robot artifact
  creature that is still an Equipment. The new subtypes should replace the old
  unless the effect says they are kept (CR 205.1a, 205.1b). Mostly harmless
  (CR 301.5c), but "is it an Equipment" reads wrong.
- **Teferi, Mage of Zhalfir's flash grant follows the controller, not the
  owner.** "Creature cards you own ... have flash" is the cost changer's spell
  grant: it covers spells its controller casts and owns, not a card its owner
  casts while another player controls Teferi.
- **Gideon, Champion of Justice's base power and toughness are fixed as the
  ability resolves.** They should follow his loyalty counters for the rest of
  the turn.
- **The Kingpin of Crime's affected group is fixed as the ability resolves.**
  The keyword is granted until end of turn to the creatures that qualify then;
  a creature that later has toughness greater than its power isn't covered (CR
  611.2c).
- **"Creatures with no abilities" is misjudged.** Muraganda Petroglyphs boosts
  a creature with a card encoded on it (CR 702.99a), and not a vanilla
  creature under Dehydration, whose "doesn't untap" is kept as a keyword on
  the creature. `MuragandaPetroglyphsTest`.
- **The Masamune's granted ability survives the creature losing all
  abilities.** It is modelled as the Equipment's own `TriggerAgain` on the
  equipped creature (as Wizard's Staff is), so a creature that loses all
  abilities still has its death triggers doubled while equipped.
- **A spell still on the stack as the turn ends loses Hall of the Bandit
  Lord's haste.** The grant is kept in `spell_grants` and ends with the turn,
  so the permanent enters without haste.
- **Party in a static ignores a control change being applied.** Archpriest of
  Iona and Ravager's Mace read controllers from the object, not from a layer-2
  change in the same pass.
- **Maximum hand size effects aren't ordered by timestamp.** A later "no
  maximum hand size" and Inspired Idea's reduction are applied in a fixed
  order.
- **Assimilate makes the card a Borg artifact creature only once it is on the
  battlefield.** "Enters" abilities see the plain card (Borg Cube, Death Is
  Irrelevant). It also acts on one card at a time.
- **"Card types among spells you've cast this turn" reads the cast cards'
  printed types.** April O'Neil, Hacktivist: it should read the spells as they
  were on the stack. Only an effect changing a spell's types would differ.
- **"Counts as a card named X" applies to any source of that name, not only
  spells.** Pardic Firecat.

### Copying

- **A copy of an ability countered before it is copied has X of 0.** Rings
  of Brighthearth's trigger copies the ability as it last existed on the
  stack (CR 707.10, the card's ruling), but the X chosen for the countered
  ability is dropped with it (`remove_from_game` clears `x_values`), so a
  copy of an {X} ability countered first (Stifle) resolves with X = 0.
- **Reflector Mage's ban is the definition's name, not the permanent's.**
  `Effect::BanOwnerName` records the returned permanent's definition (a
  `NameRule`), so a name an effect gave it (Witness Protection's "Legitimate
  Businessperson", `Modification::SetName`) or a copy keeping its own name
  (CR 707.9b) is missed. A copy's definition is the copied card's, so a
  Clone copying Grizzly Bears bans Grizzly Bears (`exiled-name.scn`). The
  chosen-name bans (Meddling Mage's static, Conjurer's Ban) choose a name and
  are right.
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
- **Token copies from Moonlit Meditation and Mirrormind Crown drop the
  permanent's copy exceptions and X/X size.** The tokens are made from the
  copiable definition (`GameObject::def`); an `except` exception or a `sized`
  size is not carried over (`tokens_to_create` returns definitions only).
- **A copy of a token sized by `created pt` is 0/0.** The token (Ritual of the
  Returned, Gemini Engine) has no copiable power and toughness.
- **"As this creature enters, it becomes your choice of ..." isn't a copiable
  value.** Primal Plasma, Corrupted Shapeshifter, Primal Clay: a copy doesn't
  get the chosen values (CR 707.2 says it should), and a copy entering doesn't
  get to choose. `IdentityThiefTest`.
- **A permanent that "becomes a copy of that spell" copies nothing once the
  spell has left the stack.** It should use the spell's last known copiable
  values (CR 707.2, 608.2h). Only when the spell is countered or exiled in
  response to the trigger. The Everflowing Well // The Myriad Pools.
- **"For each of them" skips a batch member that has left the battlefield by
  resolution.** `Recipient::Batch` should copy it as it last existed (CR
  707.2, 111.4). The batch is found by entry timestamps from the triggering
  object on, at most `trigger_amount` of the filter's permanents. Kambal,
  Profiteering Mayor.
- **`exactly` in a copy exception keeps the copied permanent's card types.**
  Taskmaster, Mercenary Mimic ("he's a legendary Human Mercenary Villain
  creature") copying an artifact creature stays an artifact, where the Oracle
  reading makes it only a creature (CR 707.9b, 205.1a).
  `TaskmasterMercenaryMimicTest`.
- **A prepared permanent's copy of its spell isn't an object.** The engine
  keeps a `prepared` mark and the spell it was prepared with, and makes the
  copy as it is cast, where CR 722.3c keeps a copy in exile while the
  permanent is prepared. Play is the same and scenario assertions show the
  copy in exile; the game state a player is shown doesn't list it there.

### Zones and hidden information

- **A multi-card return from a graveyard to the battlefield moves the cards
  one at a time.** An Aura chosen later in the same effect could attach to a
  creature returned earlier in it, which CR 303.4f forbids (they enter
  together). No card with a file reaches this; Eerie Ultimatum waits on
  it.
- **"An Aura card that could enchant that creature" ignores protection.**
  Sovereigns of Lost Alara's search (`SearchMore::could_enchant`) checks the
  Aura's enchant ability only, so a blue Aura can be found for a creature
  with protection from blue; it should not be findable (CR 303.4a, 702.16c),
  and the creature keeps the search's other legal choices.
- **Dreams of Steel and Oil exiles the hand's card before the graveyard's is
  chosen.** Both cards should be chosen, then exiled together (CR 608.2c);
  the hand's card is already in exile when the graveyard choice is made, so
  an ability that watches for exiled cards sees two events, not one. The
  cards exiled are the same.
- **Aven Mindcensor limits only the searches known to the engine.**
  `Effect::Search`, Signal the Clans and the name searches see the top four,
  but Turtles Forever's search (`Effect::FromOutside`) sees the whole library.
  `scenarios/unconfirmed/zones-open.scn`.
- **"Exiled with" links whatever its ability moves to exile.** CR 607.2a:
  under Rest in Peace, the card Toluz, Clever Conductor's connive discards is
  exiled by the replacement, linked to Toluz, and returned to hand when Toluz
  dies. `scenarios/unconfirmed/zones-open.scn`.
- **"A card exiled with this" copies every linked card.** CR 607.3: with
  Strionic Resonator copying The Cloning of Shredder's chapter I, two cards
  are exiled, and chapter II makes a token of each instead of one.
  `scenarios/unconfirmed/zones-open.scn`.
- **Mill moves its cards one at a time.** A card whose own replacement
  shuffles it into the library (Nexus of Fate) changes which other cards the
  same mill takes (CR 701.17a: the cards are one event).
- **An `unshuffled` search still shuffles, so the library is shuffled twice.**
  `unshuffled` changes the wording only; the `shuffle` after it shuffles again
  (Peregrination, Stonehewer Giant, Verdant Crescendo), and shuffle triggers
  fire on every `shuffle_library`.
- **A filter's mana value sees a face-down exiled card's printed value.** CR
  406.3a says 0. Beseech the Mirror and Discover the Impossible go through the
  same check and need the printed value (CR 406.3b); a fix has to tell those
  casts apart.
- **"The exiled card" matches any card linked to the source.**
  `SameOf::Exiled` (Strata Scythe, Semblance Anvil, Mourner's Shield and
  others) matches any linked card, and a card links its exiles by a text test
  ("as the exiled card", "with the exiled card") rather than by the linked
  ability.
- **Abilities that work from exile see only face-up cards.** A face-down
  exiled card's ability that functions in exile is not found.
- **"Until this card is cast from exile" ends when the card leaves exile by
  any route.** The Masked cycle.
- **"Each player puts any number ... from hand onto the battlefield" enters
  player by player.** Worlds Within Worlds: each player's cards enter as that
  player finishes choosing, in turn order, not all together after the choices
  (CR 101.4; `Effect::EachPutsFromGraveyard` does it right for Exhume). Enters
  triggers see them all either way; an "as enters" choice that reads the
  battlefield or a replacement counting creatures can differ.
- **"From among them" also takes cards the resolution milled.** `CastAmong`
  offers both the exiled and the milled cards when one resolution does both
  (Jace's Mindseeker).
- **"An opponent searched their library" counts only `Effect::Search`.**
  Archive Trap's condition (`TurnEvent::Searched`) misses a search made by any
  other effect.
- **Salt Vampire's look at the hand is logged as a reveal.**
- **Calix, Destiny's Hand links its exiled card to the enchantment.** The
  exile until a second target leaves links the card to the enchantment, which
  CR 607.2a would not, so "exiled with" relations on that enchantment see it.
- **Underworld Sentinel returns exiled cards under their owners' control.**
  "Put all cards exiled with it onto the battlefield" should put them under
  the Sentinel's controller's control (CR 110.2a); it differs only if control
  of the Sentinel changed.

### Combat

- **Two attack costs that draw on the same permanents are judged one at a
  time.** Two Leviathans with three Islands: each can pay alone, so both may
  be declared; the second's cost then can't be paid in full and is skipped
  (`GameState::finish_attackers_with`), where CR 508.1d makes that
  declaration illegal. Mana attack taxes are summed correctly.
- **Maximum Carnage's chapter I misses creatures that enter after it
  resolves.** Its ruling: it "affects all creatures until your next turn,
  regardless of whether or not they were on the battlefield at the time the
  ability resolved". Only the creatures there as it resolves are made to
  attack, so a Raging Goblin cast afterwards need not.
  `scenarios/unconfirmed/choices-open.scn`.
- **Ninjutsu and sneak disagree on when the creature is attacking.** A
  ninjutsu creature is marked attacking before its enters event, a sneaking
  one after, so enters triggers that look at attacking creatures see different
  things.
- **"Those creatures" and `they` after an attack trigger are the attackers as
  the ability resolves, not as declared.** Sabotage Strategist, Garruk, Curse
  Breaker (`GameState::note_attackers`): a creature removed from combat in
  response isn't pumped.
- **"Damage dealt to it this turn" reads the damage still marked.** Damage
  that has been removed (or was never marked) is not counted.
- **`DefenderControls` holds for a creature that stayed home.** It holds for a
  source that isn't attacking while another creature you control attacks, so
  "this gets +N/+0 as long as defending player controls ..." on a creature
  that isn't attacking applies during your combat.
- **Bumi's attack restriction lands on the next additional combat phase to
  begin, whoever queued it.** "Only land creatures can attack during that
  combat phase" applies through `GameState::pending_combat_attackers` to the
  next additional combat phase, which may be another effect's, queued before
  Bumi's.
- **"They can't attack this turn" doesn't stop an attack on a battle.** Peace
  in Our Time.
- **Silent Arbiter's limit isn't reconciled with block requirements.** The
  one-attacker limit is reconciled with "attacks each combat if able" only; a
  one-blocker limit against "blocks if able" is not (CR 509.1c).

### Counters and tokens

- **Counters put on a player skip the halving and the order choice.** Poison
  and energy are scaled only by "put twice that many"
  (`player_counter_factor`; Innkeeper's Talent): with an opposing Vorinclex,
  Monstrous Raider, B ends with 2 poison, not 1, and the affected player is
  never asked to order the two (CR 616.1). The same setup on a permanent
  works. `scenarios/unconfirmed/faces-open.scn`.
- **An entering permanent carries counters of at most two kinds.**
  `Enter::more` holds one second kind, so a third kind from "enters with an
  additional counter" effects is dropped (Dragonstorm Globe, Gev, Giada).
  Dominion Saboteur likewise enters with at most two kinds of the copied
  permanent's counters.
- **Doubling Season with Oath of Gideon gives twice 1 plus the printed
  loyalty.** The printed loyalty joins the event's loyalty counter entry in
  `entering_counters`, so the intrinsic doubling (`skip(given)`) skips it; a
  planeswalker entering under both should get twice (printed + 1).
- **A token copy of an Aura with nothing to enchant is created and then
  dies.** `create_token_copy_of` has its controller choose something it could
  enchant as it enters (CR 303.4f; Yenna, Redtooth Regent); with nothing it
  could enchant it is still created and then goes to the graveyard (SBA
  704.5m), where the rule says it isn't put onto the battlefield.
- **Distributed counters are put one at a time, not as one division.**
  Crashing Wave's "distribute three stun counters among any number of tapped
  creatures your opponents control" makes three counter events, chosen in
  turn; a "whenever one or more counters are put" trigger would see separate
  events.

### Card faces, face-down and merged permanents

- **A cloaked or manifested card with morph or disguise can't be turned face
  up for its mana cost.** It turns face up only for its morph or disguise cost
  (`face_up_cost`, casting.rs); a creature card cloaked or manifested may also
  be turned face up for its mana cost (CR 701.58b, 701.40b), and Expose the
  Culprit cloaks disguise cards. Fix: offer both costs (two
  `Choice::TurnFaceUp` variants or a cost choice).
- **Suspend never plays a modal double-faced card's land face.** "You may play
  it without paying its mana cost" offers the front face to cast (or a split
  half, an Adventure or an Omen), not the back face as a land (CR 712.12).
  `TaigamMasterOpportunistTest`.
- **A copy of a Room enters with a door unlocked.** Sakashima copying a Room
  unlocks door 1 and its trigger fires; a Room that enters without being cast
  has neither door unlocked (CR 709.5d). `RoomCardTest`.
- **A melded permanent that is exiled and returned comes back as one card.**
  An effect that follows a melded permanent to its new zone finds only one of
  its two cards (CR 712.21c): Brisela flickered returns Gisela alone;
  Salvation Swan returns one of Hanweir's cards. `MeldTest`,
  `SalvationSwanTest`.
- **A back face cast from a defeated Siege ignores its enters-as-a-copy
  replacement.** Invasion of Amonkhet // Lazotep Convert: Lazotep Convert cast
  after the Siege is defeated enters without copying.
- **The aftermath half of Reduce // Rubble cast from a graveyard takes no
  targets.** Scripted or unscripted; the same text cast from the hand scripts
  fine.
- **Expose the Culprit's shuffled face-down pile is not hidden.** "in a
  face-down pile, shuffle that pile" doesn't hide the order: an agent can tell
  which cloaked permanent was which card from the order.
- **"You turned a permanent face up this turn" credits an effect's controller,
  not the permanent's controller.** `TurnEvent::TurnedFaceUp` counts the
  special action for its player and an effect for the effect's controller, so
  Yarus, Roar of the Old Gods's "then turn it face up" counts for Yarus's
  controller though the permanent is its owner's.
- **A Clone that a mutating spell goes over loses its copy effect.** The
  merged permanent becomes the spell's card with the copy effect gone; CR
  730.2c keeps the copy effect on the merged permanent.
- **A token copy of a merged permanent does not get enters triggers from under
  the top card.** The copy has the merged permanent's characteristics (CR
  730.2-730.3) but abilities of the lower cards do not trigger on entering.
- **Only some effects find every card of a merged permanent that left.** A
  return to the battlefield or hand, a put into a library, and an exile linked
  to its source find every card; any other effect that follows a merged
  permanent after it left does not (CR 730.3).
- **Mutate leaves out face-down and flip components.** A merged permanent with
  a face-down or flip card among its components is not handled.
- **Mutate leaves out a token component's kind.** A merged permanent with a
  token among its components does not track correctly which component is the
  token: Lithoform Engine's copy of Dreamtail Heron merged onto it, bounced,
  puts two Dreamtail Herons in hand; the copy should cease to exist.
  `scenarios/unconfirmed/faces-open.scn`.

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
- **Skip-a-step statics miss an additional upkeep-only phase.**
  `PlayerStaticKind::SkipStep` (Dragon Appeasement, Eon Hub, Solitary
  Confinement, Gibbering Descent) skips only the turn's own beginning phase,
  not an additional upkeep-only one.
- **A "skips their next draw step" one-shot isn't used up by a step a static
  already skips.** The one-shot stays waiting when a skip static skips the
  same draw step (CR 614.10b).
- **A skipped additional combat phase is followed by one main phase too
  many.** Skipping a combat phase (Fatespinner's choice, "skips their next
  combat phase") goes on to the postcombat main step; when the skipped combat
  was an additional one queued with its own main phase, that main phase still
  follows, so the turn has an extra main phase.
- **Chance for Glory's "that turn" is whichever extra turn is taken first.**
  With another extra turn queued, the loss is tied to the first extra turn
  taken, not the one Chance for Glory gave.

### Players and life

- **A lifelink source's damage in two instructions in a row is one life
  gain.** Damage instructions next to each other in a resolution are taken
  as one ("deals 2 damage to any target and 1 damage to another target",
  `apply_effects`), so two sentences that each deal damage ("~ deals 2
  damage to target creature. ~ deals 2 damage to you.") gain life once for
  a lifelink source; dealt one after the other, they are two gains (CR
  120.3f, 608.2c). No card with a file is known to reach it.
- **A long-ago draw from an empty library still loses the game.**
  `drew_from_empty_library` is cleared only by `lose_instead` (Exquisite
  Archangel), so once Platinum Angel is gone an old empty draw loses; CR
  704.5b looks only at draws since the last check.
- **The loss in an exchange of life totals bypasses `lose_life`.**
  `Effect::ExchangeLife` and `ExchangeLifeBetween` set the loser's total
  directly, so life floors and LoseLife replacements (Bloodletter of Aclazotz)
  don't see the loss; CR 701.12c says the player loses that life. "Can't
  change" does block it (CR 701.12b).
- **An opponent's Aura can be put onto the battlefield attached to a player
  with protection from that opponent.** Absolute Virtue ("You have protection
  from each of your opponents"): the Aura falls off the player as a
  state-based action but can still be put onto the battlefield attached to
  them.

### Keyword mechanics

- **A foretold modal double-faced card's back face can't be cast from
  exile.** Kolvori, God of Kinship foretold under Dream Devourer is offered
  only as Kolvori, never as The Ringhart Crest; the rulings allow either
  face, for that face's mana cost less {2}.
  `scenarios/unconfirmed/faces-open.scn`.
- **Emrakul, the World Anew's protection misses damage from a permanent cast
  this turn that has left the battlefield.** Magma Phoenix cast and then
  Bolted deals 3 to Emrakul through its dies trigger. The protection is
  checked in four places (targeting, blocking, damage, attachment), reading
  the source as it is now. `scenarios/unconfirmed/faces-open.scn`.
- **A player's protection from a color does not stop an Aura of that color
  enchanting the player.** CR 702.16c: Curse of Death's Hold stays on a player
  who gains protection from black through Seht's Tiger.
  `scenarios/unconfirmed/faces-open.scn`.
- **`with level up` is judged by the ability's shape.** Venerated Teacher puts
  level counters on a Student of Warfare that has lost all abilities: the
  filter reads the printed abilities. `scenarios/unconfirmed/faces-open.scn`.
- **A triggered keyword granted to a creature that already has it triggers
  once, not once per instance.** Keyword sets don't count instances. A
  creature with prowess that is also given prowess triggers once (CR 702.108b;
  Sanguinary Mage with Wizard's Staff, `WizardsStaffTest`); flanking granted
  to a creature with flanking triggers once (CR 702.25b; Cavalry Master on
  Benalish Cavalry).
- **A spell cast free from the hand does not rebound.**
- **Convoke records leave out some creatures and spells.** "Creatures that
  convoked it" (Venerated Loxodon) leaves out creatures with mana abilities,
  and is recorded only for spells with convoke of their own, not a granted
  one.
- **Protection from a mana value counts a stack spell's X as 0.** Mistmeadow
  Skulk's and Haktos the Unscarred's protection read a spell with X in its
  cost as though X were 0.
- **A card given suspend by an effect isn't a "suspended card" to effects that
  look for one.** `SuspendSpell` sets the exiled card suspended whatever its
  definition says, but `GameState::is_suspended` (for "target suspended card")
  still requires the definition's `suspend` (CR 702.62b). Taigam, Master
  Opportunist.
- **Suspend's triggers watch counter removal narrowly.** The time-counter
  trigger of a suspended card sees removals through `remove_exiled_counters`
  only, and the last-counter trigger is judged when triggers are detected
  rather than as the counter is removed.
- **A behold of a chosen type offers only the types its candidates list.**
  `may behold 2 creature of chosen type` (Celestial Reunion) builds its
  options from `behold_types`: two changelings alone, or a changeling and a
  card of a type no other candidate has, pay for no offered type. The list
  should hold every creature type when a changeling is a candidate.
- **Waterbend from an activated ability is counted before its costs are
  paid.** It is counted as the ability is announced (`activate`, like the
  loyalty and exhaust tallies); a waterbend paid with X = 0 still counts.
- **Epic's copy may keep a stale target and fizzle.** The upkeep copy can keep
  the original's target instead of offering new ones.
- **A granted embalm on a card with X in its mana cost pays X as 0.**

### Choices and prompts

- **"Choose a number" offers 0 to 20 only.**
- **"Any player may" asks from the active player on.** Some rulings start with
  the controller.
- **`x where <count> N or more` counts again as the condition is checked.**
  The Destruction of Praxis: the count is taken a second time for the
  condition instead of once.
- **"The rest" and "not chosen this way" read the resolution's last choice
  only** (`Recipient::Rest`, `StatusQuals::unchosen`, from `this_way`). One
  choice gathers every player's picks (`ChooseFor`, `PlayerChooses`), so no
  card reaches it: each card using them (Cataclysmic Gearhulk, Ajani, Nacatl
  Avenger -4, Liliana, Dreadhorde General -9, Tragic Arrogance, Razia's
  Purification, Single Combat, Consuming Tide, The Eternal Wanderer,
  Duneblast, Mount Doom, Archfiend of Depravity) makes one choice and reads
  it next. A card choosing twice before "the rest" would read the second.
  `scenarios/m5/player-choices.scn`.

## 3. The engine chooses for the player

The result is legal. A choice or an order the rules give a player is made by
the engine, or a legal play is available only by activating something by
hand first.

### Casting and costs

- **A card with its own escape is offered only that escape beside Underworld
  Breach.** Kroxa or Uro under Breach can't use Breach's usually cheaper
  escape (`cast_way_of`, `alt_base_cost` take `def.escape` first); the
  player chooses which applies.
- **Of several ways or permissions to cast one card from a graveyard, the
  engine picks one.** Of several granted graveyard ways one is offered
  (flashback, then jump-start, retrace, mayhem). A permission to cast from
  the graveyard (Lurrus of the Dream-Den) is offered beside a card's own way
  as its own choice (`Choice::CastPermitted`); split cards with an aftermath
  half aren't offered through one. Among permissions
  (`GrantedWay::Cast`, `Effect::GraveCastTurn`) the one with the fewest riders
  is used (no added cost first, then no finality counter), and a
  once-each-turn permission (`GraveRider::once`) ranks after a second source's
  unlimited one. A card's own sneak cost is likewise used ahead of a granted
  one. CR 601.3 lets the player choose.
- **"Casualty X" sets X to the sacrificed creature's power.** CR 702.153a
  lets the caster choose any X up to that power; the engine takes the
  greatest (Ob Nixilis, the Adversary: the copy's starting loyalty), never
  worse for the player except where they want the copy to die (`Flow::
  ChoosingCasualty`, `CASUALTY_X`).
- **A tap-cost pick isn't asked when the engine's first pick leaves the mana
  unpayable among more than twelve candidates.** For "tap N untapped
  <filter> you control" with a mana cost too, `tap_picks_where` searches for
  a pick that leaves the mana payable over at most twelve candidates; with
  more, and its first pick tapping a source the mana needs, the cast or
  activation isn't offered a choice (`choose_tap_picks`).
- **Spells cast "from among" exiled cards are cast in exile order, not the
  player's order.** `Effect::CastAmong` (Etali, Improvisation Capstone, Doom
  Reigns Supreme) offers one card at a time in exile order. Castability is
  judged for all before the first is cast, so one that loses its only target
  to an earlier one is dropped as its cast begins. The fix is a decision loop
  in the middle of the resolution.
- **The cheapest of several granted flashback costs is used.** The player
  should choose which flashback cost to pay.
- **Of several permanents granting an alternative cost, the first is used.**
  Leyline of Mutation with Conspiracy Unraveler: the player should choose
  which to use.
- **An optional cost whose discount the offer assumed can't be declined unless
  the full cost is payable.**
- **A card cast from a graveyard by an effect paying its costs is chosen from
  the cards castable now.** "From your graveyard" or "from each opponent's
  graveyard" (Bilbo, Thief in the Night; Flotsam // Jetsam).
- **"Pay {0} for the first equip each turn" is always taken.** Kíli: the
  player may choose to pay the normal cost.
- **Muldrotha's permission picks the permanent type for a spell of several
  types.** "A permanent spell of each permanent type" takes the first type
  still open in the order artifact, enchantment, planeswalker, battle,
  creature; CR 601.3 lets the player choose. Muldrotha, the Gravetide.
  `MuldrothaTheGravetideTest`.
- **A land played from the graveyard never uses Muldrotha's land permission
  while another permission also applies.** While "You may play lands from your
  graveyard" also applies, that permission is used; the player should choose
  which. Muldrotha, the Gravetide.
- **Several permissions to cast the top card aren't told apart for a rider.**
  Mikey & Don, Party Planners' counter is given when any permission that lets
  the top card be cast has the rider; the player doesn't choose which
  permission is used.

### Mana and payment

- **Payment always spends mana that makes the spell uncounterable.** Cavern
  of Souls' restricted mana takes the place of another source whenever the
  spell qualifies (`prefer_uncounterable`); the player can't keep the Cavern
  untapped instead. A payment that has to activate other mana abilities (the
  ability planner) doesn't make the swap, so there the spell is uncounterable
  only if that plan happened to tap the Cavern.
- **Payment never activates most restricted or rider mana abilities; the
  player must activate them by hand first.** Payment uses only `{T}: add
  {C}{C} only to ...` (Eldrazi Temple: a cost of {T} alone and fixed mana;
  mana it doesn't need stays in the pool). Not used: an `add` with `only to
  ...` or `spent on ...` giving mana of any color, with a cost besides {T} or
  with a count; a mana ability with a rider the planner doesn't know
  (`rest_ok`: Twitching Doll, Pyramid of the Pantheon, Redshift, Rocketeer
  Chief, Temple of Cyclical Time); "Choose a player. That player adds ..."
  (Spectral Searchlight, Valleymaker); "Tap three untapped Elves you control: Add
  {G}{G}{G}" (Heritage Druid); a granted `activated {T}: add {G}{G}`; a
  granted mana ability with a spend restriction (Clement, the Worrywort's
  Frogs). Authors: prefer the `mana {U} or {R} only to ...` line form over
  `activated {T}: add ... only to ...` for plain restricted mana.
- **Payment spends unrestricted floating mana before restricted mana.** CR
  106.6, `GameState::restricted_pool`: legal, but not what a player would
  choose. Restricted mana empties at the end of the step unless `keep mana`
  added it (then at cleanup).
- **Payment foresees only the highest-devotion color for Nykthos.** For
  Nykthos, Shrine to Nyx and Nyx Lotus, payment offers only the color with the
  most devotion; a lower color is available only when the ability resolves
  outside payment (the player activates it first).
- **A mana ability activated from the hand or made by an effect is never used
  by automatic payment.** Simian Spirit Guide: the player activates it by hand
  first.
- **Payment never activates Doubling Cube or Titans' Nest.** Doubling Cube and
  Titans' Nest's graveyard ability aren't used during payment; a player must
  activate them first.
- **Payment can't foresee a triggered mana ability that adds mana for a
  restricted-mana source.** Roxanne, Starfall Savant's "one mana of any type
  that artifact token produced" is not counted for a permanent whose mana
  ability makes restricted mana (a Powerstone token): a cast that needs the
  extra mana is not offered, though tapping by hand works.
- **`add produced` picks the kind of mana itself.** "One mana of any type that
  land produced" adds the kind the tapped permanent made most of; the player
  should choose.
- **A mana ability's Phyrexian symbols are paid without asking.** The player
  should choose mana or life.
- **A triggering spell's payment isn't steered toward a mana-spent bonus.**
  Automatic payment doesn't prefer the mana that earns Inga and Esika's or
  Boreal Outrider's bonus.

### Replacement and prevention

- **A finality counter's exile is not offered as a replacement choice.** It is
  applied when the zone change is performed, so another effect that moves a
  dying permanent elsewhere always wins; CR 616.1 gives the affected player
  the choice.
- **Token-creation replacements apply in a fixed order.** Tokens instead of
  others, then added tokens, then doubling, rather than the order the affected
  player chooses (CR 616.1).
- **"Lands you control enter untapped" always wins over an enters-tapped
  replacement.** The Wandering Minstrel, Warp Speed: the player can't order
  the replacements (CR 616.1) to have a land enter tapped.
- **Counter doubling and halving are applied in a fixed order.** Vorinclex,
  Monstrous Raider's doubling and an opponent's halving on the same event: CR
  616.1 lets the affected player choose the order.
- **Abandoned Sarcophagus exiles a permanent that lost cycling.** Its
  replacement reads the printed card (`StatusQuals::has_cycling` judges the
  definition), so a nontoken permanent that lost its abilities on the
  battlefield is exiled; its rulings send it to the graveyard.
- **Lich's Mirror always shuffles away a creature dying in the same check.**
  When its player would lose the game as a creature they own would be put
  into a graveyard by the same check of state-based actions, the loss is
  replaced first and the creature is shuffled into the library; its rulings
  let the creature's controller choose which happens (`lose_instead`).
- **One more energy is added after doubling, not before.** Izzet
  Generatorium's (and Winding Constrictor's) "that many plus one" applies
  after "twice that many" from the player giving the counters (Innkeeper's
  Talent), never the order the affected player would choose (CR 616.1;
  `player_energy_plus`).

### Copying

- **Copies "for each other creature the spell could target" are stacked in
  battlefield order.** Zada, Hedron Grinder, Mirrorwing Dragon and Precursor
  Golem put their copies on the stack in battlefield order, not an order the
  copier picks.
- **The creature copied by "a copy of one of them" is chosen by the engine.**
  Twilight Diviner.

### Zones and hidden information

- **A reveal land reveals the first matching card.** The player should choose
  which card in hand to reveal.
- **A search of a player's zones for cards with a name takes the engine's
  pick.** "Search their graveyard, hand, and library for any number of cards
  with that name" finds every such card (The End, Deadly Cover-Up, Invasive
  Surgery, Pick the Brain); CR 701.19b
  lets the searcher choose fewer. `exile up to 4 with chosen name from zones
  of target opponent` (Unmoored Ego, The Rise of Sozin) exiles the first four
  found, hand, then library, then graveyard; the player should choose which,
  and may choose fewer.
- **Rowan's Grim Search puts the two cards back on top in the order they
  were.** The player should choose the order, as in the other "any order"
  digs.

### Combat

- **Attack and block taxes are paid automatically.** Propaganda, Ghostly
  Prison: a declaration is offered when each attacker could be paid for at its
  cheapest target, and the cost is then paid without asking.
- **A creature put onto the battlefield attacking always attacks the player.**
  Its controller should choose the player or a planeswalker (CR 508.4). That
  it ignores "can't attack you" is the rule (CR 508.4c).
- **Kira Nerys, Firebrand: the engine picks what the entering creature
  attacks.** It takes whatever the controller's first attacker attacks; the
  ruling lets the player choose.
- **Trample over planeswalkers takes the engine's first division.** Thrasta,
  Tempest's Roar's division between the planeswalker and its controller isn't
  asked (and can't be scripted).

### Counters and tokens

- **Elspeth Conquers Death puts a +1/+1 counter on a creature planeswalker
  without asking which.** A returned permanent that is both gets the +1/+1
  counter; the player should choose +1/+1 or loyalty.
- **"Remove a counter from this creature" of any kind is picked by the
  engine.** It takes -1/-1 counters first, then kinds that don't change power
  or toughness, then the rest. The same holds for an effect's "remove X
  counters from target permanent" (Cemetery Desecrator, whose ruling lets
  its controller choose which counters, of more than one kind).

### Card faces, face-down and merged permanents

- **Mutate: the owner does not order a merged permanent's cards in a library
  or graveyard.** When a merged permanent goes to a library or graveyard its
  owner may arrange the cards (CR 730.3); the engine orders them.

### Keyword mechanics

- **The controller of a hideaway permanent can't decline to play the exiled
  card once the condition holds.**

### Choices and prompts

- **Shrouded Lore's {B} can't be paid once every card has been chosen.**
  The payment is offered only while an unchosen card remains
  (`Effect::OpponentChoosesGraveyardRepeat`); its ruling lets the player
  keep paying with nothing left to choose, which matters only to effects
  that watch mana being spent.
- **Sword-Point Diplomacy's cards are offered in library order.** The
  opponents decide whether to pay 3 life card by card from the top
  (`reveal_each_unless_life`); its ruling lets the caster choose the order
  in which the revealed cards are offered.
- **A dig by type asks which type a multi-type card counts as with numbers
  only.** Portent of Calamity and Sanar, Innovative First-Year offer "mode 1;
  mode 2" (`DecisionKind::ChooseOption`, `Mode(i)` indexing the card's types
  in `CardType` order); the options should name the types, as the color
  question does. `scenarios/unconfirmed/choices-open.scn`.
- **Untap limits ask through the "you may" decision.** Stoic Angel and Dovin
  Baan's emblem ask "You may choose not to untap" for each permanent where
  the player is choosing which one untaps. Every outcome can be reached.
  `scenarios/unconfirmed/choices-open.scn`.
- **Multiversal Passage asks for the life payment before the land type.** Its
  text chooses the type first. The result is the same.
  `scenarios/unconfirmed/choices-open.scn`.
- **A bare `pay {..}` outside `you may` is paid automatically whenever the
  player can.** The Pacts ("pay {2}{B}. If you don't, you lose the game"): the
  player is never asked (`Effect::Pay` outside `YouMay`).
- **A chosen act with one candidate takes it without asking.** The engine
  makes the pick when only one candidate exists; `any number ... chosen` with
  one candidate takes it without offering zero (Glorious Protector exiles the
  only candidate).
- **"Sacrifice any number" as a trigger's effect sacrifices every matching
  permanent.** Malevolent Witchkite: the player should choose how many and
  which.
- **"Suspect one of the other creatures" suspects the first creature of the
  batch.** `TriggeringOneOfOthers` compiles to the triggering object, not the
  player's choice. Frantic Scapegoat.
- **Innocent Traveler // Malicious Invader: the opponent can't decline the
  sacrifice.** The sacrifice is taken with no choice, so the +2/+0 branch is
  never reached and has no scenario.

## 4. Multiplayer only

Right with two players, wrong with three or more.

### Targets

- **A target "of an opponent's choice" is chosen by the next opponent in
  turn order.** The controller should choose the opponent first (Arena's
  ruling: a different opponent each activation), and that opponent the
  target. `TargetChooser::Opponent` in `Flow::Casting` asks the next player
  in the game. Evangelize, Arena, Magus of the Arena, Mausoleum Turnkey.

### Triggered abilities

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

- **"For each opponent, ..." happens once, assuming two players.** Hapatra,
  the Desert Frost, Lich's Relic, Riptide Gearhulk, Celebrate the
  Mountain-king, The Theorist, Jace Beleren.
- **"An opponent" as a recipient compiles to each opponent.** `an opponent
  gains control`, `an opponent draws` affect every opponent: right with one
  opponent; with more, the caster chooses one (Akroan Horse, Baleful Mastery,
  Wishclaw Talisman).
- **"An opponent chooses" is put to the next opponent in turn order.** The
  controller should choose which opponent: Murmurs from Beyond ("an opponent
  chooses one of them"), Tasigur, the Golden Fang, and "an opponent chooses"
  among searched cards. One target per player likewise assumes two players.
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
  Sauron's Ransom: no choice is offered, which assumes two players.

## 5. Unconfirmed

No accepted card is known to be affected, the case is untested, or the entry
is too vague to act on as written. Confirm with a scenario before fixing;
an entry that can't be reproduced should be deleted.

None open.

## 6. Card-language traps

A form that passes the gate (its rendered text matches Oracle) but compiles
to a different meaning. The cards named were written another way or left
out, so no game is affected; these matter to whoever writes a card with the
same wording. The fix is usually for the compiler to refuse the form.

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
- **`if additional cost paid` does not see an optional behold as paying the
  additional cost.** Hulk's Thunderclap: `additional cost may behold Gamma
  creature` with `if additional cost paid, destroy target ...` gates, but with
  a Gamma beheld the destroy never happens. `if beheld` works but renders "If
  a Gamma was beheld", not "If this spell's additional cost was paid".
  Unchecked report; the card is not written.
- **`count that many land sacrificed this way` counts cost sacrifices too.**
  On Genesis Device only its `land` filter keeps the Device itself out of the
  count; a card whose cost sacrifice matches the filter would count it.
- **A third `additional cost or` line on one card overwrites the second.**
  `CardDef::additional_or` holds one alternative, so `additional cost
  sacrifice creature` / `additional cost or discard 1 card` / `additional cost
  or pay 4 life` renders (and pays) only the first and last. Dusk Mangler
  ("sacrifice a creature, discard a card, or pay 4 life") is not written.
- **`cast free it` from the graveyard gates and does not work.** Thunderblade
  Charge's trigger casting itself from the graveyard without paying its mana
  cost; the card is not written.
- **A creature type chosen for a spell is chosen on resolution rather than on
  cast.** Selective Snare's type should be chosen as the spell is cast; the
  card is not in.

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

### Targets

- **`except for artifact, land, or Phyrexian` with commas excepts only the
  first.** `destroy all other permanent except for artifact, land, or
  Phyrexian` gates Match ("except for artifacts, lands, and Phyrexians") but
  destroys lands: what follows the first comma isn't excepted. Write `except for artifact or land or
  Phyrexian`, as The Argent Etchings is written. The compiler should refuse
  the comma form.
- **A target used only under `if beheld` is demanded at cast.** `if kicked`,
  gift and `if bargained` targets are optional at cast, but a target used
  only under an optional behold is not, so a spell with no legal choice for
  it can't be cast. Hulk's Thunderclap (not written) would need it.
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
  read 0 when the target is chosen. None is written.
- **`up to that much target` in a reflexive trigger after "sacrifice one or
  more" offers no targets.** Swashbuckler Extraordinaire: `sacrifice one or
  more Treasure chosen; when you do, up to that much target creature gains
  double strike` passes the gate, but after sacrificing 2 Treasures the
  reflexive trigger resolves with no targets offered and no double strike
  (`that much` after a sacrifice count seems to be 0). Unchecked report; card
  not written.
- **`its controller chooses target creature one of their opponents controls`
  gates as a target the Aura's controller chooses.** The dying creature's
  controller should choose. Necrotic Plague, not written.
- **`enchanted by aura you control` matches nothing outside a static ability's
  affected set and an attack ban.** `StatusQuals::aura_yours` (Archon of the
  Wild Rose and Eriette of the Charmed Apple use it where it works). A target
  or group with it would need the judging player passed to `status_ok`.
- **The enclosing ability's group index leaks into a reflexive ability when
  the group is its last target.** With no remap, `self.many` still holds the
  enclosing index while the reflexive's sentences compile, so a reflexive
  `target N` equal to it compiles as "the group to the end of the list" of the
  reflexive's own targets. Harmless with one reflexive target; no card known.

### Triggered abilities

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
- **"This way" and "the exiled card" read nothing in a reflexive ability that
  resolves later.** `count where ... revealed this way` is 0 (Invasion of
  Tarkir // Defiant Thundermaw) and the exiled card's mana value is 0
  (Cemetery Desecrator). Neither card is in. Any accepted card reading "this
  way" in a reflexive ability should be checked.
- **`it` in a delayed "whenever a creature blocks this turn" trigger does not
  bind to the blocking creature.** Battle Cry: `delayed this: whenever
  creature blocks this turn, it gets +0/+1 until end of turn` gates Match, but
  neither blocker nor attacker gets +0/+1. `that creature` renders differently
  and `triggering it` is rejected (no triggering object in a delayed trigger).
  Unchecked report; card not written.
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
- **`counter that creature` in a filtered `becomes targeted by opponent`
  trigger has no spell to counter.** The back-reference names nothing, so the
  counter does nothing (Diffusion Sliver, not in).
- **A granted `when this dies or is put into exile from battlefield: return it
  to hand` returns nothing from exile.** Only the dies half finds the card
  (Ashnod's Intervention, not in).
- **`Recipient::TriggerSpellCreatures` keeps creature targets only.** A
  trigger whose recipients are a spell's "artifact or creature" targets drops
  the artifacts (Vesuvan Duplimancy, not in).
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

### Replacement and prevention

- **`dealt damage by enchanted this turn` is read only by replacement
  effects and dies triggers.** Kumano's Blessing and Scythe of the Wretched
  use it there; anywhere else the condition is not judged.

### Continuous effects and characteristics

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

### Copying

- **No form makes tokens become a copy of a chosen token; `copy of that
  created token` means the token just created.** Brudiclad, Telchor Engineer:
  after `choose a token you control`, only `copy of that created token` gates
  Match for "becomes a copy of that token", but it refers to the just-created
  Myr, and with a Soldier chosen no token becomes a copy of it. `copy of
  chosen token` prints "a token you control". Not checked; card not in.
- **`create tapped token copy of that created card` after a discard creates
  nothing.** Hashaton, Scarab's Fist: `create tapped token copy of that
  created card with exceptions` (prints "that card") gates Match, but the
  {2}{U} is paid and no token copy of the just-discarded card in the graveyard
  is created. `token copy of it` prints "of it" and fails the same way. Not
  checked; card not in.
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
  block isn't linked to the card the creating ability exiled.** Hofri
  Ghostforge: the copy dies and the card stays in exile. Card not in.
- **`becomes a copy of that target 1` copies nothing once the target was
  returned to hand.** It should use last known information (CR 707.4); Absorb
  Identity, not in.

### Zones and hidden information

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
  from the graveyard.** Pyre Zombie: `if you do, return that card to your
  hand` gates Match, but the mana is paid and the card stays in the graveyard.
  The form that works prints "return this card to your hand", not "return it".
  Unchecked report.
- **A second independent `if it is creature card` re-checks a card the first
  branch already moved.** Bison Whistle: the form gates Match, but the second
  check sees the card already put onto the battlefield and moves it again
  (Appa went to the battlefield, then to hand). The card language has no
  else-if form. Unchecked report.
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

### Combat

- **`that player controls` in an attack trigger's count is the attacking
  player, not each damaged opponent.** Mjölnir, Storm Hammer: the damage dealt
  to each opponent should count the tapped creatures that opponent controls.
  The card is written `count equal theirs opponent tapped creature` instead.
- **`each other creature they control` after a player chooses a creature does
  not exclude the chosen creature.** Goblin War Cry: `target opponent chooses
  creature they control; each other creature they 1 control can't block this
  turn` passes the gate, but the chosen creature cannot block either: `other`
  is not relative to the chosen creature. Unchecked report; card not written.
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
  renders "for each land returned this way". Not checked; card not in.
- **"That created token" in a reflexive ability after a return is the returned
  card.** `ctx.created` is overwritten by the return, so the back-reference
  names the wrong object (Ratonhnhaké꞉ton, not in).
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
  in).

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
- **"Each opponent who didn't" tracks only discard and sacrifice, not putting
  a land onto the battlefield.** Kynaios and Tiro of Meletis (not in): `each
  player does you may put land card from hand onto battlefield then each
  opponent who didn't draws 1 card` gates Match, but an opponent with no land
  in hand never draws. Unchecked report.
- **"that player" outside a trigger, with no earlier target naming a player,
  means nobody.** It falls back to the triggering player, which does not exist
  there, so the effect applies to no one. The form still gates.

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
  (Blood on the Snow, not in).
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

### Wording only

The card behaves correctly; only the printed text differs from Oracle.

- **Hum of the Radix's wording is made from the plural cost-change text.** The
  card prints correctly, but other bodies using the same form may print oddly.


- **A targeted player named a second time as a subject prints "it".**
  render.rs `Ctx::subj` prints "they" only after an "If they lost life this
  turn" condition (`Ctx::players_they`); elsewhere a card writing `target N`
  for a player twice would still print "it". None in the corpus does.
- **`you control greater mana value than that target N <filter>` always prints
  "than that creature", whatever the target's noun.** `YouControlGreaterMv`.
  Right for Evil's Thrall, the only card using it.


- **`put exiled card into your hand` puts the card into its owner's hand.**
  Ugin, the Ineffable prints "your hand"; the card goes to its owner's, which
  is where the rules send it anyway.


- **`destroy each ... without fate counter, then ...` with a comma before
  `then` prints "Destroy all ... on them".** Without the comma it prints ",
  then". Render only.
- **The render rule for the `instead` return sentence ("that creature enters
  with ...") checks only its own shape.** It does not check that the sentence
  before returned the same target, so another card with that shape would print
  the phrase wrongly. Right for Vigor Mortis and Necromantic Summons.


- **Restriction keywords in a mixed keyword grant print nothing for some
  keywords.** They go through `restriction_phrase`, which returns "" for some;
  lure prints, the rest are not audited.


- **An imperative verb after an "it deals ..." clause prints without "you".**
  "and you scry 1" after a clause whose subject is "it" is a narrow render
  rule (`render.rs` clause join: only `scry` after an "it" subject; Torch the
  Tower); other imperative verbs after "it deals ..." still print without
  "you".
- **Three wordings are keyed on the shape of the text rather than the card, so
  any card with the same shape prints them.** Kai Winn's "casts ... or
  activates ..." joins any `Trigger::Either` of the two opponent triggers;
  Brazen Bluff's "That player" is any `ThatControllerOf` a "spell an opponent
  controls"; Vulcan Mind-Meld's passage is any pair of face-down
  `ExilePlayable` sentences. Render only.
- **`if player is damaged this way` prints "they" only by rewriting a leading
  "It <verb>s".** Sonic Shrieker prints correctly; a body starting otherwise
  keeps "it".
- **Distant Memories' wording is made from two narrow `have you` rules.** The
  card prints correctly, but other bodies using the same form may print oddly.

## 7. Tools and performance

The scenario runner, the converter, scripts and speed. No game result is
wrong.

### Confirmed

- **The renderer drops "permanent" from the second half of an "and/or" card
  filter.** `take any land with mana value X or less card or legendary
  permanent with mana value X or less card` prints "land and/or legendary
  cards with mana value X or less" (`card_filter_phrase` factors the shared
  mana value but loses the noninstant, nonsorcery "permanent" of the
  alternative), so Kamahl's Druidic Vow ("land and/or legendary permanent
  cards with mana value X or less") can't gate.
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
- **About 35 pedantic clippy warnings under rust 1.100.** `cargo clippy -q
  --workspace` reports `semicolon_if_nothing_returned`, `too_many_lines`,
  `match_same_arms` and others in parse.rs, render.rs, format.rs,
  decompile.rs and casting.rs that the per-crate check doesn't show.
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
- **Scenario runner: an `illegal` line with `mode N` doesn't check the mode.**
  It reports "was legal" or "mode N is not available", so a mode that can't be
  chosen can't be tested as a refusal (Captain James T. Kirk, Set Phasers to .
  . .).
- **Scenario runner: an `illegal trigger` line can't be checked when the
  trigger has no legal target.** The trigger is removed unasked before the
  line is checked.
- **Scenario runner: `battlefield` setup doesn't apply "enters with
  counters".**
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
- **Every move to or from a graveyard invalidates the characteristics cache.**
  The move `cbump`s for characteristic-defining abilities with nothing gating
  it on a graveyard reader being in play. Gating needs a reliable
  per-definition "a static reads graveyards" fact (a `hand_static`-like walk).
- **State snapshots are about 9% of a random-deck game, and most meet no
  question.** 478 of 709 snapshots in 20 random games met no question. Most
  are a Pass that resolves ("you may" abilities, `has_mid_choice` spells,
  enters-choice cards); others are two replacements sharing an event kind, and
  a mana ability asking for a color (Scuttlemutt alone about 109; choosing the
  color as a decision before activation would remove them). Narrowing
  `may_need_mid_decision`'s stack check to `stack.last()` looks right but was
  not tried. `GameObject` is still 136 bytes; boxing `ability` (32 bytes) is
  the obvious cut but touches about 130 sites, a merge hazard.
- **One card anywhere can make every action snapshot the whole state.**
  `may_need_mid_decision` reads global counts, so a single permanent or linked
  exile can turn snapshots on for every action (a linked exile once made
  `GameState::clone` 41% of a random game). A draw replacement with effects,
  `Replacement::DrawEffects` (Sages of the Anima; Tomorrow, Azami's Familiar;
  Eruth, Tormented Prophet), asks mid-event, so a game with such a card
  snapshots before every action while any replacement exists. Nothing guards
  against a new card doing the same.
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
- **Start-up takes 0.70 s, about twice what it once did.** A quarter is page
  faults and a quarter malloc, from a peak heap of 434 MB (179 MB earlier).
  The fix is a lower peak (compile each card as it is parsed), which
  `compile_order` and the by-name map stand in the way of. Rendering every
  card's Oracle text for `CardDef::oracle_text` was 14% of start-up
  instructions (lazy rendering would need the AST kept, and `link_exiles`
  reads the text); dropping the pool at exit 2.5%.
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
- **Merged branches can collide silently on free bits and table lengths.** Two
  branches can take the same bit of `DefFlags` (u64), `GameObject::marks`
  (u16), `SpendWays` or the watch bits, or each set `TurnEvent::COUNT`, the
  length of `Keyword::ALL` or `CounterKind::NAMED` to the same new value, and
  the merge is clean. Only `CastInfo` has a test. Signatures and shared walks
  collide the same way: a new effect that nests effects must be added to the
  module-level `walk` / `Effect::with_nested` in card.rs, and a new life cost
  must go through `GameState::pay_life`.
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
- **`decompile` is lossy for some forms.** Elixir of Immortality's one shuffle
  decompiles as two sentences; the `if target opponent ...` conditions and
  Coalition Victory's condition lose detail; `Filter::they_control` isn't set,
  so a card with `they N control` (Cloak and Dagger, Entwined) prints "that
  player controls"; `Effect::FixAmount` (the delayed ability with `that much`)
  and the secret-choice flag (`choose ... for this`) are lost. `decompile` is
  not used on the corpus, and the gate renders from the parsed card, so
  neither sees this.
- **`decompile` hits `unreachable!` for several conditions.**
  `EffectCond::Did` means something only inside `Effect::IfAny`; `decompile`
  of an `Instead` with it, of a `StaticCondition::TriggerIs` from a hand-built
  definition, and of `StaticCondition::DefenderMostLife` or `ThatLostLife` is
  `unreachable!`. `decompile` is unused.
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

### Not confirmed or not measured

- **Three scenario-runner limits reported while writing scenarios.** `in
  response to trigger "X"` is taken on `cast` lines only, not `activate`;
  `on oldest` / `on newest` can't be used in setup lines; and an `illegal
  choose` line uses up the decision, so a legal `choose` written after it
  for the same decision never fires.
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
