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
| 2. Wrong in a specific interaction | 171 |
| 3. The engine chooses for the player | 52 |
| 4. Multiplayer only | 13 |
| 5. Unconfirmed | 101 |
| 6. Card-language traps | 114 |
| 7. Tools and performance | 48 |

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

- **Karn's Sylex doesn't stop paying life to cycle.** "Players can't pay life
  to ... activate abilities that aren't mana abilities" stops spells and
  fetchlands but not an activation from the hand: Street Wraith still cycles
  for 2 life. `scenarios/modern/faults-open.scn`.
- **A split card in a graveyard can't be cast through a granted way.** Fire //
  Ice under Underworld Breach (escape) or with Snapcaster Mage's flashback is
  never offered, and a scenario can't name a split half in the graveyard
  (CR 709.3). `scenarios/modern/faults-open.scn`.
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

- **Only a single target can be changed.** Bolt Bend can't change the targets
  of a spell or ability with more than one.
- **The Flagbearer rule is approximated.** It forces only the last eligible
  target, a group of "any number of" targets counts as one, and a forced "up
  to one" target can't be declined.
- **`change target of <spell> to <recipient>` takes the recipient's first
  object and no player.** Captured by the Consulate's redirection can't pick
  among several objects and never retargets to a player.

### Triggered abilities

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

- **Zabaz adds nothing to the counters a modular creature enters with.** Its
  "that many plus one" applies to modular's death trigger only; modular's
  "enters with N +1/+1 counters" (CR 702.43a, 122.6) should get one more under
  Zabaz, as Hardened Scales now gives. `scenarios/modern/faults-open.scn`.
- **Etching of Kumano misses damage from a source that has left the
  battlefield.** The damaged-by-player record looks up the source object,
  which fails once it has changed zones: a creature killed by an evoked Fury
  whose sacrifice resolved first, or by a Bowmasters killed in response, goes
  to the graveyard instead of exile (CR 608.2h). Any "dealt damage this turn
  by a source you controlled" check is affected.
  `scenarios/modern/faults-open.scn`.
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

- **An Aura whose enchant restriction has a game-state condition can be put
  onto the battlefield attached illegally.** `is_legal_attachment` checks
  characteristics only, not `StatusQuals` ("enchant creature with another
  Aura"): Daybreak Coronet put onto the battlefield without being cast may
  attach to a creature with no other Aura; the state-based check then
  removes it.
- **"Until end of combat" made outside combat lasts to the end of the turn's
  next combat.**
- **A search by power or toughness ignores a characteristic-defining
  ability.** Rootless Yew does not find Enigma Drake, nor Wild Pair Maro:
  their power in the library is read as printed (CR 604.3).
  `SetBasePTSourceTest`, `WildPairTest`.
- **Nighthawk Scavenger's power outside the battlefield is 1, not 1 plus the
  count.** The printed "1+*" is read as 1 by the gate, and its `cda power plus
  1 ...` counts the 1 too (CR 604.3). No card or scenario depends on it.
- **A spell's conditional keyword is judged once, as it is cast.** Bloodbraid
  Marauder's and Molten Disaster's condition isn't re-read while the spell is
  on the stack.
- **"Don't untap during their next untap step" for a group not tied to one
  target player is fixed to the permanents present.** "Creatures and lands
  target opponent controls" (Exhaustion, Icebreaker Kraken) correctly holds
  what that player comes to control before the step (CR 611.2c,
  `GameState::untap_locks`); a group named another way ("creatures your
  opponents control") locks only the permanents there as the effect begins.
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
- **`name_unlike` compares definitions, not names, outside Rooms.** "That
  doesn't have the same name as ..." compares names only when one side is a
  Room; a face-down permanent or a copy is compared by its definition.
- **"Card types among spells you've cast this turn" reads the cast cards'
  printed types.** April O'Neil, Hacktivist: it should read the spells as they
  were on the stack. Only an effect changing a spell's types would differ.
- **"Counts as a card named X" applies to any source of that name, not only
  spells.** Pardic Firecat.

### Copying

- **Reflector Mage's ban reads the bounced object's definition.** A Clone
  copying something bans "Clone", not the copied name.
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

- **"Each player discards a card" discards one player at a time.** Liliana of
  the Veil's ruling has each player choose in turn order and then all
  discard at once (CR 101.4): a later player sees the earlier discard, and
  discard triggers are ordered by player.
- **Birthing Ritual asks for the sacrifice before the player sees the top
  seven cards.** By its text the player looks first; the engine asks whether
  to sacrifice, then reads the cards (`Effect::Dig::sac_first`), so a player
  or agent decides without the information the rules give.
- **Mill moves its cards one at a time.** A card whose own replacement
  shuffles it into the library (Nexus of Fate) changes which other cards the
  same mill takes (CR 701.17a: the cards are one event).
- **Several cards put onto the battlefield by one instruction enter one after
  another.** They trigger as one event (CR 603.6a), but a static ability or
  "enters with" effect of an earlier one applies to the later ones, and a
  wrapper with several steps for each player is one event for each step. A
  dig's `take all ... onto battlefield` does the same (Branching Timeline;
  Will Riker, First in the Field). They should enter together.
  Karn Liberated's restart puts its kept cards in the same way.
- **An `unshuffled` search still shuffles, so the library is shuffled twice.**
  `unshuffled` changes the wording only; the `shuffle` after it shuffles again
  (Peregrination, Stonehewer Giant, Verdant Crescendo), and shuffle triggers
  fire on every `shuffle_library`.
- **Cards outside the game exist only in scenarios.** `PlayerState::sideboard`
  is never filled by `Setup` from decks (sim, MCP games), so North Wind
  Avatar, Extrapolate the Impossible and Turtles Forever find nothing there
  (correct for a game without a sideboard, CR 400.11a). Determinizing for
  search leaves a sideboard as it is (known to its owner only; nothing reveals
  it to the AI).
- **Looking at a new top card while a spell is being cast is not held back.**
  The new top card should stay hidden until the cast is complete.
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
  token.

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
- **Chance for Glory's "that turn" is whichever extra turn is taken first.**
  With another extra turn queued, the loss is tied to the first extra turn
  taken, not the one Chance for Glory gave.

### Players and life

- **A long-ago draw from an empty library still loses the game.**
  `drew_from_empty_library` is cleared only by `lose_instead` (Exquisite
  Archangel), so once Platinum Angel is gone an old empty draw loses; CR
  704.5b looks only at draws since the last check.
- **The loss in an exchange of life totals bypasses `lose_life`.**
  `Effect::ExchangeLife` and `ExchangeLifeBetween` set the loser's total
  directly, so life floors and LoseLife replacements (Bloodletter of Aclazotz)
  don't see the loss; CR 701.12c says the player loses that life. "Can't
  change" does block it (CR 701.12b).
- **Controlling another player doesn't share that player's hidden
  information.** With `Effect::ControlPlayer` (CR 723) the controlled player's
  decisions are put to the controlling player (`Decision::player` is
  rewritten; `Engine::controlled_player` says whose decision it is), but the
  controller should also see the controlled player's hand and face-down
  permanents (CR 723.4).
- **An opponent's Aura can be put onto the battlefield attached to a player
  with protection from that opponent.** Absolute Virtue ("You have protection
  from each of your opponents"): the Aura falls off the player as a
  state-based action but can still be put onto the battlefield attached to
  them.

### Keyword mechanics

- **A triggered keyword granted to a creature that already has it triggers
  once, not once per instance.** Keyword sets don't count instances. A
  creature with prowess that is also given prowess triggers once (CR 702.108b;
  Sanguinary Mage with Wizard's Staff, `WizardsStaffTest`); flanking granted
  to a creature with flanking triggers once (CR 702.25b; Cavalry Master on
  Benalish Cavalry).
- **A discovered card that can't be cast as the cast begins stays in exile.**
  When its only targets are gone, the card found by discover should go to its
  owner's hand (CR 701.57a). Seen with Return the Favor.
- **A spell cast free from the hand does not rebound.**
- **Convoke records leave out some creatures and spells.** "Creatures that
  convoked it" (Venerated Loxodon) leaves out creatures with mana abilities,
  and is recorded only for spells with convoke of their own, not a granted
  one.
- **Protection from a mana value counts a stack spell's X as 0.** Mistmeadow
  Skulk's protection reads a spell with X in its cost as though X were 0.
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

- **A card name choice offers only the cards in the game.** "Choose a card
  name" lists the names, of every face, of the cards in the game; any card
  name may be chosen (CR 201.4).
- **"Choose a number" offers 0 to 20 only.**
- **"Any player may" asks from the active player on.** Some rulings start with
  the controller.
- **`x where <count> N or more` counts again as the condition is checked.**
  The Destruction of Praxis: the count is taken a second time for the
  condition instead of once.
- **"The rest" and "not chosen this way" read the resolution's last choice
  only.**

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
- **A mana ability's graveyard exile is picked by the engine.** A mana
  ability that exiles graveyard cards as a cost takes the oldest that match
  when payment activates it (`exile_for_cost`). The cards delve, escape and
  "exile N cards from your graveyard" take are the player's pick
  (`scenarios/m5/graveyard-cost-picks.scn`).
- **Behold and reveal-from-hand costs are picked by the engine.** A reveal
  cost reveals the first matching cards in hand, which matters where the
  revealed card's mana value or power is used (Living Destiny, Induce Despair,
  Disaster Radius, Charge of the Forever-Beast). Behold takes a permanent
  first; for `choose or reveal`, Monstrous Emergence's `Behold::strongest`
  takes the greatest power, as does Close Encounter's "choose a creature you
  control or a warped creature card you own in exile". A player choice needs
  `choose_cost_picks` and a mid-decision snapshot.
- **A tap-cost pick is not always offered.** For "tap N untapped <filter> you
  control" (Worf, Honor-Bound Warrior) `choose_tap_picks` offers the pick only
  if the mana can still be paid, and with more than twelve candidates the
  engine's own pick is used.
- **Forage as a cost is picked by the engine.** It exiles the three oldest
  graveyard cards, else sacrifices a Food, also as a spell's added cost; the
  player should choose which way and which cards.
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
- **"Sacrifice any number of creatures" as a cost offers the number and the
  first creature only.** Vicious Betrayal: the caster should choose each
  creature.
- **"Pay {0} for the first equip each turn" is always taken.** Kíli: the
  player may choose to pay the normal cost.
- **A processor's cost picks the exiled card for the player.** "Put a card an
  opponent owns from exile into that player's graveyard" (Oracle of Dust)
  takes the longest exiled.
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
- **Fabrication Foundry's exile stops picking once the total is made.** "Exile
  one or more other artifacts you control with total mana value X" never adds
  an artifact with mana value 0 to the exiled set; the rules allow it, and it
  changes only what is exiled.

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
  Chief, Temple of Cyclical Time); "Tap three untapped Elves you control: Add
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
  with that name" finds every such card (The End, Deadly Cover-Up); CR 701.19b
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
  or toughness, then the rest.

### Card faces, face-down and merged permanents

- **Mutate: the owner does not order a merged permanent's cards in a library
  or graveyard.** When a merged permanent goes to a library or graveyard its
  owner may arrange the cards (CR 730.3); the engine orders them.

### Keyword mechanics

- **Craft's materials are picked by the engine whenever a graveyard card will
  do.** Graveyard first, and for "one or more" every other matching graveyard
  card and never more permanents (Saheeli's Lattice, Sunbird Standard). Among
  permanents the player chooses each.
- **The cards collected as evidence are picked by the engine.** As a cost,
  including a ward cost, the engine picks the cards; "collect evidence X" as
  an effect (`COLLECT_EVIDENCE_X`, a `u32::MAX` sentinel) takes X from the
  ChooseX decision's default, the most. The player should choose.
- **The creature blighted as a cost is picked by the engine.** This includes
  blight paid as a ward cost; the player should choose the creature.
- **The controller of a hideaway permanent can't decline to play the exiled
  card once the condition holds.**

### Choices and prompts

- **Proliferate picks the permanents and players itself.** It adds to the
  controller's +1/+1 counters and opponents' -1/-1 counters; the player
  should choose any number of permanents and players with counters (CR
  701.34a). Yawgmoth, Thran Physician.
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

### Triggered abilities

- **"When one or more of your opponents are dealt combat damage" names only
  the first opponent as its triggering player.** `OpponentsDealtCombatDamage`
  joins all combat damage dealt at once as one batch (`join_batch`): with
  several opponents dealt damage in one step it triggers once, as written, but
  its triggering player is the first opponent only. Fblthp, Impossibly Lost.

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
- **"Then choose an opponent" takes the one opponent.** Memories Returning: no
  choice is offered, which assumes two players.

## 5. Unconfirmed

No accepted card is known to be affected, the case is untested, or the entry
is too vague to act on as written. Confirm with a scenario before fixing;
an entry that can't be reproduced should be deleted.

### Casting and costs

- **A cast spell's record misses some changes to the spell.**
  `casts_this_turn`, `cast_as`: the record is refreshed as the spell leaves
  the stack through `move_object_now` only. "Another" for the permanent a
  spell became has no link to the spell's record and is judged by its printed
  values with a Leyline's types. No corpus card reaches it.
- **`CantCastFrom` and `CantCastBy` judge the whole card's printed
  characteristics, not the face being cast.** An Adventure or split half cast
  from exile under Soulless Jailer. No test card.
- **The offer for "costs {1} less for each creature tapped this way" may come
  with no payable X.** It counts every untapped creature as tappable without
  checking that the mana stays payable; X options are then checked exactly, so
  when the creatures are the mana sources the offer can have no payable X. No
  card known to hit it in play.
- **"You may cast <filter> spells from among them" judges the exiled card.**
  The filter reads the card's characteristics in exile, not the spell's; to
  check against the rulings.
- **A "once each turn" linked permission is used up by a cast made under an
  impulse permission.** Maralen's `linked_once_use` looks only at the linked
  permissions of the card's sources: a card both linked to such a source and
  playable by an impulse permission (`PlayableExile`) would use up the
  once-each-turn permission even when cast by the impulse one. No corpus card
  does both.
- **"Each land played this way enters tapped" is honoured only for a land
  played from exile.** `CastRider::land_tapped` is read only when the land is
  played from exile (put onto the battlefield with `Enter::tapped`, a
  replacement-free "enters tapped"); a permission over a graveyard card with
  the same rider would not tap it. Lightstall Inquisitor is right; no card
  needs the graveyard case yet.
- **A cast rider that adds a subtype without a finality counter drops the
  subtype.** "Is a Vampire in addition to its other types" is applied only on
  the path that puts a finality counter (Tarrian's Journal // The Tomb of
  Aclazotz always has both), so a rider with a subtype and no finality would
  lose the type.
- **A third "This spell costs ... less to cast if ..." line on one card would
  overwrite the second.** `CardDef::cond_cost2`. No card known.
- **`buyback sacrifice 3 Island` is refused, so a buyback cost of several
  permanents cannot be written.** The compiler refuses it; `buyback sacrifice
  land` (one permanent) works. Walk the Aeons.
- **`blight X` as a spell's additional cost always prints and enforces its
  cap.** "X can't be greater than the greatest toughness among creatures you
  control" is always applied (right for Soul Immolation); an uncapped "blight
  X" would need a flag.
- **Carth the Lion's extra loyalty counter is put on before the rest of the
  cost.** An approximation to check against the rulings.
- **Inferno Trap judges a source as a creature when it first dealt damage.** A
  source that became or stopped being a creature between two damage events is
  judged at the first; to check against the rulings.
- **A modal spell cast while another spell resolves has no scenario.** The
  Caretaker's or Captain Sisko's free casts face the modal spell's dilemma as
  any cast does; untested.

### Mana and payment

- **The Phyrexian life bans (Platinum Emperion, Karn's Sylex) apply in
  `payable` only.** Other callers of the payment planner that pass a life
  total could still pay a Phyrexian symbol with life; tested on spells, not
  on activated abilities.
- **Damping Sphere's {C} keeps the restriction of the mana it replaced.**
  Eldrazi Temple under the Sphere makes one {C} still spendable only on
  colorless Eldrazi. No ruling settles it.
- **Cost changes to mana abilities with a mana cost apply only where the
  payment planner uses them.** Not audited.
- **"One mana of any type" offers colors only when a color is possible.**
  Reflecting Pool.

### Targets

- **`all Aura attached to target 1` after `any number of target creature`
  takes only the first target's Auras.** Silence the Believers: it prints "and
  all Auras attached to them" but exiles only the Auras on the first target.
  Its scenario (`scenarios/agents/silence-the-believers.scn`) puts an Aura on
  the first target only. The card is now in the corpus written this way; not
  rechecked.
- **A target used only under an "if additional cost paid" condition is
  demanded at cast.** Hulk's Thunderclap: the conditional third target must be
  chosen even when the cost is not paid, so the spell is uncastable with no
  noncreature artifact or enchantment in play. Unchecked report; card not
  written.
- **"Choose new targets" doesn't refuse a change that makes a kept target
  illegal.** CR 115.7d. No corpus card known.
- **"Can't be the target of spells" counts anything on the stack that isn't an
  ability as a spell.** No corpus card uses it yet.
- **A variable target group is assumed to come last, and two cases are not
  handled.** A group written first is compiled last (`TargetMap::group`), with
  an optional target joined to it as one subject moving with it
  (`TargetMap::ups`). Not handled: two groups in one ability, and a group with
  a plain (non-optional) target joined to it as one subject. No accepted card
  known.

### Triggered abilities

- **Ward abilities are recognized by shape, so a non-ward trigger worded like
  ward is treated as ward.** `triggers.rs` `is_ward` takes any "becomes the
  target of a spell or ability an opponent controls" trigger whose only effect
  is "counter it unless ... pays/sacrifices", so under Nowhere to Run such a
  trigger (Frost Titan's) would also stop triggering. Frost Titan is now in
  the corpus with a trigger of that shape; the pairing has not been run.
- **A leaves-the-battlefield trigger granted by a permanent that leaves at the
  same time may be missed.** The pre-check looks at the departing object's own
  grants, not at grants that left with it. Not reproduced with an Aura
  granting its own creature a dies trigger
  (`scenarios/m5/granted-leaves-together.scn`); a permanent granting a leaves
  trigger to other permanents is untested (no corpus card).
- **Hushbringer suppresses a dying card's own "put into a graveyard from
  anywhere" trigger.** `trigger never permanent when creature enters or dies`
  suppresses every trigger of the dying event (dies, leaves-the-battlefield,
  "put into a graveyard from the battlefield"); its rulings let a "put into a
  graveyard from anywhere" ability of the dying card itself still trigger. No
  corpus card combines them.
- **"It" in a reflexive trigger on a token may read the wrong object.** It may
  read the token where the text means the triggering object.
- **Early template-author cards may read "it" as the source where the text
  means another object.** Cards written by the template author before the
  back-reference rules were settled; not audited.
- **A reflexive ability after an attach is given the host as its object.**
  `Effect::Reflexive` gives the reflexive ability the last permanent the
  resolution attached something to (`ThisWayLog::attached`) when it created
  nothing. The existing cards with an attach before "when you do" (the
  Equipment "attach it ... When you do, equipped creature fights", Curse of
  the Werefox) don't read the object; check a future card reading `that
  creature` there.
- **A trigger's object filter with a count bound restricts only in a cast
  trigger.** A filter such as "with mana value equal to this creature's power"
  is filled in a cast trigger; other trigger kinds don't fill the bound. None
  known in the corpus.
- **Phytotitan's "their next upkeep" is untested for a stolen Phytotitan.**
  The engine uses the card owner's upkeep.
- **A mulligan's shuffle fires shuffle triggers.** Shuffle triggers fire on
  every `shuffle_library`, a mulligan's too; no card is on the battlefield
  then, so nothing is known to be affected.

### Replacement and prevention

- **A kicked `instead` over a divided prevention reportedly loses the
  division.** Pollen Remedy (not written): unkicked each target gets the full
  shield, kicked the player's damage is not prevented. An unchecked report,
  not reproduced.
- **Mill and "one or more" draw replacements see only `mill` and `draw_n`.**
  The Water Crystal, Quantum Riddler: other draw paths are not audited.
  Mulligan draws don't use `draw_n`, but no permanent exists to see them.
- **The mid-decision snapshot gate misses regeneration and the first shield
  counter.** `may_need_mid_decision`: `Effect::Regenerate` is not in
  `Effect::asks`, so a resolution that makes a regeneration shield and then
  destroys that permanent, with another destruction replacement on it, would
  ask without a snapshot. `shield_counters` turns on only once a shield
  counter is in the game, so a resolution that puts the first one and then
  deals damage or destroys, with another such replacement in play, would too.
  No corpus card reaches it.
- **The gate for judging an entering permanent as it would exist is too
  narrow.** `entering_characteristics` (CR 614.12): the gate counts
  battlefield permanents with a layer 4 or 5 static, not emblems or stored
  effects, and not ability- or power-changing statics. A permanent put onto
  the battlefield earlier by the same instruction is left out only during a
  resolution, and only as a source of effects. No corpus card reaches it.
- **An "As this enters, choose ..." choice is unseen by other replacements
  that read it as the permanent enters.** The permanent's own "enters with a
  counter for each ... of the chosen type" replacement asks first and the zone
  change reuses the answer (`GameState::entering_chosen`; Banner of Kinship is
  right); another replacement reading the choice as the permanent enters (none
  known) would still see none.
- **A one-kind "plus one" counter replacement adds one to every kind.** Only
  doubling is limited to its kind; a permanent entering with several kinds
  gets one more of each. No card has a one-kind "that many plus one".
- **"Wasn't cast" is judged by the zone the card enters from.**
  `Replaces::EntersUncast` (Containment Priest, Hallowed Moonlight,
  Mistcaller) would miss a card put onto the battlefield from the stack
  without being cast. No such case is known.
- **Wilt-Leaf Liege's discard replacement is not offered as a choice beside
  madness.** The Liege has no madness, so nothing is affected unless it is
  granted.

### Continuous effects and characteristics

- **Card types off the battlefield are read through `GameState::card_types`
  in the places found.** Grist, the Hunger Tide is a 1/1 Insect creature off
  the battlefield; a rule that reads a card's printed subtypes or power
  directly from its definition would still miss that. Not swept.
- **A Theros God that loses all abilities probably becomes a creature.** Under
  Humility or Dress Down: its "isn't a creature" static is an ordinary static
  ability, though the rulings keep it applying (CR 613.8). Not tested.
- **An ability that applies to a player doesn't work when a static ability
  grants it.** It works when an effect grants it (Nog, Ambitious Cadet).
- **"Same name" filters compare definitions, not names.** `SameWhat::Name`:
  two permanents an effect named the same (two Humble Merchants) don't share a
  name, and a set name equal to a real card's doesn't match that card's
  "named" filter. The legend rule and the log use the set name. No card known
  to care. `SearchNameExileTests`, `RoomCardTest.testNameMatchOnStack`.
- **A filter's count bound (`status.bound`) is ignored where an `ObjFilter` is
  matched outside `chosen_filter`.** `Effect::IfCard`,
  `choose_copy_on_entering` and choose-group candidates honour it; other
  places, such as static conditions (`StaticCond::YouControl`), still ignore
  the bound. Needs a sweep; no card named.
- **Granted spell keywords read the spell's printed types.** "Instant and
  sorcery spells you control have lifelink" judges the printed types, not the
  spell's current ones. No corpus card known.
- **`it is <types> ... and loses other card types` keeps Land.** The form uses
  `BecomeTypes`, which keeps the Land type: a returned Dryad Arbor stays a
  land. No test card.
- **`AttachOnly` isn't handled for Auras.** The restriction on what a
  permanent may be attached to covers Equipment only.
- **`attached to your creature` outside the layers compares controllers.** It
  compares the host's and the attachment's controllers rather than the
  controller of the effect; to check against the rulings.
- **"Until your next end step" on a play permission given to another player
  ends on the holder's end step.** With `impulse ... by <who>`,
  `PlayUntil::YourNextEndStep` ends at the end step of the permission's holder
  (`PlayableExile::player`), not of the effect's controller. No card combines
  the two yet.
- **Some hand, exile and library conditions don't bump the static cache.**
  `StaticCondition::NoCardInHand`, `EachHandEmpty` and a hand condition nested
  in and/or/not are not in `hand_reader`; a static granted by another
  permanent that reads exile or a library doesn't set `EXILE_STATIC` or
  `LIBRARY_STATIC`. No corpus card reaches it.
- **`name_of` can cache stale characteristics once a renaming effect has been
  in the game.** After a renaming or "is legendary" effect
  (`GameState::renamed`, sticky) `name_of` reads characteristics; a caller
  asking a name between a change and its `cbump` caches stale ones. The debug
  build's stale-cache check catches it.
- **Graveyard cards with a static take printed characteristics.** A copy
  effect or "lose all abilities" applying in the graveyard wouldn't reach a
  card like Wonder; no case is known.
- **`those creatures` after a count re-reads the group as the effect happens,
  not the objects counted.** Right unless something between the count and the
  effect changes which creatures match; nothing can within Inspiring Call.
- **`Duration::WhileCounter` begins on a permanent that never got the
  counter.** When the permanent can't have counters, the effect still begins
  and lasts until the next state-based pass ends it. Nothing can act in
  between.

### Copying

- **"Named" filters match the copied card's name on a copy that keeps its own
  name.** A copy made with `except { named this }` is named correctly by
  `GameState::obj_name`, but `ObjFilter::named` compares the copied
  definition. No card known to care.

### Zones and hidden information

- **Aven Mindcensor limits only the searches known to the engine.**
  `Effect::Search`, Signal the Clans and the name searches (Surgical
  Extraction) see the top four; another effect that searches a library
  some other way would see all of it. None known.
- **`cast free exiled card by owner` with several owners is untested.** Each
  owner is offered their own cards, one owner after another; only Spell
  Queller (one card) uses it.
- **`exiles top <count>` counts once for each exiling player.** The count
  reads that player as the acting player (as `mill` does), for Ulamog, the
  Defiler's "the top half of their library". A count in such a line that
  reads the acting player for something else would change meaning; none is
  known.
- **"Exile a creature you control" as an activation cost links nothing to the
  source.** The Soul Stone: the exiled card is not linked to the permanent
  whose cost exiled it.
- **A mana value after the last side of an `or` filter bounds every side, and
  the corpus cards it changed are unchecked.** "creature or Vehicle card with
  mana value 2 or less" shares the bound with the earlier sides (unless the
  side after `or` has its own article). Corpus cards with that shape changed
  meaning to what they say; none but Thunderous Velocipede was checked by
  scenario.
- **Cards with "it" or "that card" after a random discard changed meaning.** A
  random discard names its card (`Effect::DiscardRandom`), so a following
  "it"/"that card" refers to the discarded card. No scenario failed; the
  corpus was not swept.
- **`ObjFilter::matches` doesn't read a filter's mana value.**
  `Replaces::OthersEnter` checks each side of the filter by the card's mana
  cost itself; other callers with a `mana_value` filter on a card not on the
  battlefield may have the same gap (not audited).
- **A search that puts a card onto the battlefield attached attaches after it
  enters.** Runed Crown's search; untested for lack of a Rune card.
- **"Exiled with" links whatever its ability moves to exile.** A card exiled
  by a replacement effect (Rest in Peace) while the ability resolves is linked
  to the permanent too. No card known to care.
- **"A card exiled with this" copies every linked card.** Right while one card
  is linked.
- **`ExileTop` links its cards on any definition with `links_exile`.** Only
  Ugin, the Ineffable has one, so nothing is known to be affected.
- **Under "Players can't draw cards" a draw is skipped silently.** An effect
  that counts "cards drawn this way" counts 0. No card known to combine them.
- **Destroying several groups at once is ordered, not simultaneous.** "All
  permanents attached to creatures" is destroyed first so the Equipment is
  found; other combinations may still miss objects.
- **Only a secret choice of a creature type is hidden from other players.**
  "secretly choose" (A Killer Among Us) marks the permanent
  `OBJ_SECRET_CHOICE` and `GameState::determinize` redraws another player's
  secret choice from among the options, but only for
  `ChoiceKind::CreatureTypeIn`: a secret choice of another kind would be
  visible to every player. No other kind is chosen secretly in the corpus.
- **Sideboard objects exist only when made at game setup.** They are made only
  when the pool has The Holodeck (`CardPool::outside_play`); an effect adding
  a card to a sideboard mid-game would need to make its object.
- **`CastInfo::from_battlefield` is set only on a move to a graveyard.** It
  also stops reading "this turn" if the card's timestamp changes there.
- **`TurnEvent::ToGraveyard` is logged by the graveyard's owner.** Conditions
  that count cards put into a graveyard by controller were not rechecked.
- **Reveal-until digs don't count for "cards revealed this way".** `dig N
  until`. No card asks.
- **A dig's "instead" sentence is placed by string search.** `dig_alt_clause`:
  a base text with neither ". " nor "the rest" would print the sentence last.
  None known.
- **`ForEachMovedController` renders its sentence by a word rewrite tested
  only for `create`.** It puts the first word in the third person and "your"
  as "their".

### Combat

- **A noncreature artifact animated after attackers are declared is reportedly
  not offered a block.** Foriysian Totem, Guardian Idol, animated in the
  declare attackers step; animated at the beginning of combat it is offered
  one. An unchecked report that was not reproduced.
- **"Assign as though it weren't blocked" is offered to the banding player.**
  A creature with `Keyword::AssignsAsUnblocked` blocked by a creature with
  banding: the engine asks `damage_assigner`, the banding player, for the
  whole division, so that option is theirs too. Not tested against the
  rulings.
- **Maximum Carnage's chapter I makes each creature goaded.** "Until your next
  turn, each creature attacks each combat if able and attacks a player other
  than you if able" compiles to goading each creature (`goad spelled`), so the
  creatures count as goaded for anything that reads goaded. Nothing in the
  corpus reads it beyond goad's own rules.

### Counters and tokens

- **A counter move asks its questions unevenly.** `move 1 counter from <a>
  onto <b>` of any kind asks the kind only when the source has two or more
  kinds, and a move of `count` above 1 asks once per counter.
- **Counters given to players are numbers, not proposed events.** Poison and
  energy are scaled only by "put twice that many" on a permanent or player
  (`CountersBy::YouOrPlayers`, by `player_counter_factor`; Innkeeper's
  Talent); a "that many plus one" for players, or "if one or more counters
  would be put on a player" by anyone, is not supported.
- **A group of `other` tokens excludes every token the resolution created, not
  only the one the sentence names.** `group_into`: "Create two tokens. Then
  exile all other tokens" would keep both created tokens. No card known.

### Card faces, face-down and merged permanents

- **"Enters as a copy" is not offered for a modal double-faced card's land
  face, and "enters tapped as a copy" would enter untapped.** A land face
  played as a land is not offered the copy; a permanent spell with "enters
  tapped as a copy" would enter untapped. No such card known.
- **"Cards that have an Adventure" reads a face-down exiled card's printed
  layout.** No corpus card known.
- **A morph or disguise cost with both {X} and a discard or return part asks
  only for X.** No printed card has both.
- **`as this transforms: <effects>` applies its effects with no snapshot
  check.** An effect there that asks a question would be a mid-event decision
  `may_need_mid_decision` doesn't know about. The only card (Sephiroth's Super
  Nova) makes an emblem, which asks nothing; a compile check rejecting asking
  effects there would close it.
- **King T'Challa is written `transform this` on a `modal_dfc` card and the
  transform is untested.** Its scenario tests only the draw trigger.
- **The Legend of Yangchen, chapter I: two players may choose the same
  permanent.** It is exiled once; no ruling found either way.
- **The Legend of Yangchen, chapter I on another player's turn has no
  scenario.** The choice starts with the controller, not the active player;
  untested.
- **A copy of a mutating spell is untested.**

### Keyword mechanics

- **Emrakul, the World Anew's protection from permanents cast this turn is
  checked in four places** (targeting, blocking, damage, attachment). A Role
  or other effect reaching it another way would not be stopped.
- **A granted foretell's cost is always the mana cost less {2}.**
- **A player's protection from a color does not stop an Aura of that color
  enchanting the player.** Seht's Tiger stops targeting and damage but not a
  Curse (CR 702.16c). No card in the corpus combines them.
- **Protection from a chosen creature type cannot be written.** `protection
  from creature of chosen type` is refused by the compiler; `protection from
  Bear` (a fixed type) works. Riders of Gavony.
- **`with level up` is judged by the ability's shape.** A filter for cards
  with level up looks at the form of the ability, not a keyword; not checked.

### Choices and prompts

- **A dig by type asks which type a multi-type card counts as with numbers
  only.** The question for a card of several types (`Effect::Dig::per`, Sanar,
  Innovative First-Year) is `DecisionKind::ChooseOption { def }` with
  `Mode(i)` options indexing the card's open types in `CardType` order; a
  decision kind naming the types is needed.
- **Untap limits ask through the "you may" decision.** Stoic Angel and Dovin
  Baan's emblem ask "You may choose not to untap" where the player is choosing
  which permanents untap.
- **`put hand on bottom of library` asks once per card.** The order is asked
  one card at a time rather than in one decision.
- **Agonizing Memories' "in any order" is the order of choice.** The cards go
  on top of the library in the order they were picked, with no separate
  ordering question.
- **Multiversal Passage asks for the life payment before the land type.** Its
  text chooses the type first. The result is the same.
  `MultiversalPassageTest.testMultiversalPassage`.
- **An unscripted dig by type or color always takes a card of every open
  kind.** For `Effect::Dig::per` the engine's first option is a card, never
  `Done`, so a random agent takes one card of each kind (legal, but for Sanar,
  Innovative First-Year always the most cards exiled).
- **Several early mechanics have the engine choose where the player should.**
  No mechanic is named; too vague to act on as written.

## 6. Card-language traps

A form that passes the gate (its rendered text matches Oracle) but compiles
to a different meaning. The cards named were written another way or left
out, so no game is affected; these matter to whoever writes a card with the
same wording. The fix is usually for the compiler to refuse the form.

### Casting and costs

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
- **Casting a card from a revealed hand gates and does not work.** Mindclaw
  Shaman's cast of a card from the opponent's revealed hand; the card is not
  written.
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
  Jetmir's Fixer does (`cards/j/jetmir-s-fixer.card`); Forsworn Paladin is not
  written.
- **`add X mana any combination count where total power attacking creature`
  adds no or too little mana.** Klauth, Unrivaled Ancient: `keep mana add X
  mana any combination count where total power attacking creature only to cast
  spells` gates Match, but with two attackers of total power 6 nothing is
  castable. `count equal total power attacking creature` adds the right mana
  but renders "add mana in any combination of colors equal to the total power
  of attacking creatures", not "add X mana ... where X is the total power
  ...". Not confirmed; the card is not written.

### Targets

- **`target player owns` is judged in an effect's group and a count only.**
  `that_owns` (Hurkyl's Recall, which is in and uses it in the working place)
  is ignored by other readers: greatest-power counts and chosen acts compare
  controllers instead of owners.
- **A group filtered by `those players control` matches every player's
  permanents.** `ThatPlayer::Targets` is honoured by `CountExpr::Permanents`
  only; for a group (`each creature those players control`) `that_player_in`
  returns no restriction. No card known.
- **`with disturb` in `Spirit or creature with disturb or enchantment` seems
  to bind to the whole union.** The quality should restrict the creature
  alternative only (Thraben Exorcism, not in).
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

- **`replace you draw ...: effects { draw 2 ... }` applies to its own draws
  and overflows the stack.** A replacement must not apply again to the event
  it produced (CR 614.5). Blood Scrivener, not written.
- **`dealt damage by enchanted this turn` is read only by replacement
  effects.** Kumano's Blessing uses it there; anywhere else the condition is
  not judged.

### Continuous effects and characteristics

- **`this gains ability { ... } indefinitely` in a `when you cast this`
  trigger gives the spell the ability; the permanent it becomes doesn't have
  it.** Thief of Existence (not written).
- **`StatusQuals::attacking_you` and `damaged_you` don't restrict outside
  targets, effect groups and a static condition's count.** In a static
  ability's affected set or a trigger's subject they match without the
  restriction. No card uses them there yet.
- **`<each player> gains control of <group>` without `they own` gives every
  object to the first player.** `GiveControl` takes one player. No card.
- **`you control N unowned permanent` in a static ability isn't judged by
  owner in the layers' count.** No card uses it.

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
- **"The revealed card" after `reveals top card` reads a reveal cost's card.**
  It should name the card the effect just revealed, not one revealed as a cost
  (Cerebral Eruption).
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

### Card faces, face-down and merged permanents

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

- **The scenario runner can't decline a cast of a card exiled during the same
  resolution** (cascade and other "exile until" effects using
  `offer_exile_cast_by`): it looks the card up in the state before the
  action, where it doesn't exist yet. Tibalt's Trickery names the card as it
  was in the library; the others don't.
- **`illegal ... trigger "X" targeting player B` fails instead of passing**
  for a divided "any number of targets" ability (Fury) or when two triggers
  wait together (an evoked Subtlety).
- **About 35 pedantic clippy warnings under rust 1.100.** `cargo clippy -q
  --workspace` reports `semicolon_if_nothing_returned`, `too_many_lines`,
  `match_same_arms` and others in parse.rs, render.rs, format.rs,
  decompile.rs and casting.rs that the per-crate check doesn't show.
- **Drivers read the controlling player's zones for a controlled player's
  decision.** Under `Effect::ControlPlayer`, drivers that look up objects by
  `Decision::player` (the scenario runner outside `attack`, the MCP server,
  the AI's own view) read the controlling player's zones, not those of the
  player named by `Engine::controlled_player`.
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

### Not confirmed or not measured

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
