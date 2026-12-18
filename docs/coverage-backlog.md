# Coverage backlog

Cards that have no card file yet, grouped by the feature each one waits
for. This is a backlog for choosing what to build next, not a bug list:
open faults are in `KNOWN-ISSUES.md`.

- Each entry is one thing the engine or card language would have to learn.
  The number in brackets is how many of its cards still have no file; within
  a section the entries with the most cards come first.
- *(wording)* marks an entry where the card can be expressed and would
  behave correctly, but the renderer's text differs from Oracle, so the gate
  rejects it. *(fault)* marks a report of a wrong result.
- A card that waits on two features is listed under each. About 1808
  distinct cards are named.
- Some entries are families of one-card variants ("one-off cost parts"), with
  the variant in parentheses after each card. Their counts overstate what any
  single change would unblock.
- When a card gets a file, delete it from its entry; delete an entry when its
  last card is gone. Add what a wave's agents report missing under the
  feature, not under the wave.

| Section | Entries | Cards |
|---|---|---|
| Casting and costs | 37 | 230 |
| Mana and payment | 19 | 41 |
| Targets and filters | 39 | 162 |
| Triggered abilities | 62 | 248 |
| Replacement and prevention | 24 | 105 |
| Continuous effects and characteristics | 50 | 127 |
| Copying | 21 | 55 |
| Zones, digs and searches | 77 | 296 |
| Combat | 38 | 106 |
| Counters and tokens | 23 | 90 |
| Card faces, face-down and merged permanents | 17 | 27 |
| Turn structure | 15 | 29 |
| Players, life and multiplayer | 33 | 123 |
| Keyword mechanics | 42 | 144 |
| Choices and randomness | 34 | 116 |
| Counts, conditions and one-off effects | 25 | 141 |
| Wording families and the rest | 22 | 172 |

## The features with the most cards waiting

1. Digs, searches and reveals over another player's library, or performed by another player (33; zones, digs and searches)
2. One-off cost parts, each needing a cost form of its own (31; casting and costs)
3. Triggers on keyword actions and events that have no trigger (24; triggered abilities)
4. Cost changes by a count, a target or a property the cost modifier can't take (24; casting and costs)
5. Zone-move triggers with zones or filters the trigger can't name (20; triggered abilities)
6. Counts and amounts the language lacks, one per card (20; counts, conditions and one-off effects)
7. A trigger on a player attacking, or on a creature attacking one of your opponents (19; triggered abilities)
8. Random choices (19; choices and randomness)
9. Another player making the choice an effect needs (19; choices and randomness)
10. Sharing a creature type, color, card type or permanent type with a non-target object (18; targets and filters)
11. Damage triggers with a filter on the source, the recipient or the batch (17; triggered abilities)
12. One-off trigger events and conditions (17; triggered abilities)
13. Free or {1} casts with filters (17; casting and costs)
14. Energy as a variable payment or gain (17; casting and costs)
15. A dig or search taking one card per kind, cards under several filters, or sending the found cards to several destinations (17; zones, digs and searches)
16. Counter kinds the card language lacks (17; counters and tokens)
17. Counters of any kind moved, chosen, copied or counted by kind (17; counters and tokens)
18. Keywords granted to spells as they are cast or to the next spell (17; keyword mechanics)
19. Casting or playing other players' cards (16; casting and costs)
20. A filter that reads an earlier card's characteristics (15; counts, conditions and one-off effects)
21. Keyword costs that are not mana (15; casting and costs)
22. Graveyard returns of new shapes (15; zones, digs and searches)
23. Commanders and the command zone (15; players, life and multiplayer)
24. Counts of this turn's tallies (14; counts, conditions and one-off effects)
25. "The same name as" an object that isn't the source (14; targets and filters)

## Casting and costs

- **One-off cost parts, each needing a cost form of its own.** [31] Cost
  components the language lacks; the variant is given after the card where the
  backlog names it. Cards: Mossbridge Troll (tap any number of untapped
  creatures with total power N or greater); Nivmagus Elemental (exile a spell
  from the stack); Void Maw (put a card exiled with this into a graveyard);
  Heart of Kiran (crew paid with loyalty counters); Leviathan (an attack cost
  of two Islands); Hipparion (a block tax by power); Seasoned Tactician (exile
  the top N cards); Captain America, First Avenger (unattach an Equipment);
  Hidden Retreat (a hand card put on top); Tidal Control ("2 life or {2}");
  Shelob, Dread Weaver (a card exiled with this); Caller of the Hunt (choose a
  creature type); Dusk Mangler (a three-way additional cost); Scrap Welder
  ("sacrifice an artifact with mana value X", X then bounding a later "less
  than X"); Magewright's Stone ({T} in an activated cost); Blood Funnel (a
  counter "unless you sacrifice a creature"); Springheart Nantuko (a payment
  allowed only while this is attached, with "if you didn't create a token this
  way"); Bloodthirsty Adversary (a repeated payment); The Book of Vile
  Darkness; Rakdos Riteknife; Weight of Conscience; Thelon of Havenwood; Back
  from the Brink; Corpseweft; Emrakul's Evangel; Detective's Phoenix; Nimble
  Hobbit; Remorseless Punishment; Killing Wave; Emrakul, the World Anew;
  Devouring Greed.
- **Cost changes by a count, a target or a property the cost modifier can't
  take.** [24] A reduction or increase whose amount or whose filter has no
  form. Variants with no card named: a reduction by a power or other count on
  one spell; "pay {0} for the first equip or exile cast each turn". Cards:
  Cavern-Hoard Dragon (the greatest number of artifacts an opponent controls);
  Korvold, Gleeful Glutton (card types among permanents sacrificed this turn);
  Own the Day (opponents attacked this turn); Strong Back ("that target
  enchanted creature"); Lullmage's Domination (a target's controller's
  graveyard); Cemetery Prowler (card types shared with exiled cards); Seal of
  the Guildpact (per chosen color); Game Over (any player at half life);
  Fluctuator (cycling costs); Loreseeker's Stone (per card in hand, on an
  activation); Mistform Warchief (sharing a creature type); Locket of
  Yesterdays (per same-name card in your graveyard); Shadow of Mortality (the
  gap to the starting life total); Embalmer's Tools (activated abilities of
  graveyard cards); Kopala, Warden of Waves (spells and abilities that target
  a Merfolk you control cost more); Vine Gecko (kicked spells); Nahiri, Storm
  of Stone (an equip reduction joined to another static); Tezzeret, Betrayer
  of Flesh (the first activated ability each turn); Kentaro, the Smiling Cat
  (by the spell's mana value); Thick-Skinned Goblin (echo costs replaced);
  Chorus of the Conclave; Qasali Ambusher; Ward of Bones; Damping Sphere.
- **Free or {1} casts with filters.** [17] A cast without paying the mana
  cost, or for a fixed alternative cost, with a filter or limit the permission
  lacks. Variant with no card named: free casts from exile with a mana-value
  cap. Cards: Invoke Calamity; Finale of Promise; Kaya the Inexorable; Jadzi,
  Oracle of Arcavios // Journey to the Oracle (a card revealed from the
  library cast for {1}); Ziatora's Envoy; Serra Paragon; One with the
  Multiverse (one free cast "once each turn"); Chandra, Pyromaster; Garth
  One-Eye; Master of Predicaments; Spark of Creativity; Panglacial Wurm;
  Kethis, the Hidden Hand; Viral Spawning; Mavinda, Students' Advocate; Baral
  and Kari Zev (a card of lesser mana value that shares a card type with the
  triggering spell); Temporal Aperture (free casts for the rest of the turn).
- **Energy as a variable payment or gain.** [17] Paying or getting an amount
  of {E} that is X, a count or another computed number, including "pay any
  amount of {E}" with the amount used by the effect. Cards: Pia Nalaar, Chief
  Mechanic; Satya, Aetherflux Genius; HELIOS One; Aurora Shifter; Sphinx of
  the Revelation; Electrosiphon; Vault 112: Sadistic Simulation; Wheel of
  Potential; Amped Raptor; Blaster Hulk; Confiscation Coup ({E} equal to a
  count, as a payment); Jolted Awake; Die Young; Suppression Ray // Orderly
  Plaza (any amount); Chthonian Nightmare (any amount); Primal Prayers;
  Volatile Stormdrake.
- **Casting or playing other players' cards.** [16] Permissions over cards
  owned by other players, from their library, hand, graveyard or exile. Cards:
  Ian Malcolm, Chaotician; Share the Spoils; Whispersteel Dagger; Mindleech
  Mass (a card from an opponent's revealed hand); Mindclaw Shaman (a card from
  an opponent's revealed hand); Locke, Treasure Hunter; Cmdr. Troi, Outgoing
  Empath; Knowledge Exploitation (a free cast straight from a library);
  Grinning Totem; Xanathar, Guild Kingpin; Reversal of Fortune; Diluvian
  Primordial (one instant or sorcery card from each opponent's graveyard,
  without paying); Ashiok, Nightmare Muse; Spellshift; Plargg and Nassari;
  Urabrask // The Great Work (casting from any graveyard).
- **Keyword costs that are not mana.** [15] Evoke, cumulative upkeep,
  replicate, buyback and recover with a non-mana cost, and Heart of Bogardan's
  unpaid trigger. A kicker cost that isn't mana is also missing, with no card
  named. Cards: Fury (evoke); Grief (evoke); Decomposition (cumulative
  upkeep); Aboroth (cumulative upkeep); Glacial Chasm (cumulative upkeep);
  Psychic Vortex (cumulative upkeep); Herald of Leshrac (cumulative upkeep);
  Morinfen (cumulative upkeep); Polar Kraken (cumulative upkeep); Sheltering
  Ancient (cumulative upkeep); Karplusan Minotaur (cumulative upkeep, a coin
  flip); Psionic Ritual (replicate); Flowstone Flood (buyback); Garza's
  Assassin (recover); Heart of Bogardan.
- **Alternative costs with no form.** [11] Including the Shoal cycle's "you
  may exile a [color] card with mana value X from your hand rather than pay
  this spell's mana cost". Cards: Shining Shoal; Disrupting Shoal; Sickening
  Shoal; Blazing Shoal; Nourishing Shoal; Bismuth Mindrender (life equal to
  mana value); Marshland Bloodcaster (life equal to mana value); Abolish (a
  Plains); Amped Raptor (energy); Scourge of Nel Toth (mana and sacrifices,
  from the graveyard); Dream Halls (an alternative cost for every spell).
- **Paying any amount of mana or life.** [9] "Pay any amount of mana" or "pay
  any amount of life", with the chosen amount read by the effect that follows.
  Cards: Power Leak; Karn, Living Legacy; Plunge into Darkness; Chorus of the
  Conclave; Plague of Vermin; Vizkopa Confessor; Necrodominance; Leyline
  Tyrant; Mask of Griselbrand.
- **A life or mana cost scaled by a count.** [9] Including a cost equal to the
  permanent's own mana cost (Essence Leak, Disruption Aura). Cards: Tornado;
  Hand of Vecna; Skeleton Scavengers; Extravagant Spirit; Phyrexian Purge;
  Overencumbered; Magnetic Mountain; Essence Leak; Disruption Aura.
- **Several or all permanents sacrificed in one cost.** [8] A cost that
  sacrifices named permanents together, a bounded or computed number of them,
  or all of them. Cards: Urborg Panther (named creatures sacrificed together);
  Mechtitan Core (this and four other artifacts); Sandstone Deadfall (two
  sacrifice filters); Baba Lysaga, Night Witch ("up to three"); Kaervek's
  Spite ("all permanents you control"); Tectonic Split (half your lands);
  Soulblast (sacrifice all); Tomb of Urami (sacrifice all).
- **Cast bans and limits.** [8] A "can't cast" or a limit on casting in a form
  the ban lacks. "Cast only during the declare blockers step" is also missing,
  with no card named. Cards: Innocuous Researcher (until your next turn); Hand
  to Hand (filtered, this turn); Fires of Invention (two spells a turn, and
  only on your turn); Mana Maze (sharing a color with the last spell); Brand
  of Ill Omen (on the enchanted creature's controller); Lavinia, Azorius
  Renegade (a ban comparing the spell with a counted number); Conduit of
  Worlds ("you can't cast additional spells this turn"); Haakon, Stromgald
  Scourge (cast only from the graveyard).
- **A play permission over exiled cards with a limit or rider.** [8] The
  permission to play or cast exiled cards carries a condition the permission
  can't hold. Cards: Robber of the Rich (only on "a turn you attacked with a
  Rogue"); Unlucky Witness ("play one of those cards"); Vivien, Champion of
  the Wilds (only cards of a given type from among those exiled); Jorn, God of
  Winter // Kaldring, the Rimestaff (the played card enters tapped); Monk
  Class (a quoted static granted to the exiled card permits its cast);
  Grinning Totem (a window that ends at the beginning of the player's next
  upkeep); March of Reckless Joy ("you may play up to two of those cards");
  March of Burgeoning Life ("mana value less than X").
- **Counters removed as a cost in forms the language lacks.** [6] Any number
  of counters from among several permanents, a counter of any kind, or
  counters removed from another object. "Remove X ki counters" is also
  missing, with no card named. Cards: Light Up the Night (any number from
  among permanents you control); Galloping Lizrog (any number from among
  permanents you control); Ion Storm (a counter of any kind from a permanent
  you control); Moxite Refinery (X counters of any kind); Falco Spara,
  Pactweaver (a counter from a creature you control, to cast a spell); Hankyu
  (a granted ability's cost removing counters from the Equipment).
- **Discard and reveal costs with a number or a relation.** [5] A discard or
  reveal cost whose cards are counted by X, chosen at random, or bound to each
  other. Cards: Gix, Yawgmoth Praetor ("discard X cards"); Devastating Dreams
  (X cards at random); Sphinx of the Chimes (two cards with the same name);
  Psychic Overload ("discard two artifact cards"); Illuminated Folio (reveal
  two cards that share a color).
- **Graveyard-exile costs with a relation among the cards.** [5] Exiling
  graveyard cards as a cost where the cards are bound by a total, a count of
  types or a single graveyard, or the exile is optional. Cards: Night Soil
  ("two creature cards from a single graveyard"); Nethergoyf (escape exiling
  cards with four or more card types among them); The Capitoline Triad (cards
  with a given total mana value); Gorex, the Tombshell (optional exiles);
  Redemptor Dreadnought (optional exiles).
- **Permission to cast or play cards put into a graveyard this turn.** [5]
  Cards: Kagha, Shadow Archdruid; Coram, the Undertaker; Raul, Trouble
  Shooter; Banon, the Returners' Leader; Eye of Duskmantle.
- **"An instant or sorcery spell from among them" in a free cast.** [4]
  *(wording)* Cards: Gandalf, Party Guest; Summons of Saruman; Lieutenant
  Nyota Uhura; Epistolary Librarian.
- **Colored cost increases.** [4] "A cost increase may not have colored mana".
  Cards: Andradite Leech; Alabaster Leech; Jade Leech; Derelor.
- **Bans on paying life or sacrificing as a cost.** [3] A static under which
  players can't pay life or sacrifice permanents to cast spells or activate
  abilities. Cards: Karn's Sylex; Angel of Jubilation; Yasharn, Implacable
  Earth.
- **Permission to play every card in your graveyard.** [3] A standing
  permission over the whole graveyard. Cards: Yawgmoth's Agenda; Magus of the
  Will; Bösium Strip.
- **Casting from outside the game.** [3] Cards: Research // Development;
  Spawnsire of Ulamog; Invasion of Arcavios // Invocation of the Founders.
- **Flash granted for a spell type or a duration.** [3] Cards: Arlinn, the
  Pack's Hope // Arlinn, the Moon's Fury (until your next turn); Cherished
  Hatchling (Dinosaurs this turn, with a granted fight); Gandalf the White (as
  a static).
- **The March cycle's exile-from-hand cost reduction.** [2] "As an additional
  cost, you may exile any number of [color] cards from your hand. This spell
  costs {2} less for each card exiled this way": a second announced number
  beside the spell's X. Cards: March of Reckless Joy; March of Burgeoning
  Life.
- **A card casting itself from the graveyard in its own trigger.** [2] A
  trigger of the card in the graveyard that lets its owner cast it from there.
  Cards: Thunderblade Charge; Skyclave Shade.
- **An exiled card cast by its owner.** [2] Another player, the card's owner,
  casts the exiled card without paying its mana cost. Cards: Omen Machine (a
  random or exiled card); Spell Queller (when the source leaves).
- **X fixed by an imprinted or exiled card.** [2] An ability's X is set by the
  card exiled with the permanent. Cards: Soul Foundry; Prototype Portal.
- **"Spells you cast but don't own".** [1] A cost filter and a trigger for
  them. Cards: Gonti, Canny Acquisitor.
- **A trailing "or if" mana-spent condition.** [1] "... or if {G}{W} was spent
  to cast this spell": `either` has only the leading form. Cards: Mythos of
  Nethroi.
- **A graveyard cast paid for with a sacrifice.** [1] "By sacrificing a
  creature in addition to paying its other costs" on a once-each-turn
  graveyard permission: `GraveRider` has life and forage only. Cards: Maestros
  Ascendancy.
- **An {X} payment bounded by the trigger's amount.** [1] X capped by the life
  gained. Cards: Well of Lost Dreams.
- **A ninjutsu-like activation from the hand.** [1] Cards: Zareth San, the
  Trickster.
- **Exiling and copying graveyard cards to cast.** [1] The trigger exiles
  instant and sorcery cards from the graveyard, copies them and lets the
  copies be cast. Cards: Bloodthirsty Adversary.
- **Riders on the next creature spell.** [1] Cards: Savage Summoning.
- **`loyalty X`.** [1] A planeswalker whose starting loyalty is X. Cards:
  Nissa, Steward of Elements.
- **A conditional "this spell can't be countered".** Cards: none named.
- **Phyrexian-hybrid activation costs.** Cards: none named.
- **"Only you may activate this ability".** Cards: none named.

## Mana and payment

- **Mana replaced by mana of another type.** [7] A replacement that makes a
  source produce a different type of mana ("it produces {U} instead of any
  other type", "produces {C} instead" when a land is tapped for two or more
  mana): `Replaces::TappedForMana` only multiplies. Cards: Deep Water; Harvest
  Mage; Damping Sphere; Ritual of Subdual; Pale Moon; Naked Singularity;
  Quarum Trench Gnomes.
- **Conditions and counts on the mana spent.** [6] A condition or amount over
  the mana spent to cast a spell or activate an ability: "{C} was spent", "for
  each {U}{U} spent", a count of snow or Desert mana, color pairs, number of
  colors or total, mana from creatures or Treasures. Cards: Blessing of Frost
  ({S} spent, read after a modal spell); Blood on the Snow ({S} spent, read
  after a modal spell); Search for Glory (a count of snow mana); Cataclysmic
  Prospecting (a count of Desert mana); Wumpus Aberration ({C} spent);
  Forsworn Paladin (mana spent to activate an ability).
- **Mana spending restrictions of unsupported kinds.** [4] A restriction on
  what produced mana may be spent on, in a form the restriction lacks. Cards:
  Adarkar Unicorn (spent only on cumulative upkeep); Study Hall (the commander
  rider); Sorcerer Class (naming "gain a Class level"); Brotherhood
  Headquarters ("a spell that has freerunning").
- **Spend-as-though variants.** [4] Further forms of spending mana as though
  it were another type or color. Cards: Abstruse Appropriation; Celestial
  Dawn; Draugr Necromancer; Kotose, the Silent Spider.
- **Devotion and chroma forms.** [3] Cards: Altar of the Pantheon (a devotion
  modifier); Mogis's Marauder (up-to-X targets from devotion); Sanity Grinding
  (chroma over revealed cards).
- **"Choose a player. That player adds" in a mana ability.** [2] A mana
  ability whose mana goes to a chosen or another player. Cards: Valleymaker;
  Spectral Searchlight.
- **An object's mana cost produced as mana.** [2] Mana equal to a permanent's
  or card's mana cost. Cards: Elemental Resonance; Charmed Pendant.
- **Two mana of one kind per count.** [2] {C}{C} or {B}{B} for each counted
  thing. Cards: Metalworker; Belbe, Corrupted Observer.
- **A mana ability with a cost or timing automatic payment doesn't use.** [1]
  Exert, "discard your hand", or another such cost on a mana ability, and
  "activate only as an instant" on one. Cards: Diamond Lion.
- **Keeping or recoloring unspent mana.** [1] Mana replacement, unspent mana
  kept or changed in color as steps end, and counts on it; also colored
  symbols in a mana cost. Cards: Omnath, Locus of All.
- **Mana that grants an ability to the spell it is spent on.** [1] "If that
  mana is spent on a creature spell, it gains haste" with no duration, or "it
  gains riot". Cards: Domri, Chaos Bringer.
- **An extra life cost on this land's mana abilities.** [1] Cards: Thran
  Portal.
- **A granted mana ability of the creature's own colors, with restrictions.**
  [1] Cards: Tazri, Stalwart Survivor.
- **Mana of a color found among cards in a graveyard.** [1] Cards: Corrupted
  Grafstone.
- **"That much mana of any one color".** [1] Cards: Photon, Mighty Marvel.
- **A trigger on a land's mana of the chosen color.** [1] "Whenever a land's
  ability causes you to add one or more mana of the chosen color". Cards:
  Caged Sun.
- **"Could produce {C}" in an `or`.** [1] Cards: Break the Ice.
- **A trigger on activating an ability that isn't a mana ability.** [1] Rules
  on what counts as a mana ability: "whenever you activate an ability". Cards:
  Rings of Brighthearth.
- **A mana ability resolving as a trigger.** [1] Cards: Tyvar the Bellicose.

## Targets and filters

- **Sharing a creature type, color, card type or permanent type with a
  non-target object.** [18] Variants: the sacrificed permanent (Endemic
  Plague, Fatal Grudge, Spirit-Sister's Call); the dying creature (Heirloom
  Blade, Faces of the Past); the entering one (Spreading Plague, Cloudstone
  Curio); the attacker (Conjurer's Mantle); this; tapped creatures; a creature
  you control; a cost-exiled card; the countered spell; two milled cards.
  Cards: Endemic Plague; Fatal Grudge; Spirit-Sister's Call; Heirloom Blade;
  Faces of the Past; Spreading Plague; Cloudstone Curio ("shares a permanent
  type"); Conjurer's Mantle; Haunted One; Folk Hero; Mistform Warchief;
  Cryptic Gateway; Descendants' Path; Radagast the Brown; Jaded Response ("if
  it shares a color with a creature you control"); Holistic Wisdom;
  Counterlash; Grindstone.
- **Targets and groups.** [16] *(wording)* The card can be written but the
  rendered text of its target or group differs from Oracle. Cards: Nicol
  Bolas, God-Pharaoh (a player-or-permanent target); Thraben Exorcism; Path of
  Mettle // Metzali, Tower of Triumph; Living Inferno (a divided bite);
  Fulgent Distraction; Declaration in Stone; Dance of the Manse; Invasion of
  New Capenna // Holy Frazzle-Cannon; Fateful Handoff; Devastating Mastery;
  Fall of the Impostor; Depala, Pilot Exemplar; Face of Divinity; Animation
  Module (player counters); The Animus (memory counters); Kozilek, the Great
  Distortion (a discard with mana value X).
- **"The same name as" an object that isn't the source.** [14] Variants: in a
  search, in a count, in a return, in a filter; three cards unplaced. Cards:
  Pack Hunt (search); Verdant Succession (search); Infernal Tutor (search);
  Captain Kirk, Boldly Going (search); Aven Shrine (count); Cephalid Shrine
  (count); Mirror Box (count); Ozox, the Clattering King (return); Callidus
  Assassin (filter); The Curse of Fenric (filter); Hour of Glory (filter);
  Guardian Project; Tainted Pact; Sphinx of the Chimes.
- **Stat bounds in filters.** [12] Variants: base power; even or odd mana
  value; a bound computed from a count; below 0; power only; another target's
  power; greater power than the source. Cards: Primo, the Unbounded (base
  power); Sword of the Squeak (base power); Desecrate Reality (even or odd
  mana value); Fell the Mighty ("greater than <count>"); Obscura Ascendancy
  ("1 plus the number of counters"); Nissa of Shadowed Boughs (a bound from a
  count); Evolving Door (the sacrificed creature's mana value plus one, in a
  search); Wasp, Shrinking Savior (below 0); Ensign Harry Kim, Operations
  (power only); Spawnbroker (another target's power); Earthshape (another
  target's power); Éowyn, Fearless Knight ("with greater power").
- **Filters by an ability or keyword the object has.** [11] Variants: "with a
  mana ability"; "with cycling"; "with flashback"; "if it has madness"; "with
  enchant creature"; double-faced; goaded; eternalize or embalm; an activated
  ability with {T} in its cost; several negated keywords. Cards: Raggadragga,
  Goreguts Boss; Midnight Arsonist; Herald of the Forgotten; Tombfire; Anje
  Falkenrath; Rootwater Shaman; Tetzin, Gnome Champion; Serene Sleuth; Vizier
  of the Anointed (eternalize or embalm); Magewright's Stone ("has an
  activated ability with {T} in its cost"); Path of Mettle // Metzali, Tower
  of Triumph ("doesn't have" each of several keywords).
- **One-off targets, subjects and choices.** [10] Each card needs its own
  target, subject or choice shape; which one is not recorded. Cards: Curse of
  the Pierced Heart; Linessa, Zephyr Mage; Ral and the Implicit Maze; Sengir
  Nosferatu; Xathrid Gorgon; Deification; Liar's Pendulum; Mindblaze;
  Painter's Servant; The Three Seasons.
- **A target or card "of an opponent's choice".** [9] The opponent, not the
  controller, picks the object. Variants: a permanent or creature of an
  opponent's choice, a card from their graveyard, a card from your graveyard.
  Cards: Magus of the Abyss; Arena; Magus of the Arena; Evangelize; Mausoleum
  Turnkey; Necrotic Plague; Scrounge (a card from their graveyard); The Kami
  War // O-Kagachi Made Manifest (a card from your graveyard); Drana, the Last
  Bloodchief (a card from your graveyard).
- **Variable target counts.** [8] The number of targets is a computed amount,
  including one more target per kick and one target per counter on the source.
  Cards: Agility Bobblehead; Reap; Vile Requiem; Recantation; Strength of the
  Tajuru; Sylvan Paradise; Comet Storm (one more per multikick); Quarantine
  Field (one per counter on it).
- **Unsupported target kinds mixing players and permanents.** [6] An opponent
  as a target for counters, "opponent or battle", and lists that mix players
  with permanents; counters put on players. Cards: Etched Slith (an opponent
  as a counter target); All Will Be One ("opponent, creature or
  planeswalker"); Price of Betrayal (permanent or opponent); Ayara, Widow of
  the Realm // Ayara, Furnace Queen ("opponent or battle"); Invasion of
  Regatha // Disciples of the Inferno (battle or opponent); Cautery Sliver
  ("target player, planeswalker, or Sliver creature").
- **Targets chosen by combat history.** [5] A target filter on what the
  creature did or had done to it in combat this turn: "blocked or was blocked
  by a Zombie this turn", "attacked or blocked this turn". Cards: Time to
  Reflect; You Cannot Pass!; Gaze of the Gorgon; Trial // Error; Triton
  Tactics.
- **Targeting bans on groups.** [5] A group of objects can't be targeted.
  Cards: Dense Foliage; Spellbane Centaur; Bartel Runeaxe; Lurker; Autumn
  Willow.
- **Counter-target filters by the spell's or ability's source.** [5] Also
  copying an ability by its source. Cards: Emerald Dragon // Dissonant Wave;
  Interdict; Siren Stormtamer; Abstruse Archaic (copying an ability); The
  Peregrine Dynamo (copying an ability).
- **Suspended cards as targets and objects of effects.** [4] "Target suspended
  card" and "target permanent or suspended card" for adding or removing time
  counters; "each permanent and each suspended card" as a group;
  suspended-card costs and conditions. Cards: Dust of Moments (the group, and
  a permanent-or-suspended target); Clockspinning (a chosen counter); Jhoira's
  Timebug (a chosen counter); Rift Elemental (costs and conditions).
- **Changing a target to a given object.** [4] A spell's or ability's target
  is changed to a specific object rather than to a new choice. Cards:
  Reflecting Mirror; Rebound; Perplexing Chimera (with its exchange); Twist
  Allegiance (a mass exchange).
- **Player-target variants.** [4] "Another target player", a second player
  target that must differ from the first; each player but the target. Cards:
  Cybernetica Datasmith ("another target player"); Biomantic Mastery ("another
  target player"); Death by Dragons (each player but the target); Admiral
  Beckett Brass.
- **Relative clauses on a target or group that don't parse.** [4] One clause
  each. Cards: Martial Impetus ("attacking one of your opponents"); Coils of
  the Medusa ("blocking enchanted creature"); Lullmage's Domination (a "whose"
  clause); Break the Ice ("is snow or could produce {C}" on a target land).
- **One target per opponent or per player.** [3] "For each opponent, ...
  target ... that player controls"; exactly one target for each player. Cards:
  Diluvian Primordial; Vaevictis Asmadi, the Dire; Lagrella, the Magpie.
- **Comparisons between two targets.** [3] A second target restricted by the
  first. Cards: Daring Thief ("shares a card type with it"); Puca's Mischief
  ("mana value equal or lesser"); Rivals' Duel ("share no creature types").
- **A bound in a reflexive or cost-X target.** [3] *(fault)* The form is
  accepted but carries the wrong meaning. Cards: Argentum Masticore;
  Grishnákh, Brash Instigator; Scrap Welder.
- **A stack target filtered by what it targets.** [2] "Target spell or ability
  that targets you or a creature you control"; the relative clause doesn't
  parse. Also wanted as an event filter. Cards: Siren Stormtamer ("that
  targets you"); Not of This World.
- **Targets that must have different mana values.** [2] Any number of target
  cards, each with a different mana value. Cards: Long Rest; Agadeem's
  Awakening // Agadeem, the Undercrypt.
- **A count over a target named inside the count.** [2] The amount is counted
  over something belonging to a target that is declared inside the count
  expression itself. Cards: Fateful Handoff; Cerebral Eruption.
- **Targets bounded by a total.** [1] Any number of targets with total power
  10 or less; a group bounded by its total mana value (no card named). Cards:
  Nethroi, Apex of Death (total power).
- **One target that may be in any of several zones.** [1] A single target that
  is a spell, a permanent or a card in a graveyard; mixed battlefield and
  graveyard targets. Cards: Endless Detour.
- **A list of target kinds with one qualifier.** [1] One target chosen from a
  list of three kinds of object, with a filter that applies to all three.
  Cards: Thraben Exorcism.
- **A group with an excluded subgroup.** [1] "Each creature except for
  creatures you control with flying". Cards: Flame Sweep.
- **A spell filter by its controller.** [1] Target spell an opponent (or a
  named player) controls, in sentences that don't parse. Cards: Drown in the
  Loch.
- **"Enchant creature with another Aura attached".** [1] An enchant
  restriction on the creature's other attachments. Cards: Daybreak Coronet.
- **An untargeted chosen permanent as the recipient of an attach.** [1] The
  effect attaches to a permanent chosen on resolution rather than targeted.
  Cards: Aura Graft.
- **Targeting as though they lacked hexproof.** [1] Cards: Detection Tower.
- **A condition that declares a target or reads a target's controller or
  owner.** [1] An "if" condition that itself names a target, or that tests the
  controller or owner of the target. Cards: Nezumi Graverobber.
- **Targets all from a single graveyard.** [1] Cards: Serene Remembrance.
- **A non-Zombie "other" filter.** [1] Cards: In Oketra's Name.
- **A target bound like Skyfire Kirin's.** [1] The bound is reported fixed;
  the card only needs a retry. Cards: Krile Baldesion.
- **"Up to X targets" in a reflexive trigger.** Cards: none named.
- **"Two target creatures controlled by the same player".** Cards: none named.
- **The Flagbearer targeting rule.** Opponents' spells and abilities must
  target a Flagbearer if able. Cards: none named.
- **"Choose target X and target Y" as one sentence.** Followed by "those
  creatures fight each other". Cards: none named.
- **"Enchant player" Curses.** Cards: none named.

## Triggered abilities

- **Triggers on keyword actions and events that have no trigger.** [24] Each
  card needs a trigger event the engine does not raise; the action is named
  after each card. Cards: Erdwal Illuminator (you investigate); Savior of
  Ollenbock (a creature trains); Renegade Krasis (evolves); Essence Symbiote
  (mutates); Grudge Keeper (players finish voting); Captain's Hook (becomes
  unattached); Mistbind Clique (championed); Neyith of the Dire Hunt (a
  creature fights); Marvo, Deep Operative (clash); Rohirrim Chargers (exerting
  a creature); Aegis of the Legion (mentor); Lo and Li, Royal Advisors
  (milling); Psychic Surgery (a player shuffles); The Temporal Anchor (scrying
  a card to the bottom); Patrolling Peacemaker (an opponent commits a crime);
  Kalamax, the Stormsire (copying an instant); Multani's Presence (a spell you
  control counters a spell); Shah of Naar Isle ("this creature's echo cost is
  paid"); Foul Emissary ("when you sacrifice this while casting a spell with
  emerge"); Aether Revolt ("whenever you get one or more {E}", also a revolt
  condition on a replacement); Herald of Anafenza ("whenever you activate a
  creature's outlast ability"); Vizier of the Anointed (an eternalize or
  embalm ability activated); Tom Bombadil (a final chapter ability resolves);
  Corruption of Towashi (another permanent transforms "or enters
  transformed").
- **Zone-move triggers with zones or filters the trigger can't name.** [20]
  "Put into an opponent's graveyard from the battlefield" or "from anywhere";
  "from anywhere other than the battlefield"; into any graveyard; "into a
  graveyard from a library"; "exiled from the battlefield" or from a graveyard
  or library, also batched; "put into a library from anywhere"; a filter on
  the permanent's owner. Cards: Bridge from Below; Ultron's Auxiliary; Ultron
  the Annihilator; Disa the Restless; Desert Warfare; Planar Void; Dennick,
  Pious Apprentice; Captain Marvel, Shooting Star; The War Doctor; Wan Shi
  Tong, All-Knowing; Dutiful Knowledge Seeker; Grolnok, the Omnivore ("into
  your graveyard from your library", also croak counters on exiled cards);
  Lazav, Dimir Mastermind ("into an opponent's graveyard from anywhere");
  Dreadhound ("into a graveyard from a library", joined with dies); Rakshasa
  Vizier ("put into exile from your graveyard"); Urza's Sylex ("put into exile
  from the battlefield"); Stonebinder's Familiar (exile batches from libraries
  and graveyards); Kothophed, Soul Hoarder ("a permanent owned by another
  player"); Enigma Sphinx (the source put into your graveyard, owner's
  graveyard only); Ashnod's Intervention (granted by a spell: "into a
  graveyard or exile from the battlefield", the exile half is missing).
- **A trigger on a player attacking, or on a creature attacking one of your
  opponents.** [19] "Whenever a player attacks you", "attacks one of your
  opponents", "attacks enchanted player", "attacks a player who has more life
  than you". Cards: Lulu, Stern Guardian; Mirkwood Trapper; Suppressor
  Skyguard; Genestealer Locus; Calculating Lich; Skyboon Evangelist; Mazzy,
  Truesword Paladin; Curse of Chaos; Curse of Verbosity; Archnemesis; Namor,
  Atlantean King; Guild Artisan; Agent of the Shadow Thieves; Coveted Jewel;
  Avatar Roku, Firebender; Cunning Rhetoric; Mila, Crafty Companion; Combat
  Calligrapher; Shredder, Shadow Master.
- **Damage triggers with a filter on the source, the recipient or the batch.**
  [17] Noncombat damage; damage by a spell as the source, or by one of two
  listed kinds; a source of a chosen color; a red source, batched; the first
  time each turn; damage "to one or more creatures" as one event; to blocking
  creatures, to "a player or planeswalker", to a battle; a creature dealt
  damage by equipped creature dies; "those creatures" after combat damage.
  Cards: Smaug the Impenetrable; Tephraderm; Raphael, Tag Team Tough; The Red
  Terror; Unscythe, Killer of Kings; Heroes in a Half Shell; Spiritualize;
  Briarbridge Patrol ("deals damage to one or more creatures"); Arashin War
  Beast ("to one or more blocking creatures"); Vraska, Swarm's Eminence ("to a
  player or planeswalker"); Rampaging Raptor (combat damage to an opponent,
  with a battle filter); Zurgo and Ojutai ("one or more Dragons deal combat
  damage to a player or battle"); Circle of Affliction ("a source of the
  chosen color deals damage to you"); Vengeful Pharaoh ("combat damage is
  dealt to you or a planeswalker you control", from the graveyard); Chandra's
  Phoenix (passive "is dealt damage by ... or by ..."); Bloodfeather Phoenix
  (an instant or sorcery spell as the source); Flame Channeler // Embodiment
  of Flame (a spell as the source).
- **One-off trigger events and conditions.** [17] Each card needs its own
  trigger event or condition; the entry does not say which. Cards: Shuriken;
  Isildur's Fateful Strike; Evershrike; The Creation of Avacyn; Orvar, the
  All-Form; Borborygmos and Fblthp; Heliod's Punishment; Dog Umbra; Helm of
  Kaldra; Kitsune Mystic // Autumn-Tail, Kitsune Sage; Dancing Sword;
  Knowledge Pool; Inferno of the Star Mounts; Quicksilver Fountain; Multiple
  Choice; Firesong and Sunspeaker; Springheart Nantuko.
- **Filtered cast triggers.** [12] The first {X} spell each turn; a spell cast
  from your graveyard, library or exile, or "from anywhere other than their
  hand"; a spell sharing a creature type; a spell "with one or more targets";
  "casts or copies"; a mana value bound. Cards: Zimone, Infinite Analyst;
  Owlin Spiralmancer; Sevinne, the Chronoclasm; Melek, Izzet Paragon; Folk
  Hero; Voracious Bibliophile; Rivaz of the Claw ("a Dragon creature spell
  from your graveyard"); Ghostly Pilferer ("cast from anywhere other than
  their hand", also entering); Rocco, Street Chef ("a player plays a land or
  casts a spell from exile"); Curse of Shaken Faith ("enchanted player casts a
  spell other than the first each turn or copies a spell"); Mage Hunter
  ("casts or copies"); Imminent Doom (mana value equal to the source's
  counters, "deals that much damage").
- **Phasing in or out as an event or an effect.** [8] Includes a trigger on a
  permanent that "phases in". Cards: Warping Wurm; Teferi's Imp; Shimmering
  Efreet; Ertai's Familiar; Spatial Binding; Time and Tide; Out of Time; King
  of the Oathbreakers (phases in).
- **Batched discard and life-loss triggers with a filter.** [8] "One or more"
  discards or life losses as one event, filtered by card type or by an exact
  amount. Cards: Doctor Doom, King of Latveria; Veronica, Dissident Scribe;
  Pure Intentions; Mangara's Blessing; Emet-Selch of the Third Seat;
  Valgavoth, Harrower of Souls; Mishra, Excavation Prodigy ("you discard one
  or more artifact cards"); Ob Nixilis, Captive Kingpin ("one or more
  opponents each lose exactly 1 life").
- **The triggering object compared with the source or a revealed card.** [7] A
  trigger condition comparing the triggering object's power or mana value with
  the source's or with a revealed card's, including "lesser mana value".
  Cards: Drizzt Do'Urden (power greater than the source's); Pelt Collector
  (power comparison in the trigger event); Counterbalance; Powerbalance;
  Rashmi, Eternities Crafter; Saruman of Many Colors; Kiora, Sovereign of the
  Deep.
- **State triggers.** [6] A trigger on a state being true rather than on an
  event. Cards: Floodgate; Opal Avenger; Phyrexian Devourer; Porphyry Nodes;
  Bronze Bombshell ("a player other than its owner controls it"); Student of
  Elements // Tobita, Master of Winds ("when this has flying").
- **A trigger on activating an ability, with a filter on its source or cost.**
  [6] An ability of an artifact, a graveyard card, the equipped creature or
  any player's non-mana ability; a power-up ability; an ability with {X} in
  its cost; `activates` takes no filter on the source. Cards: Neerdiv, Devious
  Diver; Marvel Boy, Noh-Varr; Magus Lucea Kane; Artifact Possession (an
  ability of the enchanted artifact "without {T} in its activation cost");
  Flamescroll Celebrant // Revel in Silence (an opponent activates an ability
  that isn't a mana ability); Chandra's Regulator ("a loyalty ability of a
  Chandra planeswalker", and copying that ability).
- **Two events in one trigger.** [6] "Enters or attacks"; "enters or becomes
  monstrous"; "attacks or enters attacking"; "attacks or dies"; the source
  dying or another object's zone move. Cards: Kindred Discovery; Protector of
  the Wastes; Arni Metalbrow; Rhuk, Hexgold Nabber ("an equipped creature you
  control other than this attacks or dies"); Scrap Trawler (the source dies or
  another artifact is put into a graveyard, with a return keyed to that
  artifact's mana value); Voice of Resurgence ("during your turn" on the first
  of two events only).
- **Triggers on a land being played or put onto the battlefield, with a
  filter.** [5] Cards: Hidden Herd; Jokulmorder; Tourach's Chant; Nature's
  Wrath; The Lost and the Damned.
- **Other delayed triggers tied to an object.** [5] Cards: Reckless Blaze;
  T'Pring, Never Parted; Coffin Queen; Havengul Lich; Infinite Authority.
- **Delayed returns of several or other players' objects.** [5] Cards: Endless
  Whispers; Magus of the Jar; Rescue from the Underworld; Flickerform; Glimpse
  the Impossible.
- **Trigger wordings.** [5] *(wording)* One trigger event or condition each;
  the card is expressible but renders differently from Oracle. Cards: Sorin of
  House Markov // Sorin, Ravenous Neonate ("each of your postcombat main
  phases"); Immortal Coil (no cards in your graveyard); Caged Sun (tapped for
  mana of the chosen color); Cathedral Membrane (dies "if during combat");
  Faldorn, Dread Wolf Herald ("cast X or Y enters" as one trigger).
- **Becomes-the-target triggers with a filter on what is targeted or on the
  targeting source.** [4] An opponent's creature targeted by your spell or
  ability; the target of "a spell" only, of an Aura spell, or of an ability of
  a named land. Cards: Shay Cormac (also "loses hexproof, indestructible,
  protection, shroud, and ward"); Fblthp, the Lost (a spell only, also "if it
  entered from your library"); Brine Comber // Brinebound Gift ("enters or
  becomes the target of an Aura spell"); Skophos Maze-Warden ("an ability of a
  land named Labyrinth of Skophos").
- **A trigger on a Vehicle becoming crewed.** [4] "Whenever this Vehicle
  becomes crewed". Cards: Mobilizer Mech; Mindlink Mech; Ghost Ark; Mighty
  Servant of Leuk-o.
- **A trigger on any player cycling, or on the first cycle each turn.** [4]
  Cards: Astral Slide; Stoic Champion; Invigorating Boon; Valiant Rescuer.
- **"The first time each turn" triggers.** [4] A trigger limited to the first
  occurrence of its event each turn, including a per-player batch form and a
  graveyard trigger. Cards: Erdwal Illuminator; Valiant Rescuer; Rielle, the
  Everwise (per-player batch); Crawling Sensation (graveyard trigger).
- **Trigger doubling or countering by source or event.** [4] "Triggers an
  additional time" in general and for other `TriggerCause`s ("if you gaining
  life (drawing a card, ...) causes a triggered ability to trigger"), and
  countering a trigger by its cause. Cards: Echoes of Eternity (abilities that
  trigger from casting a spell of a kind); Gandalf the White (entering and
  leaving the battlefield, with an "or" filter); Hama Pashar, Ruin Seeker (a
  dungeon room ability); Strict Proctor.
- **Reflexive triggers on a card handled "this way".** [4] A reflexive trigger
  on a card put, exiled, revealed or played by the same effect, sometimes with
  that card as the source. Cards: Vivien's Invocation (the creature just put
  onto the battlefield as the source); Calibrated Blast ("when you reveal a
  nonland card this way", amount read from that card); Fires of Mount Doom
  ("when you play a card this way"); Lagrella, the Magpie ("when an exiled
  card enters this way").
- **Excess-damage triggers.** [3] A trigger on a creature or planeswalker
  being dealt excess damage, reading the excess amount. Cards: Aegar, the
  Freezing Flame (an opponent's creature); Fall of Cair Andros; Toralf, God of
  Fury.
- **A trigger on creating tokens.** [3] Cards: Staff of the Storyteller; Akim,
  the Soaring Wind; Voldaren Bloodcaster // Bloodbat Summoner ("whenever you
  create a Blood token").
- **Attack and block triggers with unsupported shapes.** [3] Cards: Oath of
  Kaya ("an opponent attacks a planeswalker you control"); Canal Courier
  ("this and another creature attack different players"); Hezrou ("one or more
  creatures you control become blocked").
- **A trigger on a creature conniving.** [2] Cards: Iron Monger, Sadistic
  Tycoon; Ultron, Unlimited.
- **A trigger on a player losing the game.** [2] "A player loses the game."
  Cards: Blood Tyrant; Elbrus, the Binding Blade // Withengar Unbound.
- **"Whenever you pay this enchantment's cumulative upkeep".** [2] Cards:
  Hibernation's End (also the count-bounded search); Balduvian Fallen (also
  "for each {B} or {R} spent this way").
- **A trigger on a creature exploiting.** [2] Cards: Henry Wu, InGen
  Geneticist; Skull Skaab (a creature you control).
- **A "the Ring tempts you" trigger.** [2] "Whenever the Ring tempts you".
  Cards: Sméagol, Helpful Guide; Gandalf, Friend of the Shire (also "cast
  sorcery spells as though they had flash").
- **Attack triggers that count attackers.** [2] A trigger or amount that
  counts attackers or the players and planeswalkers attacked: an exact number,
  or "whenever you attack with one or more creatures, ... that many". Cards:
  Alluring Suitor // Deadly Dancer ("exactly two creatures" attack); Akiri,
  Fearless Voyager.
- **"Becomes the target of a spell" with the spell as its object.** [2] The
  trigger's effect acts on the targeting spell (counter it unless, deal damage
  to its controller). Cards: Diffusion Sliver; Bonecrusher Giant // Stomp
  ("attacks or becomes the target of a spell" as one trigger).
- **A delayed trigger lasting "until your next turn".** [2] A triggered
  ability created by an effect that stays until the controller's next turn.
  Cards: Jace, Architect of Thought; Tamiyo, Field Researcher ("until your
  next turn, whenever either of those creatures deals combat damage").
- **A delayed trigger on "when you next" do something this turn.** [2] Cards:
  Repeated Reverberation ("when you next cast an instant, cast a sorcery, or
  activate a loyalty ability this turn"); Codie, Vociferous Codex ("when you
  next cast a spell this turn", exiling from the library until a card
  qualifies).
- **A trigger on a counter put on any creature, or of a kind.** [2] A counter
  kind as the event on any creature, not only this one. Cards: Flourishing
  Defenses; Bloodcrazed Hoplite.
- **Reveal a card as it is drawn.** [2] "Reveal the first card you draw each
  turn" or "you may reveal it" as you draw, with a trigger or effect on the
  reveal. Cards: Keranos, God of Storms; God-Eternal Kefnet.
- **Paying "before that step".** [2] A delayed effect a player can stop by
  paying before the named step. Cards: Quenchable Fire; Glass Asp.
- **Other effects after a damage-source trigger.** [2] Variants named: "unless
  they pay {1}" for that source's controller, double damage, "to another
  player". Cards: Elesh Norn // The Argent Etchings; Witch-king of Angmar.
- **"For the first time each turn" on a trigger.** [2] *(wording)* Cards: Tale
  of Katara and Toph; Danny Pink.
- **An opening-hand reveal with a delayed trigger on an opponent's first spell
  of the game.** [1] "You may reveal this card from your opening hand. If you
  do, when each opponent casts their first spell of the game". Cards:
  Chancellor of the Annex.
- **A delayed trigger at the declare attackers step of your next turn.** [1]
  Cards: Meandering Towershell.
- **A trigger on a mana ability resolving, with the mana produced.** [1] "A
  mana ability of this creature resolves", using the amount of mana produced.
  Cards: Tyvar the Bellicose.
- **A trigger on permanents returned to hand.** [1] "One or more noncreature
  permanents are returned to hand." Cards: Tameshi, Reality Architect.
- **"Enchanted or equipped" as a condition on a creature.** [1] A trigger or
  filter on a creature that is enchanted or equipped dying. Cards: Koll, the
  Forgemaster.
- **A trigger at an enchanted player's postcombat main phase.** [1] "Each of
  enchanted player's postcombat main phases." Cards: Shadow of the Second Sun.
- **Life lost this turn compared in a trigger.** [1] A turn tally of life
  lost, used as a comparison inside a trigger. Cards: Lolth, Spider Queen.
- **A modal trigger with a common effect and "can't be blocked by more than
  one creature".** [1] Cards: Glorfindel, Dauntless Rescuer.
- **"If this creature is on the battlefield" in a resolving ability.** [1] An
  effect conditional on the source still being on the battlefield. Cards:
  Durkwood Tracker.
- **The triggering spell's name.** [1] A filter for cards with the same name
  as the spell that caused the trigger. Cards: Harness the Storm.
- **The triggering spell as a source.** [1] Cards: Sorcerer Class.
- **Twice this turn with a choice among a damage batch.** [1] Cards: Kaito,
  Dancing Shadow.
- **"When this Aura enters attached to a creature".** [1] Only this trigger is
  missing. Cards: Infinite Reflection.
- **A spell gaining a quoted trigger.** [1] Cards: Cherished Hatchling.
- **Trigger conditions on characteristics outside the battlefield.** [1]
  Cards: Grist, the Hunger Tide.
- **A counter threshold and half the counters.** [1] Cards: Ochre Jelly.
- **Next-event alternatives.** [1] A delayed effect on the next of two or more
  alternative events. Cards: Repeated Reverberation.
- **"Whenever you give a gift".** A permanent's gift is given by its own
  enters trigger, so there is no event to trigger on. Cards: none named.
- **"Whenever you discover" and "discover again for the same value".** Cards:
  none named.
- **A bare "if you cast it" on a permanent other than the source.** Cards:
  none named.
- **A delayed ability that names its granter.** Cards: none named.
- **A trigger on a time counter removed in exile.** Cards: none named.
- **The amount of life gained in a "whenever you gain life" trigger.** Cards:
  none named.

## Replacement and prevention

- **Draws replaced by an effect.** [14] "If you would draw a card, instead
  ..." with an arbitrary effect (a reveal-until, a search, an exile), and draw
  replacements beyond the controller's plain draw: an opponent's, any
  player's, a target or triggering player's draw, and optional or conditional
  ones. Cards: Ormos, Archive Keeper; Words of Wilding; Words of Worship;
  Forbidden Crypt; Hullbreacher (an opponent's draw); Alms Collector (an
  opponent's draw); Reed Richards, Smartest Man; River Song; Unpredictable
  Cyclone; Abundance (a reveal-until, optional); Zur's Weirding (any player);
  Urabrask, Heretic Praetor; Uba Mask; Shared Fate.
- **Prevention with a variable amount or a branch on the source.** [11] An
  amount of damage prevented that comes from a count (age counters), "prevent
  half" or "all but 1" of the damage, a branch on what the source is, and
  damage redirected to the source's controller. Cards: Comeuppance;
  Shadowbane; Swans of Bryn Argoll; Silhouette; Scars of the Veteran;
  Captain's Maneuver; Harsh Judgment (redirected to the source's controller);
  Reverberation (redirected to the source's controller); Cover of Winter (age
  counters); Hyperion, Supreme Hero (half or all but 1); Dark Sphere (half or
  all but 1).
- **Replacements on events the engine does not replace yet.** [10] Each card
  replaces one event of its own. About 30 further replacement cards, not
  named, also each need a replaced event or an outcome of their own. Cards:
  Izzet Generatorium (getting energy, "that many plus one"); Enhanced
  Surveillance ("surveil an additional two"); Melira, the Living Cure (getting
  poison counters); Retriever Phoenix (learn, from the graveyard); Aven
  Mindcensor (searches); Lich's Mirror (losing the game, replaced by shuffling
  hand, graveyard and permanents into the library); Nephalia Academy (a
  discard caused by an opponent's effect); Bewitching Leechcraft (untapping);
  Biomancer's Familiar ("the next time target creature adapts"); Plague Drone
  (life gained becomes life lost).
- **A prevention with a follow-up that reads the prevented damage or its
  source.** [7] "If damage is prevented this way, <source> deals that much
  damage to ..." or to "that source's controller"; a follow-up that reads how
  much was prevented, draws for it, or deals damage to a target. Cards:
  Refraction Trap; Ria Ivor, Bane of Bladehold; Honorable Passage; Hostility;
  Swans of Bryn Argoll; Cover of Winter; Acolyte's Reward (damage to a
  target).
- **Damage sources named as Oracle names them.** [7] *(wording)* "A white
  source" is printed "a white permanent"; spell sources and "creature sources"
  of damage do not print as Oracle has them. Cards: Sphere of Reason (colored
  source); Sphere of Truth (colored source); Sphere of Duty (colored source);
  Martyrs of Korlis (colored source); Energy Storm (spell sources); Chandra's
  Phoenix (spell sources); Absorbing Man and Titania ("creature sources").
- **A conditional prevention or replacement.** [7] *(wording)* A prevention or
  replacement that applies only under a condition, including a conditional
  static that prevents 1 damage (Thunderstaff). Cards: Thunderstaff; Woolly
  Razorback; Undead Alchemist; Aether Revolt; Winding Constrictor; Hostility;
  Dralnu, Lich Lord.
- **Token-creation replacements.** [6] Replacing or adding to the tokens an
  effect would create: by token name, by subtype, for any player, with an
  optional choice of what is created instead, or changing who controls the
  token. Cards: Bilbo, Fellow Conspirator (a named token); Fisher's Talent (a
  named token); Primal Vigor (any player's tokens); Academy Manufactor (by
  subtype); Jinnie Fay, Jetmir's Second (optional, one of two other kinds);
  Crafty Cutpurse ("is created under your control instead").
- **A count of what was paid or sacrificed as the permanent entered.** [6] "As
  this enters, sacrifice any number of" creatures or lands, or pay life as it
  enters, with the count used by the card. Cards: Wood Elemental; Dracoplasm;
  Gluttonous Hellkite; Phyrexian Processor (life paid); Nameless Race (life
  paid); Devouring Hellion.
- **Graveyard destination replacements with new filters or outcomes.** [6] An
  owner-based "would die or be put into an opponent's graveyard" (Anafenza);
  one replacement over permanents, spells and cards going to a graveyard from
  anywhere, filtered to black or red (Sanctifier en-Vec); a void counter
  (Dauthi Voidwalker); working from the graveyard (Dearly Departed). Cards:
  Abandoned Sarcophagus; Anafenza, the Foremost; Sanctifier en-Vec; Dauthi
  Voidwalker; Kumano Faces Kakkazan // Etching of Kumano; Dearly Departed.
- **Prevention shields on groups and new targets.** [6] "Each creature and
  each player" (Kitsune Palliator), a radiance group sharing a color (Wojek
  Apothecary), "player, planeswalker, or Sliver creature" (Cautery Sliver), a
  source's color (Honorable Passage), one-shot shields for players (Ria Ivor,
  Bane of Bladehold). Cards: Kitsune Palliator; Wojek Apothecary; Cautery
  Sliver; Cover of Winter; Honorable Passage; Ria Ivor, Bane of Bladehold.
- **"Instead" in new settings.** [4] Over divided targets or a revolt
  (Shatterskull Smashing, Fatal Push), after a clash (Whirlpool Whelm), with
  an attacked battle (Rampaging Geoderm). Cards: Shatterskull Smashing //
  Shatterskull, the Hammer Pass; Fatal Push; Whirlpool Whelm; Rampaging
  Geoderm.
- **Damage replaced by effects or redirected.** [3] Includes a redirection
  that lasts until your next turn (Ascent of the Worthy) and Flames of the
  Blood Hand's life-gain lock. Cards: Ascent of the Worthy; Sokrates, Athenian
  Teacher; Flames of the Blood Hand.
- **As-enters exiles from graveyards with links.** [3] Cards exiled from
  graveyards as the permanent enters, linked to its other abilities. Cards:
  Living Lore; Sutured Ghoul; Dermotaxi.
- **Optional replacements on a static or a group.** [3] A "you may ...
  instead" on a static replacement or one that covers a group, including the
  choice between two tokens. Cards: Pulmonic Sliver; Abundance; Jinnie Fay,
  Jetmir's Second.
- **A replacement on where a spell goes after it is cast or resolves.** [3]
  Cards: Quintorius, Loremaster (a spell cast from exile is put elsewhere
  afterwards); Feather, the Redeemed (exile a spell as it resolves); Soulfire
  Grand Master (the next time, the spell goes to hand).
- **Damage replacements from a source filter that can't be named.** [1] "That
  much damage plus N" from "a red or artifact source" or "a Lizard, Mouse,
  Otter, or Raccoon you control" (`replace damage from a Lizard, ...` doesn't
  parse the list); "that much damage minus 1" from a spell, for which there is
  no "a spell" damage source. Cards: Benevolent Unicorn ("minus 1" from a
  spell).
- **"Would die" replaced by the top or bottom of the library.** [1] Includes
  the optional "you may put it on top instead" of its owner's library. Cards:
  Pulmonic Sliver.
- **Damage that "can't be prevented or dealt instead".** [1] Damage immune to
  both prevention and redirection. Cards: Lava Burst.
- **A chosen planeswalker type and a loyalty-damage replacement.** [1] Cards:
  Deification.
- **A dies replacement with egg counters and its trigger from exile.** [1]
  Cards: Darigaaz Reincarnated.
- **All damage as wither.** [1] Every source deals damage as though it had
  wither. Cards: Everlasting Torment.
- **A type granted by an entering replacement.** [1] Cards: Master Biomancer.
- **An "otherwise" prevention.** [1] Cards: Armament of Nyx.
- **A granted leave replacement.** [1] Cards: Elemental Expressionist.

## Continuous effects and characteristics

- **Cards in graveyards losing abilities.** [1] "Cards in graveyards lose all
  abilities" needs a layer-6 effect on graveyard cards; characteristics are
  derived for the battlefield only. Cards: Yixlid Jailer.
- **Variable power and toughness forms.** [13] Power and toughness from an
  exiled, revealed or linked card (the last exiled creature's power, toughness
  and types; a card exiled as the permanent enters; twice a revealed card's);
  "+X/+Y" or a create or becomes with two different amounts; "becomes an X/X"
  with a count; base toughness alone; base power and toughness from another
  creature. Cards: Soul Separator; Aspect of Wolf; Veiled Sentry; Obuun, Mul
  Daya Ancestor; Testament of Faith; Karn, Silver Golem; Wall of Tombstones;
  Sentinel; Halfdane; Woodcaller Automaton (two amounts); Duplicant (last
  exiled creature's power, toughness and types); Living Lore (as-enters exile,
  mana value sets power and toughness); Amplifire (twice a revealed card's).
- **Conditions on colors, names and types on the battlefield.** [9] A
  permanent of each color; the most common color; same name; six card types;
  all colors; {W}{U} spent. Cards: Spirit of Resistance; Tsabo's Assassin;
  Sulam Djinn; Winnow; Brothers Yamazaki; Sceptre of Eternal Glory; Happily
  Ever After; Jenson Carthalion, Druid Exile; Mythos of Vadrok.
- **Text-changing effects.** [8] Changing color words or basic land types in
  an object's text. Cards: Spectral Shift; Crystal Spray; Magical Hack; Alter
  Reality; Glamerdye; Mind Bend; Swirl the Mists; Trait Doctoring.
- **Conditions on attachments.** [7] Conditions that read what is or was
  attached to an object: Auras attached, "if it was enchanted or equipped".
  Cards: Face of Divinity; Koll, the Forgemaster ("if it was enchanted or
  equipped"); Kitsune Mystic; Halvar, God of Battle; Murderous Spoils; Timber
  Paladin; Hateful Eidolon.
- **Statics and grants for cards in graveyards.** [7] Abilities removed from
  or granted to cards in graveyards, characteristics read from them, and
  "enchant card in a graveyard". Cards: Yixlid Jailer; Embalmer's Tools; Ashes
  of the Fallen; Cairn Wanderer; Tomik, Distinguished Advokist; Maestros
  Ascendancy; Spellweaver Volute (enchant card in a graveyard).
- **Licids.** [6] "Becomes an Aura enchantment ... You may pay {X} to end this
  effect". Cards: Transmogrifying Licid; Nurturing Licid; Calming Licid;
  Convulsing Licid; Tempting Licid; Gliding Licid.
- **Statics and protection keyed to a chosen name, type or player.** [6]
  Includes lands with the chosen name losing all land types and abilities, and
  creatures and creature cards in every zone that "are the chosen type",
  replacing their creature types. Cards: Alpine Moon (lands of the chosen name
  lose land types and abilities); Booby Trap; Gideon's Intervention; Runed
  Halo; Serra's Emissary; Conspiracy ("are the chosen type" in every zone).
- **Animated lands: "that's still a land" against "It's still a land." and
  plural lands.** [5] *(wording)* Cards: Nissa, Worldwaker; Living Lands;
  Nature's Revolt; Ambush Commander; Life // Death.
- **Becomes effects with characteristics the language lacks.** [5] One variant
  per card. Cards: Vraska, Kitesail Larcenist ("becomes a Treasure artifact
  and loses all other card types and abilities"); Emergent Sequence (a land
  becoming a two-color land creature); Dancing Sword ("ward" inside a becomes
  and "isn't an Equipment"); Luxior, Giada's Gift ("equip legendary creature
  or planeswalker", the equipped permanent not a planeswalker and a creature);
  Mercurial Transformation ("becomes your choice of" two forms on a target).
- **Player statics.** [4] Restrictions on what players may do: a graveyard
  lock; "players can't search libraries" with a payment that exempts a player;
  a lock that stops only opponents from searching; "can't pay life or
  sacrifice creatures to cast". Cards: Ashes of the Abhorrent (graveyard
  lock); Leonin Arbiter (search lock with a paid exemption); Ashiok, Dream
  Render (opponents-only search lock); Angel of Jubilation (can't pay life or
  sacrifice creatures to cast).
- **"For as long as" durations tied to a counter, an attachment or another
  state.** [4] "For as long as it has a flood counter on it", "for as long as
  this Equipment remains attached to it", "for as long as this remains
  tapped", "for as long as you control this Saga". Cards: Liege of the Tangle
  (lands 8/8 for as long as they have an awakening counter); Arbiter of the
  Ideal (an enchantment in addition for as long as it has the counter); Giant
  Oyster (remains tapped); Jin-Gitaxias // The Great Synthesis (control this
  Saga, with free casts from hand).
- **Same-name counts and conditions.** [4] Counting or testing for permanents
  or cards with the same name as another object. Cards: Chrome Replicator;
  Mirror Box; Guardian Project; Pattern Matcher.
- **Static and grant wordings.** [4] *(wording)* One static or grant each.
  Cards: The Immortal Sun (loyalty abilities only); Herigast, Erupting
  Nullkite (granted emerge); Cursed Wombat (a once-each-turn grant); Depala,
  Pilot Exemplar ("as long as it's a creature" as a condition on each affected
  permanent, not on the source).
- **"This combat" durations and one duration per clause.** [3] An effect that
  lasts for this combat, and a sentence whose clauses each carry their own
  duration. Cards: Boros Battleshaper; Sizzling Soloist; Legion Warboss.
- **Spells that can't be countered this turn.** [3] "Can't be countered by
  blue or black spells this turn", creature spells uncounterable this turn,
  and a turn-long "can't be the target of" spells of given colors. Cards:
  Autumn's Veil (can't be countered by and can't be the target of colored
  spells); Domri, Anarch of Bolas; Veil of Summer.
- **Having the keywords of the cards exiled with this.** [3] The permanent has
  the keywords of the cards exiled with it, including families such as
  landwalk and protection. Cards: Death-Mask Duplicant; Eater of Virtue;
  Soulflayer.
- **Conditional or new-count characteristic-defining power and toughness.**
  [3] "As long as this isn't attacking" switching the count a
  characteristic-defining ability uses, and new counts such as loyalty
  counters. Cards: Gaea's Liege (combat condition); Gutter Grime; Spark
  Rupture (count of loyalty counters).
- **Lands an effect put down or targeted becoming creatures.** [3] The lands
  an effect just searched for, put onto the battlefield or targeted become
  creatures, by back-reference. Cards: Nissa, Worldwaker; Liege of the Tangle;
  Hunting Wilds.
- **Spells that can't be countered this turn.** [2] A resolving effect that
  makes spells you control uncounterable for the turn. Cards: Veil of Summer;
  Domri, Anarch of Bolas.
- **Statics that work only from the graveyard.** [2] Cards: Riftstone Portal;
  Brawn.
- **Granted abilities that name the Aura or Equipment.** [2] An ability
  granted to the enchanted or equipped creature whose text refers back to the
  Aura or Equipment that grants it. Cards: Heliod's Punishment; Hankyu.
- **A conditional type added to a returned card or a target land.** [2] A type
  added to the object an effect just returned or targeted, under a condition.
  Cards: Captain's Hook; Voldaren Bloodcaster.
- **Having all loyalty abilities of other planeswalkers.** [2] Cards: Nicol
  Bolas, Dragon-God; Kasmina, Enigma Sage.
- **`same has for` with landwalk and protection families or a graveyard
  condition.** [2] Cards: Concerted Effort; Bleeding Effect.
- **Gaining other cards' activated abilities.** [2] Static grants of the
  activated abilities of opponents' permanents, of creature cards exiled with
  a permanent, or of another card. Cards: Havengul Lich; Quicksilver
  Elemental.
- **Exchanging control of all creatures.** [1] Two players exchanging control
  of every creature they control. Cards: Twist Allegiance.
- **A turn tally of a named creature having attacked.** [1] A condition on
  whether the enchanted creature attacked this turn. Cards: Insubordination.
- **"Seven or more lands with different names", with dredge granted to
  lands.** [1] A differently-named land count as a condition, and land cards
  in the graveyard having dredge (the dredge grant may be a wording gap only).
  Cards: The Necrobloom.
- **A dynamic cast ban by the triggering spell's mana value.** [1] Spells with
  the same mana value as the triggering spell can't be cast. Cards: Inventive
  Iteration.
- **"Can't be enchanted by other Auras".** [1] A restriction on what else may
  be attached to the enchanted permanent. Cards: Consecrate Land.
- **A chosen color added to objects in every zone.** [1] All cards that aren't
  on the battlefield, spells and permanents are the chosen color in addition
  to their other colors. Cards: Painter's Servant.
- **Keywords granted in one clause by color.** [1] One pump clause grants
  different keywords to creatures by their color. Cards: Aurelia, Exemplar of
  Justice.
- **A count of one object's base power.** [1] Cards: Curie, Emergent
  Intelligence.
- **"Becomes an X/X ... where X is" for a variable-size animation.** [1]
  *(wording)* The renderer writes "with base power and toughness each equal to
  X" where Oracle says "becomes an X/X ... where X is". Cards: Woodcaller
  Automaton.
- **The greatest mana value among all creatures.** [1] A static keyed to each
  creature that has the greatest mana value on the battlefield; "with the
  greatest mana value" in the static's subject may be a wording gap only.
  Cards: Favor of the Mighty.
- **An ability granted by a cast trigger kept by the permanent.** [1] A cast
  trigger gives the spell an ability that the permanent it becomes keeps.
  Cards: Thief of Existence.
- **Per-artifact equip {X}.** [1] Each artifact gains equip with X taken from
  that artifact. Cards: Bludgeon Brawl.
- **Distinct keywords among a group.** [1] A count of the different keywords
  among a group of creatures. Cards: Odric, Blood-Cursed.
- **Losing protection, shroud and ward.** [1] Cards: Shay Cormac.
- **"Can't cause you to discard".** [1] Spells and abilities your opponents
  control can't cause you to discard or sacrifice. Cards: Tamiyo, Collector of
  Tales.
- **Abilities conditional on having devoured.** [1] "Has flying and trample if
  it devoured a creature". Cards: Hellkite Hatchling.
- **Giving control of a permanent to an opponent.** Cards: none named.
- **Other effects lasting "until your next turn".** "Becomes a copy of ...
  until your next turn", cost changes until your next turn, and "can't cast"
  rules until your next turn. Cards: none named.
- **Total power or toughness as a count in a static ability.** Cards: none
  named.
- **"Otherwise" after a conditional static ability.** Cards: none named.
- **A combined subject for a static grant.** "You and other Heroes you control
  have hexproof". Cards: none named.
- **"Enchanted land is a 6/4 creature. It's still a land."** Cards: none
  named.
- **Two static abilities on one Oracle line.** Cards: none named.
- **"Can't be sacrificed".** Cards: none named.
- **"Equipped creatures you control" as a group.** Cards: none named.

## Copying

- **A copy of a linked exiled card chosen by X, and an emblem tied to a
  permanent's exiles.** [1] Valki's "{X}: becomes a copy of a creature card
  exiled with Valki with mana value X" and Tibalt, Cosmic Impostor's emblem
  letting you play cards exiled with that Tibalt after it leaves. Cards:
  Valki, God of Lies // Tibalt, Cosmic Impostor.
- **Copies and pronouns.** [11] *(wording)* Copy effects and pronoun
  references whose rendered text differs from Oracle. Cards: Absorb Identity;
  Augmenter Pugilist // Echoing Equation; Blade of Shared Souls; Polymorphous
  Rush; Mercurial Transformation; Jace, Mirror Mage (starting loyalty in a
  copy); Ludevic, Necrogenius // Olag, Ludevic's Hubris; Arna Kennerüd,
  Skycaptain; Ajani's Chosen; Mythos of Illuna; Vesuvan Duplimancy.
- **Copy an exiled card and cast the copy.** [8] "Copy the exiled card. You
  may cast the copy without paying its mana cost": a card exiled with or
  imprinted on the source is copied and the copy cast. Cards: Elite Arcanist
  (imprint, with X its mana value); Jacob Frye (also needs "partner with");
  Eye of the Storm (cast free); Spellweaver Helix (imprints two cards and
  copies the other); Chandra, Pyromaster (several copies of one chosen exiled
  card); Spellbinder; Panoptic Mirror; Wizard's Spellbook.
- **Copy exceptions beyond the ones the language has.** [5] Including an
  exception that applies only under a condition. Cards: Hulking Metamorph
  (keeps this creature's power and toughness); Moritte of the Frost (is snow
  and enters with added counters); Shelob, Child of Ungoliant (a Food that
  loses its other card types); Vizier of Many Faces (conditional, on embalm);
  Flesh Duplicate (conditional).
- **A copy for each other object the spell could target.** [4] "Copy it for
  each other creature it could target" with a new target for each copy. Cards:
  Radiate; Radiant Performer; Feather, Radiant Arbiter; Ink-Treader Nephilim.
- **"Cast it" against "cast the copy" or "cast that spell".** [4] *(wording)*
  Cards: Mizzix's Mastery; Once Upon a Time; Spellbinder; Spell Queller.
- **A copy whose target is a given object.** [3] The copy is made with its
  target set to a specific object rather than chosen anew. Cards: Frontline
  Heroism; Exterminator Magmarch; Orvar, the All-Form.
- **"As this enters, exile cards" with a copy of them.** [2] The permanent
  enters as, or becomes, a copy of a card it exiled as it entered. Cards: The
  Mimeoplasm; Dermotaxi.
- **Imprint forms that make token copies of the exiled card.** [2] Cards: Soul
  Foundry; Prototype Portal.
- **Restricted or forced "enter as a copy".** [2] Cards: Ezri Dax, Newly
  Joined; Infinite Reflection.
- **Copy riders in Oracle's order.** [2] *(wording)* Cards: Nalfeshnee;
  Malicious Affliction.
- **Copy exceptions' order and wording.** [2] *(wording)* Cards: Irenicus's
  Vile Duplication; Anikthea, Hand of Erebos.
- **A group of permanents becoming copies.** [1] Several creatures becoming
  copies of one object. Cards: Augmenter Pugilist // Echoing Equation.
- **A copy of a chosen enchantment.** [1] A token or permanent copy of an
  enchantment chosen by the effect. Cards: Calix, Guided by Fate.
- **An Aura that makes the enchanted creature a copy of a chosen creature.**
  [1] The copy is of a creature chosen as the Aura enters. Cards: Metamorphic
  Alteration.
- **A copy of an exiled card applied as the permanent transforms.** [1] Cards:
  Ludevic, Necrogenius // Olag, Ludevic's Hubris.
- **Enter as a copy with an added ability that names the source.** [1] The
  ability the copy gains names the creature by whatever name it now has.
  Cards: Evil Twin.
- **A trigger on activating a non-mana ability that copies it.** [1] Cards:
  Rings of Brighthearth.
- **A copy until turned face down.** [1] A copy effect that ends when the
  permanent is turned face down. Cards: Vesuvan Shapeshifter.
- **Token copies of graveyard cards.** [1] Cards: Grist, Voracious Larva //
  Grist, the Plague Swarm.
- **Copies of destroyed artifacts made by the caster.** [1] Cards: Red Sun's
  Twilight.
- **Copies of tokens with different names.** [1] Cards: Battle for Bretagard.

## Zones, digs and searches

- **Digs, searches and reveals over another player's library, or performed by
  another player.** [33] A dig, library search, reveal sequence or cast from a
  library that isn't the controller's, or one where an opponent or a chosen
  player looks, reveals, searches or chooses. Variants are named with their
  cards. Cards: Guild Feud; Lonis, Cryptozoologist; Talent of the Telepath;
  Dimir Machinations; Psychotic Episode; Allure of the Unknown (an opponent's
  choice among the cards); Dubious Challenge (an opponent's choice among the
  cards); Covenant of Minds; Deliver Unto Evil; Wake to Slaughter; Dreams of
  Steel and Oil; Rakdos Augermage; Sin Prodder; Vexing Arcanix; Pandemonium;
  Kozilek, the Broken Reality; Yavimaya Dryad (the found card enters under a
  target player's control); Dichotomancy; Jace, Architect of Thought; Sphinx
  Ambassador (a name the opponent chooses); Head Games; Karn, Scion of Urza;
  Gollum, Scheming Guide; Timesifter; Nashi, Moon Sage's Scion (digging and
  using another player's library); Knowledge Exploitation; Dead Man's Chest
  (impulse with a counted N); Mimeofacture; Denying Wind; Grinning Totem;
  Jester's Mask; Ransack; Ashnod's Cylix.
- **Digs, reveals and impulses.** [25] *(wording)* Cards whose dig, reveal or
  impulse text renders differently from Oracle. Cards: Aethermage's Touch;
  Animist's Awakening; Culmination of Studies; Dead Man's Chest; Mass
  Polymorph; Mirror-Mad Phantasm; Mnemonic Betrayal; Nashi, Moon Sage's Scion;
  Unlucky Witness; Spell Queller (its owner casting the exiled card);
  Quintorius, Loremaster; Skyclave Shade; Rashmi, Eternities Crafter; Plargg,
  Dean of Chaos // Augusta, Dean of Order; Proteus Staff; Runo Stromkirk //
  Krothuss, Lord of the Deep; Kamahl's Druidic Vow; Kayla's Reconstruction;
  Kiora, Sovereign of the Deep; Search for Glory; Elspeth Resplendent;
  Emergent Sequence; Invasive Surgery; Sauron's Ransom; Goblin Charbelcher.
- **A dig or search taking one card per kind, cards under several filters, or
  sending the found cards to several destinations.** [17] One card of each
  kind found, several differently-filtered cards (including cards "with
  different names"), a condition over the set found, or the found cards split
  between zones. Cards: Bounty of Skemfar; Wakanda Forever!; Harper Recruiter;
  Niv-Mizzet Reborn; Gaea's Balance; Verdant Mastery (a three-way split); The
  Five Doctors; Doomsday; Hurkyl, Master Wizard (a pick per card type cast);
  Hew the Entwood (split dig destinations); Protean Hulk (total mana value);
  Threats Undetected (different powers); Ecological Appreciation (different
  names, library and graveyard); Emergent Ultimatum (different names,
  monocolored); Chandra, Heart of Fire (two zones); Sword of Hearth and Home;
  Anchor to Reality.
- **Graveyard returns of new shapes.** [15] Returns from a graveyard in shapes
  the language lacks: one of each kind, cast from the graveyard with
  conditions, and the variants named with their cards. Also "return all land
  cards from your graveyard to the battlefield tapped" (no card named). Cards:
  Gruesome Menagerie; Breach the Multiverse; Bruna, Light of Alabaster;
  Danitha, Benalia's Hope; Retether; Cosmic Rebirth; Bound // Determined;
  Mission Briefing; Watchers of the Dead; Lich's Mastery; Dance of the Manse
  (artifact and/or enchantment cards "each with" mana value X; "If X is 6 or
  more, those permanents are 4/4 creatures"); Bortuk Bonerattle ("Return that
  card ... if <condition>. Otherwise, ..."); Cauldron's Gift ("You may choose
  a creature card in your graveyard. If you do, return it"); Eerie Ultimatum
  (untargeted, "different names"); Rescue from the Underworld (the creature
  sacrificed as a cost returned later along with the target).
- **Dig take shapes.** [12] New shapes of what a dig takes from the cards
  looked at or revealed, and where the rest go. Cards: Animist's Awakening
  (all lands onto the battlefield); Kamahl's Druidic Vow (an "and/or" filter);
  Overgrown Pest (a double-faced filter); Petals of Insight (the looked-at
  cards to the bottom with "if you do"); Florian, Voldaren Scion (one exiled
  and played, from a counted dig); Eye of Yawgmoth (the remaining cards
  exiled); Green Sun's Twilight; Eivor, Wolf-Kissed; Birthing Ritual;
  Eladamri, Korvecdal; Stomping Slabs; Alrund, God of the Cosmos // Hakka,
  Whispering Raven.
- **Reveal-until with a stopping condition taken from another object or a
  choice.** [11] Reveal cards from a library until a card that matches a
  chosen name or kind, or a bound taken from another object, is reached.
  Cards: Jodah, the Unifier ("lesser mana value" than the cast spell); Plargg,
  Dean of Chaos // Augusta, Dean of Order (a mana-value bound, then cast
  free); Lukka, Coppercoat Outcast (greater mana value than the exiled
  creature); Reweave (shares a card type with the sacrificed permanent);
  Chaotic Transformation (shares a card type with each exiled permanent);
  Kethek, Crucible Goliath (compared against the sacrificed creature); Tunnel
  Vision (the chosen name); Spoils of the Vault; Abundant Harvest (a chosen
  kind); Invasion of Alara // Awaken the Maelstrom; Codie, Vociferous Codex.
- **Returns from every graveyard, from another player's graveyard, or by each
  player.** [11] Each player returns cards from their graveyard, or cards
  return from all graveyards or from a graveyard that isn't yours. Cards:
  Planar Birth; Twilight's Call; Myojin of Grim Betrayal; Thrilling Encore;
  Saprazzan Bailiff; Extract from Darkness; Sudden Salvation; Enslaved Horror
  ("each opponent may return"); Reincarnation ("each opponent may return");
  Infernal Caretaker (from every graveyard); Realmbreaker, the Invasion Tree
  (from another player's graveyard).
- **Acting on every card with the same name, across hand, graveyard and
  library.** [11] All cards with the same name as a revealed, chosen or exiled
  card or a chosen permanent, and a search of a player's graveyard, hand and
  library for them. Cards: Infernal Tutor; Pick the Brain; Reap Intellect
  (three zones); Shimian Specter; Haunting Echoes (three zones); Legion's End;
  Hour of Glory; Moratorium Stone (every card and permanent with the same name
  exiled); Dichotomancy; Clarion Ultimatum (per chosen permanent); Kassandra,
  Eagle Bearer (three zones, a named card).
- **Reveal-until per affected player or by another player, and riders on the
  found card or the rest.** [10] Who reveals, and what happens to the found
  card and the other revealed cards, in forms not yet expressible. Cards:
  Plargg and Nassari (for each player); Possibility Storm (in place of a
  cast); Spellshift (by another player); Indomitable Creativity (per destroyed
  permanent's controller); Shape Anew (after the target's controller
  sacrifices it); Spoils of the Vault (the rest exiled, life lost per card);
  Goblin Charbelcher ("double that damage instead" on the card found); Tunnel
  Vision (put on top); Sméagol, Helpful Guide; Illuna, Apex of Wishes (until a
  nonland permanent card, onto the battlefield or into hand).
- **Properties of the cards exiled with this.** [10] A filter, condition or
  value relative to the cards the source exiled or imprinted: same name, a
  shared card type or color, totals over them. Cards: Sutured Ghoul (their
  total power); Azor's Gateway // Sanctum of the Sun (five different mana
  values among them); Godsend (a name match); Mirror Golem (protection from
  their card types); Cemetery Illuminator (a play-from-top filter sharing a
  card type); Cemetery Prowler; Resplendent Marshal; Thought Prison; Search
  the City (a name match in a play trigger); Jester's Scepter (a name match in
  a counter effect).
- **Per-player digs and shuffles.** [8] Each player digs, reveals or shuffles
  permanents and cards away and puts cards back by their own count. Cards:
  Over the Top (each player reveals N cards and puts all permanent cards onto
  the battlefield); Wandering Archaic // Explore the Vastlands (each player's
  own dig with two takes); Glimpse of Tomorrow; Warp World (permanents
  shuffled in, that many cards revealed, permanents put onto the battlefield
  in order); The Great Aurora; Worldpurge; Evelyn, the Covetous; Teferi,
  Temporal Pilgrim (every permanent a player controls shuffled into the
  library).
- **Records on the cards exiled with a permanent beyond what exists.** [7]
  Turning exiled cards face up, counters by name, copies of linked cards,
  cards exiled and linked to their source for later casting, and "all other
  cards exiled with this". Cards: Grimoire Thief; Jester's Scepter; Pyxis of
  Pandemonium; Uba Mask; Eye of the Storm; Panoptic Mirror; Wizard's
  Spellbook.
- **Auras put onto the battlefield attached.** [7] A searched-for or returned
  Aura is put onto the battlefield attached to a given object, sometimes with
  a filter on the Aura. Cards: Storm Herald (from the graveyard); Academy
  Researchers (from the hand); Flickerform (exiled and returned with the
  creature); Sovereigns of Lost Alara; Auratouched Mage; Light-Paws, Emperor's
  Voice; Curse of Misfortunes.
- **Graveyard order and the top card of a graveyard.** [7] Conditions and
  effects that read a card's position in the graveyard. Cards: Krovikan
  Horror; Nether Shadow; Shallow Grave; Corpse Dance; Bone Dancer; Guiding
  Spirit; Death Spark (position relative to a creature card).
- **"Their owners'" against "its owner's" after a group, and the reverse.**
  [7] *(wording)* Includes "Put all creatures on the bottom of their owners'
  libraries" for "each creature ... its owner's library". Cards: Mirror of
  Life Trapping; Petradon; Worldgorger Dragon; Planar Guide; Temporal
  Tribulation; Wormfang Behemoth (the reverse case); Harmonic Convergence.
- **Counts over all players' or another player's zones.** [6] Cards in all
  hands; a count taken per player. Cards: Realm Seekers; Multani,
  Maro-Sorcerer; Nature's Resurgence; Corpse Augur; Kaya, Orzhov Usurper;
  Collapsing Borders.
- **"Reveal them, put them" and the order of reveal, shuffle and discard in a
  search.** [6] *(wording)* Cards: Corpse Harvester; Krosan Verge; Scouting
  Trek; Wild Research; Gamble; Worldly Tutor.
- **Reveal or exile from the library until N matching cards.** [5] A
  reveal-until that stops after a number of cards of a kind rather than at the
  first. Cards: Mind Grind ("until X land cards"); Mass Polymorph; Helm of
  Obedience; Thought Dissector ("or X cards"); Auspicious Starrix (exile until
  N permanent cards).
- **Conditions on things that left or entered a zone this turn, by type.** [5]
  Also "cards put into exile this turn" as a count (no card named). Cards:
  That's Rough Buddy; Tale of Momo; Brimaz, Blight of Oreskos; White Glove
  Gourmand; The Lady of Otaria.
- **Cards from outside the game.** [4] Bringing in a card you own from outside
  the game, sometimes with a filter. Cards: Spawnsire of Ulamog; Research //
  Development; Living Wish (with a filter); Burning Wish (with a filter).
- **Each player using their own cards among those exiled with a permanent.**
  [4] A permission, put or return that every player applies to the cards they
  own in the linked pile. Cards: Uba Mask (a draw replaced by exile; "each
  player may play cards exiled with this"); Pyxis of Pandemonium (each player
  puts cards from their own pile onto the battlefield); Magus of the Jar (each
  player returns the cards they exiled); Bottled Cloister ("you own" on an
  exiled-with choice).
- **"From among them" and "the nonland card" in a dig.** [4] *(wording)*
  Cards: Muxus, Goblin Grandee; Intuition; Duelist's Flame; Aethermage's
  Touch.
- **A take or search filtered by a type shared with another object.** [3]
  Cards: Call to the Kindred (shares a creature type "with enchanted
  creature"); Tajuru Paragon ("with it"); Hiveheart Shaman ("doesn't share a
  land type with a land you control").
- **A card from a dig or search put onto the battlefield tapped and
  attacking.** [3] Cards: Winota, Joiner of Forces; Jet, Rebel Leader; Arthur,
  Marigold Knight.
- **Counters and granted abilities on exiled cards.** [3] Cards: Cosima, God
  of the Voyage // The Omenkeel (a granted land-drop trigger with voyage
  counters); Uvilda, Dean of Perfection // Nassari, Dean of Expression (refine
  counters and granted triggers); The Dragon-Kami Reborn // Dragon-Kami's Egg
  (counters on exiled cards as a cast source).
- **Cards in exile as a group, by owner or kind.** [3] "Cards you own in
  exile" counted or chosen from. Cards: Niko Defies Destiny (a count of
  foretold cards you own in exile); Oblivion Sower (lands a player owns from
  exile); Mirror of Fate (choosing face-up exiled cards).
- **Exile-until variants.** [3] Cards: Quarantine Field (a target count from
  counters); Out of Time (phasing); Idol of Endurance (from a graveyard).
- **"Each player returns ... all cards they own exiled with it".** [3]
  *(wording)* Cards: Parallax Wave; Parallax Tide; Parallax Nexus.
- **"Then put all revealed cards not cast this way on the bottom".** [3]
  *(wording)* Cards: Neera, Wild Mage; Knickknack Ouphe; Chaos Warp.
- **"Then each player who searched" shuffles.** [3] *(wording)* Cards: From
  the Ashes; Hired Giant; Noble Benefactor.
- **Exile all cards from a player's hand or graveyard, and count them.** [2]
  "Exile all cards from" a target player's hand and graveyard, with a count of
  the cards exiled. Cards: Ashiok, Nightmare Weaver; Bottled Cloister.
- **A turn-long permission for every graveyard card of a kind.** [2] Cards:
  Urabrask // The Great Work (cast from any graveyard); Kethis, the Hidden
  Hand (play).
- **Mill, then choose from the milled cards.** [2] Putting a card from among
  the milled cards onto the battlefield: "Up to one ... card milled this way".
  Cards: Saruman of Many Colors; Gyruda, Doom of Depths (even mana value).
- **A graveyard filter by how or when the card got there this turn.** [2]
  Cards: Shadow of the Grave (every card put into your graveyard this turn by
  cycling or discarding); Storrev, Devkarin Lich ("wasn't put there this
  combat").
- **Reveal your hand as an effect.** [1] Cards: Hedron Alignment.
- **"The exiled card's owner may cast it".** [1] A cast permission given to
  the owner of a card exiled by another player's permanent. Cards: Spell
  Queller.
- **A spell cast from the graveyard gaining a quoted ability.** [1] Cards:
  Rivaz of the Claw.
- **"Exile the top X cards" with a leading "for each".** [1] A dig whose
  effects are stated per exiled card. Cards: Culmination of Studies.
- **The command zone.** [1] Moving a commander between zones with reference to
  the command zone. Cards: Campfire.
- **Exchanging zones.** [1] A player's hand, library or graveyard exchanged
  with another zone; here, your hand and library. Cards: Mordenkainen.
- **A search bounded by the mana value of the sacrificed creature.** [1] A
  mana-value bound in a search taken from the creature sacrificed as cost.
  Cards: Fleshwrither.
- **Casting this card from the library while searching.** [1] Cards:
  Panglacial Wurm.
- **A graveyard card named as the triggering spell.** [1] A cast trigger that
  picks a graveyard card with the same name as the spell cast. Cards: Harness
  the Storm.
- **Returning to the battlefield as an Aura with a granted ability.** [1] The
  card comes back as an Aura enchantment with enchant and an ability it grants
  the enchanted permanent. Cards: Old-Growth Troll.
- **One card each from a revealed hand and a graveyard.** [1] The effect picks
  a card from the revealed hand and another from that player's graveyard.
  Cards: Dreams of Steel and Oil.
- **A reveal from the hand or the top of the library.** [1] The player reveals
  a card from either place. Cards: Eladamri, Korvecdal.
- **One exile over the battlefield, graveyards and hands with one filter.**
  [1] A single effect exiles permanents and cards in graveyards and hands that
  match the same filter. Cards: Sphere of Annihilation.
- **Returning "an exiled card named X" from a token's ability.** [1] The
  token's ability returns the exiled card with a given name. Cards: Sengir
  Nosferatu.
- **This card and up to three targets shuffled into libraries.** [1] Cards:
  Serene Remembrance.
- **A search for each exiled creature's controller.** [1] Each controller
  searches once for each of their creatures exiled. Cards: Winds of Abandon.
- **Per-player "they own" control.** [1] An effect whose result is controlled
  per player by what "they own". Cards: Alicia Masters, Skilled Sculptor.
- **The Hofri Ghostforge link.** [1] The link between the exiled card and the
  token copy that the card needs. Cards: Hofri Ghostforge.
- **Revealed-hand destinations.** [1] A card chosen from a revealed hand put
  somewhere other than the graveyard or exile, such as the bottom of the
  library. Cards: Psychotic Episode.
- **"If that card is legendary" after a search by counters.** [1] A search
  bounded by the number of harmony counters, then a condition on the card
  found. Cards: Instrument of the Bards.
- **Looking at a face-down exiled card.** [1] "You may look at that card for
  as long as it remains exiled" after a face-down exile; also face-down exile
  with "look at and play". Cards: Intet, the Dreamer.
- **A processor bound to the target player.** [1] Putting an exiled card into
  its owner's graveyard, tied to the targeted player. Cards: Memory Theft.
- **An imprint of a filtered hand card.** [1] Cards: Spellbinder.
- **A placement with mana value X.** [1] Cards: Ashiok, Nightmare Weaver.
- **One exile per graveyard.** [1] Cards: King Narfi's Betrayal.
- **A graveyard activation ban.** [1] Cards: Ashes of the Abhorrent.
- **Opening hand.** [1] An opening-hand action that puts the card onto the
  battlefield. Cards: Gemstone Caverns.
- **The enchanted player and an owner's count.** [1] An Aura on a player that
  counts cards by owner. Cards: Fraying Sanity.
- **A reveal sized by the spell's mana value.** [1] Cards: Sunbird's
  Invocation.
- **An ability usable from the battlefield or the graveyard.** [1] Cards:
  Skyblade's Boon.
- **A condition on a targeted card's owner's empty graveyard.** [1] Cards:
  Nezumi Graverobber // Nighteyes the Desecrator.
- **A source filter on a graveyard return trigger.** [1] Cards: Chandra's
  Phoenix.
- **Alternating exile.** [1] Players exile cards in turn. Cards: Struggle for
  Sanity.
- **Casting itself from the graveyard in its own trigger.** [1] The form gates
  but carries the wrong meaning. Cards: Thunderblade Charge.
- **Not yet written: "exile target card from defending player's graveyard".**
  [1] The form round-trips; the card has no file. Cards: Graven Abomination.
- **"To your hand" in a return.** [1] *(wording)* Cards: Phenomenon
  Investigators.
- **"Exile it instead" into "their graveyard".** [1] *(wording)* Cards: Arcane
  Heist.
- **"Mill five cards, then return".** [1] *(wording)* Cards: Monster Manual //
  Zoological Study.
- **"The exiled card" against "it".** [1] *(wording)* Oracle names "the exiled
  card" where the renderer writes "it". Cards: The Creation of Avacyn.
- **Return and search filters by an ability the card has.** "Card with
  awaken", cycling, a kicker ability, flashback or disturb, a mana ability;
  also a card "of an opponent's choice". Cards: none named.
- **Older multi-sentence search wordings.** A search split over several
  sentences. Cards: none named.
- **"Look at the top card of your library any time".** Cards: none named.
- **A free cast from the top of the library.** Also a filter on lands played
  from it. Cards: none named.

## Combat

- **Conditions on one creature's turn history.** [12] "If this creature
  attacked this turn"; "didn't attack"; "dealt damage to another creature / to
  an opponent"; blocked or was blocked; alone; during combat; fought; "isn't
  attacking or blocking"; and "attacked or blocked since your last upkeep", a
  record that lasts from one upkeep to the next. Cards: Taigam, Ojutai Master;
  Air Nomad Student; Aggression; Angel's Trumpet; Wolverine, Best There Is;
  Sea Troll; Heat Stroke; Thijarian Witness; Mongrel Pack; Boxing Ring; Shape
  of the Wiitigo (since your last upkeep); Intrepid Ace.
- **Forced attacks aimed at a player or planeswalker, or for a set time.**
  [10] A creature must attack a named player or planeswalker, not merely
  attack, or the requirement lasts for one combat. Cards: Alluring Siren;
  Public Enemy ("attack <a player> each combat"); Gideon Jura (this
  planeswalker); Kardur, Doomscourge ("a player other than you" until your
  next turn); Trove of Temptation; Sizzling Soloist (during the next combat);
  Boros Battleshaper ("this combat"); Silver Surfer, Galactus's Herald; The
  Brothers' War; Galactus, Devourer of Worlds.
- **Attack taxes for a turn or with a filter.** [9] Cards: War Tax; War
  Cadence; Forbidding Spirit; Nils, Discipline Enforcer; Elephant Grass;
  Norn's Annex; Reclamation; Flooded Woodlands; Onakke Oathkeeper.
- **The creatures a creature blocked or was blocked by.** [8] The relation as
  a target filter ("that blocked or was blocked by" doesn't parse), as a
  remembered set for a later effect, as the subject of a static, and with a
  creature blocking again or a death limited to combat. Cards: Time to Reflect
  (target filter); You Cannot Pass! (target filter); Triton Tactics ("each
  creature that was blocked by one of those creatures"); Ride Down (the
  attackers a destroyed blocker blocked); Cathedral Membrane ("each creature
  it blocked", "dies during combat"); Defiant Vanguard; Balduvian Warlord (a
  re-block); Alms Beast (a static over creatures blocking or blocked by it).
- **Assign combat damage as though it weren't blocked, or to a creature.** [7]
  Cards: Wolverine, Claws Out; Wolf Pack; Imaryll, Elfhame Elite; Siege
  Behemoth; Deathcoil Wurm; Cunning Giant; Butcher Orgg.
- **"Opponents you attacked this turn" printed "you're attacking".** [7]
  *(wording)* Cards: Worf, Defiant Commander; Korok, Liberated Rage; Rose,
  Cutthroat Raider; Militant Angel; Custodi Soulcaller; Martok, Hero of the
  Empire; Apothecary White.
- **Changing what a creature attacks.** [4] Cards: Portal Manipulator;
  Windshaper Planetar; Capricopian; Portal Mage.
- **Combat one-offs, each a rule of its own.** [4] Each card waits on a
  separate combat rule that is not described. Cards: Nacatl War-Pride;
  Tromokratis; Master of Cruelties; Flowering Lumberknot.
- **A bare "Whenever you attack a player".** [4] *(wording)* Cards: Horizon
  Explorer; Ordruun Mentor; Soaring Lightbringer; Long-Range Sensor.
- **A cap on the number of attackers.** [3] No more than one or two attackers.
  Cards: Crawlspace; Caverns of Despair; Dueling Grounds.
- **Battalion-style attack triggers with a filter.** [3] "Whenever this and at
  least two other creatures attack" where the other attackers carry a filter.
  Cards: Kytheon, Hero of Akros; Odric, Master Tactician; Creepy Puppeteer.
- **Non-mana attack costs.** [3] A cost to attack that is not mana: returning
  an enchantment, paying life or Phyrexian mana, sacrificing lands. Cards:
  Floodtide Serpent; Norn's Annex; Leviathan.
- **Per-turn damage records.** [3] Three Pirates that dealt damage this turn
  (Admiral Beckett Brass), noncombat damage this turn (Grisly Sigil), "dealt
  damage by a Spider" (Shelob, Child of Ungoliant). Cards: Admiral Beckett
  Brass; Grisly Sigil; Shelob, Child of Ungoliant.
- **A spell's or ability's controller choosing attacks or blocks.** [2] "You
  choose which creatures attack/block this turn and how they block": the
  controller of the effect, not the creatures' controller, chooses. Cards:
  Brutal Hordechief; Master Warcraft.
- **"A player it has already attacked this turn".** [2] Cards: Port Razer;
  Bloodthirster.
- **A requirement of at least one attacker.** [2] Cards: Seeker of Slaanesh;
  Trove of Temptation.
- **"The amount of excess damage".** [2] *(wording)* Cards: Overwhelming
  Victory; Windswift Slice.
- **"If no opponent has more life than that player" on an attack.** [2]
  *(wording)* Cards: Hardy Outlander; Sword Coast Sailor.
- **"Tapped and attacking that player" or "attacking" alone.** [2] *(wording)*
  Cards: Seraphic Greatsword; Nick Fury, Spymaster.
- **"Must be blocked", with or without a named blocker.** [1] "Must be
  blocked" if able, and "must be blocked by an Eldrazi if able". Cards:
  Slayer's Cleaver (by an Eldrazi).
- **An attack restriction with a power bound from a count.** [1] "Creatures
  with power greater than the number of cards in your hand can't attack."
  Cards: Ensnaring Bridge.
- **"Can't be blocked" by the monarch's creatures.** [1] A block restriction
  keyed on which player is the monarch. Cards: Azure Fleet Admiral.
- **A count of the times this creature has attacked this turn.** [1] Cards:
  Moraug, Fury of Akoum.
- **A condition that a creature is attacking a battle.** [1] "If it's
  attacking a battle." Cards: Rampaging Geoderm.
- **"Creatures that player controls can't attack this turn".** [1] An attack
  ban on a player's creatures set by an effect. Cards: Oriss, Samite Guardian.
- **"Can't be blocked except by three or more creatures" with a counter
  replacement.** [1] The card also replaces a countered spell's fate. Cards:
  Guile.
- **Attacking two or more opponents.** [1] Cards: Nemesis Phoenix.
- **"Creatures attacking you" that excludes planeswalkers.** [1] A filter or
  count over the creatures attacking a given player ("creatures attacking
  enchanted player"), not that player's planeswalkers. Cards: Curse of
  Hospitality.
- **"Each battle they protect".** [1] A reference to the battles a player
  protects. Cards: Joyful Stormsculptor.
- **A conditional attack requirement on a whole declaration.** [1] A
  requirement that applies to the declaration of attackers as a whole, under a
  condition. Cards: War's Toll.
- **"With a legendary Equipment attached".** [1] A filter on creatures by a
  quality of the Equipment attached to them. Cards: Kassandra, Eagle Bearer.
- **A joint subject "this and target Frog".** [1] One sentence whose subject
  is the source together with a target. Cards: Tatsunari, Toad Rider.
- **A counted "can block an additional".** [1] "Can block an additional"
  creature for each of a count. Cards: Kemba's Legion.
- **A labeled pump before the fight.** [1] A conditional pump that comes
  before the fight in the same spell. Cards: Savage Punch.
- **Lethal damage by power.** [1] Lethal damage worked out from power rather
  than toughness. Cards: Zilortha, Strength Incarnate.
- **An emblem's wording.** [1] *(wording)* The emblem's text does not render
  as Oracle has it. Cards: Lolth, Spider Queen.
- **"Assigns combat damage equal to its toughness".** Cards: none named.
- **"If a Rat is attacking".** A condition that some creature of a kind is
  attacking. Cards: none named.

## Counters and tokens

- **Counter kinds the card language lacks.** [17] `CounterKind` is a closed,
  fixed-length list. Kinds reported with no card named: impostor, bait,
  growth, fire, dread, invasion, devotion, eon, night, hope, acorn,
  palliation, hit, hatchling, harmony, isolation, gold, bribery, story, rope,
  slumber, everything, shadow, burden, feeding, saurian, reprieve, hourglass,
  bounty, fury, cell, elixir, takeover, winch, vortex, pain, strife, music,
  descent, cage, vitality, rally, kick, wind, vow, contested, petal,
  bloodline, eyeball, pressure, hoofprint, plague, ritual, tower, filibuster,
  invitation, knowledge, study, pin, blessing, magnet, scream. Cards: Imminent
  Doom (doom); Geyadrone Dihada (corruption); Kaya the Inexorable (ghostform);
  Heliod's Punishment (task); Sensei Golden-Tail (training); Night Dealings
  (theft); Xathrid Gorgon (gorgon); Intrepid Adversary (valor); Arbiter of the
  Ideal (manifestation, on a manifested permanent); Bounty Board; Mathas,
  Fiend Seeker; Bounty Hunter; Staff of the Storyteller; The One Ring;
  Armageddon Clock; Lotus Blossom; Voodoo Doll.
- **Counters of any kind moved, chosen, copied or counted by kind.** [17]
  Moving a counter of any kind; a chosen kind; "the same number and kind";
  another counter of a kind already on the permanent or player; an effect that
  offers a choice among counter kinds to put; acting on each kind separately,
  "for each kind of counter"; a count of counter kinds among permanents; with
  no card named, "three different kinds of counters" as a condition and a
  count of counters of every kind on an object ("counters on it"). Cards:
  Rikku, Resourceful Guardian; Tidus, Yuna's Guardian; Forgotten Ancient;
  Black Panther, Wakandan King; Spike Cannibal; Resourceful Defense;
  Contractual Safeguard (a chosen kind); The Caves of Androzani (a chosen
  kind); Bribe Taker (a chosen kind); Captain Marvel, Apex Avenger ("the same
  number and kind"); Goldberry, River-Daughter (moving a counter of any kind);
  Exotic Pets ("for each kind of counter"); Dismantle (a choice of kind to
  put); Elspeth Resplendent (a choice of kind to put); Animation Module
  (another counter of a kind already there); Aragorn, Company Leader; Storm of
  Forms (a count of kinds among permanents).
- **Experience counters on players.** [8] Cards: Ezuri, Claw of Progress;
  Aang, Airbending Master; Katara, Waterbending Master; Zuko, Firebending
  Master; Toph, Earthbending Master; Azula, Ruthless Firebender; Azlask, the
  Swelling Scourge; Kelsien, the Plague.
- **Counters on exiled cards and a target's counters as last known.** [8]
  Counters put on a card in exile and counted or checked there later, and
  reading the counters a target had when it left. Cards: Kianne, Dean of
  Substance // Imbraham, Dean of Theory (study counters); Altaïr Ibn-La'Ahad
  (memory counters); Etrata, the Silencer (hit counters); Darigaaz
  Reincarnated; Draugr Necromancer; The Animus; Lost Isle Calling; Dismantle.
- **Token descriptions the renderer prints differently from Oracle.** [8]
  *(wording)* A named token printed by its stats ("Vibranium token", "Walker
  tokens", "named Zeppelin"); "creature token named Minor Demon" word order; a
  legendary token named Keimi with a sentence whose subject joins the source
  and that token; a token's colors before the type; a token's abilities as a
  separate "It has" sentence. Cards: T'Challa, the Black Panther ("Vibranium
  token"); Hansk, Slayer Zealot ("Walker tokens"); Lita, Mechanical Engineer
  ("named Zeppelin"); Tarmogoyf Nest; Boris Devilboon (word order); Tatsunari,
  Toad Rider (joined subject); Sand Scout (colors before the type); Drudge
  Spell ("It has" sentence).
- **Rad counters on players, with their mill trigger.** [6] Cards: The Master,
  Transcendent; Mariposa Military Base; Nuclear Fallout; Vault 12: The
  Necropolis; Feral Ghoul; Tato Farmer.
- **Player counters as targets or recipients.** [5] Counters on players as the
  thing an effect targets, moves, removes or adds to; "players can't get
  counters"; "each opponent loses all counters". Cards: Animation Module;
  Etched Slith; Price of Betrayal; Suncleanser (removing counters from a
  player and keeping them off); Final Act ("each opponent loses all
  counters").
- **"Counters among" a group in a count.** [4] *(wording)* Cards: Ferrafor,
  Young Yew; Chong and Lily, Nomads; Moira Brown, Guide Author; Ascendant
  Acolyte.
- **An amount from the counters removed this way.** [2] Removing X counters of
  any kind and scaling an effect "for each counter removed"; counters removed
  from among creatures. Cards: Cemetery Desecrator (X counters of any kind);
  Galloping Lizrog (removed from among creatures).
- **Poison counters counted or given by an amount.** [2] A count of poison
  counters, and poison counters given in a computed number, including "that
  many" from a count just made. Cards: Vishgraz, the Doomhive; Etali, Primal
  Conqueror // Etali, Primal Sickness.
- **Counter durations not yet done.** [2] An effect that lasts "for as long
  as" the object has a counter, in the forms these two cards use. Cards: Liege
  of the Tangle; Woolly Razorback.
- **Aura tokens.** [2] *(wording)* Cards: Scriv, the Obligator; Smoke Spirits'
  Aid.
- **A token an opponent creates, with a follow-up for that opponent.** [1] "An
  opponent creates ... and they scry". Cards: Ingenious Mastery.
- **An oil counter removed this turn.** [1] A record of a counter of a kind
  having been removed this turn. Cards: Churning Reservoir.
- **One of each token.** [1] A token creation replaced by one of each of
  several tokens. Cards: Academy Manufactor.
- **An untargeted distribution by a count.** [1] Counters distributed among
  non-targets, the number set by a count. Cards: Blessing of Frost.
- **A single counter for a land from the graveyard.** [1] Cards: Nissa of
  Shadowed Boughs (its one counter).
- **Attach per created token.** [1] Cards: Reckless Crew.
- **A token created with several named Equipment attached.** [1] Cards: Helm
  of Kaldra.
- **A token with the exiled artifacts' triggered abilities.** [1] Cards: The
  Book of Vile Darkness.
- **Another player investigating for each card.** [1] The affected permanents'
  controller investigates once for each. Cards: Declaration in Stone.
- **Legendary named tokens.** "Create Mowu, a legendary ... token". Cards:
  none named.
- **The Everywhere land token.** Cards: none named.

## Card faces, face-down and merged permanents

- **Face-down exiles with a look permission, a counter or a pile.** [5] Cards
  exiled face down that a player may look at, that carry a counter, or that
  form a pile; Shared Fate's draw replacement. Cards: Apple of Eden, Isu
  Relic; Intet, the Dreamer; Vivien, Champion of the Wilds; The Dragon-Kami
  Reborn // Dragon-Kami's Egg; Shared Fate (draw replacement).
- **Mutate: the remaining pieces.** [5] A "has mutate" quality that filters
  spells; a target count from "times this creature has mutated"; and three
  mutate cards thought writable now that were not tried, with no rule named as
  missing. Cards: Pollywog Symbiote ("has mutate" spell quality);
  Archipelagore (times mutated); Essence Symbiote (not tried); Mysterious Egg
  (not tried); Zagoth Mamba (not tried).
- **Meld with a noncreature, an attacking or a land partner.** [3] A meld pair
  whose other half is not a creature, and meld conditions where the partner is
  attacking or is a land. Cards: Urza, Lord Protector (noncreature partner);
  Mishra, Claimed by Gix; Titania, Voice of Gaea.
- **Choices "as this is turned face up".** [2] A choice or replacement made as
  the permanent is turned face up. Cards: Aquamorph Entity; Vesuvan
  Shapeshifter.
- **Cards put onto the battlefield face down as 5/5 artifact creatures.** [1]
  Cards put from the hand face down with given characteristics other than the
  2/2 default. Cards: Tezzeret, Cruel Machinist.
- **Manifesting cards from hands.** [1] Manifest of cards taken from players'
  hands. Cards: Kozilek, the Broken Reality.
- **A card returned to the battlefield as an Aura.** [1] A creature that dies
  and returns as an Aura with new abilities. Cards: Bronzehide Lion.
- **A link from one Saga chapter's exile to later chapters' "the exiled
  card".** [1] Chapters II and III need the card chapter I exiled; chapter I's
  own `it` works. Cards: The Aesir Escape Valhalla.
- **A flip card returned flipped.** [1] A flip card returned to the
  battlefield already flipped. Cards: Homura, Human Ascendant // Homura's
  Essence.
- **Transform as a lose-the-game replacement.** [1] Losing the game replaced
  by transforming the permanent. Cards: Enduring Angel // Angelic Enforcer.
- **Its own damage this turn.** [1] A count of the damage the permanent itself
  has dealt this turn. Cards: Chandra, Fire of Kaladesh // Chandra, Roaring
  Flame.
- **Seven land cards in hand.** [1] A flip condition revealing seven land
  cards from hand. Cards: Sasaya, Orochi Ascendant // Sasaya's Essence.
- **A "double-faced card" filter.** [1] Cards: Overgrown Pest.
- **"Each battle they protect".** [1] Cards: Joyful Stormsculptor.
- **A granted cast ability.** [1] Cards: Monk Class.
- **The other abilities of Sorin of House Markov.** [1] The entry names the
  card's "other abilities" without saying which. Cards: Sorin of House Markov
  // Sorin, Ravenous Neonate.
- **"Transforms into" triggers.** Cards: none named.

## Turn structure

- **An extra turn with riders tied to that turn.** [4] A delayed trigger at
  "that turn's end step" of the extra turn ("At the beginning of that turn's
  end step, you lose the game."), and "during that turn" effects carried by
  the extra turn. Cards: Alchemist's Gambit (loss at that turn's end step and
  "during that turn" effects); Warrior's Oath; Final Fortune; Last Chance.
- **"Skip your draw step".** [4] Cards: Necrodominance; Infernal Sovereign;
  Damia, Sage of Stone; Island Sanctuary.
- **A payment window before a future step.** [3] A player may pay before a
  later step to avoid a delayed effect. Cards: Quenchable Fire; Nafs Asp;
  Sabertooth Cobra.
- **Untap limits and untap-step choices.** [3] Limits on what untaps during
  the untap step, including a player choosing which kind of permanent untaps.
  Cards: Mungha Wurm; Winter Orb; Storage Matrix (the player chooses which
  kind of permanent untaps).
- **"Each of your postcombat main phases" for "your second main phase".** [3]
  *(wording)* Cards: Brazen Cannonade; Sorin of House Markov // Sorin,
  Ravenous Neonate; Kirri, Talented Sprout.
- **"Those creatures don't untap during their controller's next untap step" in
  Oracle's variants.** [3] *(wording)* Cards: Juvenile Mist Dragon; Mana
  Vapors; Spectral Bears.
- **A trigger at an enchanted player's phases.** [1] "At the beginning of each
  of enchanted player's postcombat main phases": the engine has the extra
  phase, with no card-language form. Cards: Shadow of the Second Sun.
- **An additional beginning phase.** [1] An extra beginning phase added to a
  turn. Cards: Shadow of the Second Sun.
- **An additional combat after the second main phase.** [1] Extra phases
  placed after the second main phase. Cards: World at War.
- **Extra turns by mana value.** [1] Players compare the mana values of
  revealed cards and the winner takes an extra turn. Cards: Timesifter.
- **Restarting the game.** [1] Cards: Karn Liberated.
- **"Since your last turn" damage.** [1] A damage record that runs since the
  controller's last turn. Cards: Invasion of Fiora // Marchesa, Resolute
  Monarch.
- **Hand size at the start of the turn.** [1] Cards: Mindstorm Crown.
- **An opponent chooses a step to skip.** [1] Cards: Fatespinner.
- **"The first combat phase of your turn".** [1] *(wording)* Cards: Tifa,
  Martial Artist.

## Players, life and multiplayer

- **Companion.** [0] Revealing a companion from the sideboard and putting it
  into hand for {3} (CR 702.139a); companion lines are text only today, so
  Lurrus of the Dream-Den and the other companions play as ordinary cards.
  Needs sideboards in games first.
- **Commanders and the command zone.** [15] No commanders or command zone:
  "can be your commander", the times you've cast your commander, eminence,
  color identity, "if you control a commander". Cards: Quintorius, History
  Chaser; Jyoti, Moag Ancient; The Swarmlord; Hatut Zeraze Strike Force; The
  Ur-Sphinx; Inalla, Archmage Ritualist; Commander's Plate; War Room; Will of
  the Abzan; Szat's Will; Command Beacon; Netherborn Altar; Jeweled Lotus;
  Cloudkill; Visions of Ruin.
- **Each player acting or choosing in turn.** [13] Per-player sacrifices,
  exiles and choices, a chosen order, and another player making the choice an
  effect needs. Cards: Catch // Release; Rite of Ruin (a chosen order of
  sacrifices); Restore Balance; Descent into Madness (each player exiles
  permanents and hand cards); Vaevictis Asmadi, the Dire; Thieves' Auction;
  Wheel of Potential; Conundrum Sphinx; Patriarch's Bidding; Pandemonium (the
  creature's controller chooses the damage); Legion's End (reveal and exile by
  name from a hand and graveyard); Wumpus Aberration (another player puts a
  card from their hand onto the battlefield); Plague of Vermin (each player
  paying life in turn).
- **Comparisons with every other player.** [12] The player with the most or
  the least of something, opponents controlling none, and the active player's
  life or permanents. Cards: Wild Mammoth; Thoughtbound Primoc; Monstrous
  Hound; Kezzerdrix; Kavu Runner; Razor Pendulum; Urborg Stalker; Keeper of
  the Light; Oath of Lieges; Selvala, Heart of the Wilds; Sokenzan Renegade
  (the player with the most cards); Loxodon Peacekeeper (control passes to
  "the player with the lowest life total").
- **The number of opponents you have.** [12] As a count, and as the condition
  "unless you have two or more opponents". Cards: Goblin Goliath; Tyranid
  Invasion; Glory to the Empire!; Inspired Sphinx; Rasputin, the Oneiromancer;
  Arterial Alchemy; Heidegger, Shinra Executive; Wolfcaller's Howl;
  Rejuvenating Springs (two or more); Spire Garden (two or more); Bountiful
  Promenade (two or more); Luxury Suite (two or more).
- **Controlling another player or the turn order.** [6] "You control target
  player during that player's next turn." Cards: Mindslaver; Emrakul, the
  Promised End; Opposition Agent; Word of Command; Cruel Entertainment; Aeon
  Engine.
- **Life-total rules.** [5] Life total "can't change"; a floor of 1; "would
  lose the game" replaced; highest life wins. Cards: Teferi's Protection
  ("can't change"); Perch Protection ("can't change"); Ali from Cairo (a floor
  of 1); Lich's Mirror ("would lose the game" replaced); Celestial Convergence
  (highest life wins).
- **Win, loss and life one-offs.** [5] Each needs a rule of its own; which one
  is recorded only for Lolth, Spider Queen. Cards: Sigarda's Splendor; Lolth,
  Spider Queen ("the difference"); Vraska, Betrayal's Sting; Pain's Reward;
  Tamiyo, Collector of Tales.
- **Win and lose conditions the card language lacks.** [4] "You win the game"
  or "loses the game" tied to a condition of the card's own. Cards: Atemsis,
  All-Seeing (a revealed hand with six or more different mana values); Hedron
  Alignment (a card named this in your hand, graveyard, battlefield and
  exile); Immortal Coil (another "lose the game" form); Lich's Mastery
  (another "lose the game" form).
- **"Each other opponent" relative to a damaged one.** [4] Cards: Human Torch;
  Grenzo's Ruffians; Super State; Parapet Thrasher.
- **Bans keyed to what a player did this turn or to a count.** [4] Cards:
  Angelic Arbiter; Lavinia, Azorius Renegade; Inventive Iteration // Living
  Breakthrough; Sen Triplets.
- **Life-total amounts in counts.** [4] *(wording)* "The amount of life you
  gained" without "this turn" and "the life you've lost". Cards: Hurska
  Sweet-Tooth (life gained); Field-Tested Frying Pan (life gained); Betor,
  Ancestor's Voice (life lost); Astarion, the Decadent (life lost).
- **"If it isn't that player's turn".** [4] *(wording)* Cards: Tataru Taru;
  Vision, Synthezoid Avenger; Price of Glory; Breath of the Sleepless.
- **Seats to the left or right.** [3] Cards: Inniaz, the Gale Force; Aminatou,
  the Fateshifter; Barroom Brawl.
- **Team play.** [3] A reference to "your team", teams or teammates. Cards:
  Azra Bladeseeker; Imperial Mask; Nimbus Champion ("your team").
- **"You may have <player> <verb>".** [3] *(wording)* Cards: Najeela, the
  Blade-Blossom; Vrondiss, Rage of Ancients; Elektra, Femme Fatale.
- **"Who" clauses on players.** [2] A group of players picked by a relative
  clause. Cards: Creeping Dread; Bonder's Ornament.
- **"You and that player each draw".** [2] *(wording)* Also "another target
  player". Cards: Black Widow, Intel Expert; Splinter, Aging Champion
  ("another target player").
- **"Their graveyard" printed for "that player's".** [2] *(wording)* Cards:
  Eldritch Pact; Origin of Black Widow.
- **"Each player who drew a card this way".** [2] *(wording)* Cards: Kwain,
  Itinerant Meddler; Snort.
- **A dropped "you".** [2] *(wording)* Cards: Mu Yanling; Curse of Clinging
  Webs.
- **"Of their choice" added or missing.** [2] *(wording)* Cards: Shattergang
  Brothers (added); The Abyss (missing).
- **"Your opponents control" counted in total.** [2] *(wording)* Cards:
  Turbulent Crater; Call the Coppercoats.
- **"During that player's next turn" for controlling a player.** [2]
  *(wording)* The renderer's wording for a control-of-player effect differs
  from Oracle's "during that player's next turn". Cards: Mindslaver; Emrakul,
  the Promised End.
- **Setting a life total.** [1] "Your life total becomes N". Cards: Enduring
  Angel.
- **Each player this creature attacked this turn.** [1] A per-turn record of
  the players a creature attacked; each of them loses the game. Cards: Angel
  of Destiny.
- **A mulligan action.** [1] An action that may be taken any time you could
  mulligan. Cards: Serum Powder.
- **The starting player.** [1] Cards: Forsaken Crossroads.
- **A chosen opponent and "the difference".** [1] Cards: Slithermuse.
- **"Other than that player".** [1] Cards: Curse of Surveillance.
- **"Each of that player's opponents".** [1] *(wording)* Cards: Standstill.
- **"That opponent" as a subject.** [1] *(wording)* Cards: Zhang Liao, Hero of
  Hefei.
- **"You each" as a subject.** [1] *(wording)* Cards: Keen Duelist.
- **"One of their opponents".** [1] *(wording)* Cards: Antagonism.

## Keyword mechanics

- **Keywords granted to spells as they are cast or to the next spell.** [17]
  Cascade; convoke; storm; sunburst; undaunted; casualty to the first spell;
  replicate; emerge; blitz; evoke; split second by mana spent; cascade by
  Treasure mana; flash to the next spell; freerunning. Cards: Sloppity
  Bilepiper; Yidris, Maelstrom Wielder; TARDIS; Flockchaser Phantom; Storm,
  Force of Nature; Solar Array; Lux Artillery; Võx, Child of the Collective;
  Anhelo, the Painter; Hugh, First of Many; Herigast, Erupting Nullkite;
  Henzie "Toolbox" Torre; Ashling, the Limitless; Shadow the Hedgehog; Rain of
  Riches; Ride the Avalanche; Ezio Auditore da Firenze (freerunning).
- **Keywords granted to cards in a graveyard or hand.** [13] Escape; encore;
  jump-start to a target; flashback to all until end of turn; a reduced
  miracle cost; madness; scavenge; with no card named, flashback or warp
  granted to cards in a hand or graveyard. Cards: Underworld Breach; The Grim
  Captain's Locker; The Master of Keys; Desdemona, Freedom's Edge; Sliver
  Gravemother; Wire Surgeons; Graywater's Fixer; Filigree Racer; Backdraft
  Hellkite; Will of the Jeskai; Aminatou, Veil Piercer; Falkenrath Gorger
  (madness); Varolz, the Scar-Striped (scavenge).
- **Keywords that `has`, `gains` and a granting static don't take.** [13]
  Myriad; dethrone; melee; riot; annihilator; "bands with other"; extort;
  toxic, including "toxic 9" in a becomes effect. Cards: Legion Loyalty;
  Cybermen Squadron; Corporeal Projection; Firbolg Flutist; Duke Ulder
  Ravengard; Marchesa, the Black Rose; Adriana, Captain of the Guard; Uncivil
  Unrest; Hideous Taskmaster; Adventurers' Guildhouse; Pontiff of Blight
  (extort to other creatures); Skrelv, Defector Mite (toxic); Monument to
  Perfection (toxic 9 in a becomes).
- **Keyword costs that are variable or not mana.** [9] Echo, evoke, kicker,
  casualty, recover, buyback and madness take only a fixed mana cost. With no
  card named: recover and bestow accept only a mana cost (bestow with collect
  evidence). Cards: Volcano Hellion (echo {X}); Thick-Skinned Goblin (echo);
  Endurance (evoke by exiling a card from the hand); Thieving Skydiver
  ("Kicker {X}. X can't be 0."); Temporal Firestorm ("Kicker {A} and/or {B}");
  Ob Nixilis, the Adversary (casualty on a planeswalker spell, whose copy is a
  permanent copy of the planeswalker); Garza's Assassin (recover with a life
  cost); Walk the Aeons (buyback sacrificing three permanents); Emrakul, the
  World Anew (madness for a non-mana cost).
- **Suspend and time counters given by an effect.** [9] An effect that exiles
  a card with time counters and gives it suspend, including a card exiled as a
  cost; granting exiled cards abilities; delay counters. Cards: Sibylline
  Soothsayer; Kang Prime; Doom's Time Platform; Suspended Sentence; Alaundo
  the Seer; Ertai's Meddling (delay counters); Jhoira of the Ghitu (a card a
  cost exiled); Uvilda, Dean of Perfection // Nassari, Dean of Expression;
  Cosima, God of the Voyage // The Omenkeel.
- **Protection or hexproof from new qualities.** [8] "Protection from each
  color"; a chosen type; "this effect doesn't remove Auras" on a protection
  grant; "activated and triggered abilities"; corruption counters; hexproof
  from a chosen color granted by an ability; hexproof from colors granted to
  the player and their permanents; protection from spells and permanents cast
  this turn. Cards: Spectra Ward ("from each color", "doesn't remove Auras");
  Favor of the Mighty ("from each color"); Riders of Gavony (a chosen type);
  Volatile Stormdrake ("activated and triggered abilities"); Geyadrone Dihada
  (corruption counters); Skrelv, Defector Mite ("hexproof from that color");
  Veil of Summer ("hexproof from blue and from black" for you); Emrakul, the
  World Anew (cast this turn).
- **Keyword lists shared or inherited from other objects.** [7] "The same is
  true for" lists that include landwalk, protection or a condition, shared
  from one set of objects to another; keywords inherited from exiled or
  graveyard cards; keywords shared among creatures. Cards: Concerted Effort
  (shared among creatures); Cairn Wanderer; Death-Mask Duplicant; Eater of
  Virtue; Soulflayer; Bleeding Effect; Altar of the Wretched // Wretched
  Bonemass.
- **Keywords printed in quotes.** [7] *(wording)* Myriad, dethrone, fabricate,
  afterlife, renown and annihilator, when granted or in an `except` block,
  print as quoted abilities. Cards: Muddle, the Ever-Changing; Auton Soldier;
  Dack's Duplicate; Cayth, Famed Mechanist; Afterlife Insurance; Aragorn,
  Hornburg Hero; Flayer of Loyalties.
- **Villainous choice.** [5] Cards: Genesis of the Daleks; Damocles Base;
  Sword of Kang; Sycorax Commander; Dr. Eggman.
- **"For each time this spell was kicked".** [4] A multikicker count used for
  the number of targets or the size of an effect. Cards: Comet Storm; Strength
  of the Tajuru; Voyager Drake; Temporal Firestorm.
- **"Suspended card" in choices, costs and groups.** [4] Cards: Clockspinning;
  Jhoira's Timebug; Rift Elemental; Dust of Moments.
- **Cumulative upkeep whose cost is an effect.** [4] A cumulative upkeep cost
  that chooses, flips a coin or gives away control instead of paying mana or a
  simple cost. Cards: Sheltering Ancient; Jötun Grunt; Herald of Leshrac;
  Karplusan Minotaur.
- **Dungeons.** [4] Venturing into and completing dungeons, and a limit of one
  venture each turn for each opponent. Cards: Acererak the Archlich; Ellywick
  Tumblestrum; Hama Pashar, Ruin Seeker; Keen-Eared Sentry (one venture each
  turn for opponents).
- **Keyword designations read as conditions or references.** [4] Whether a
  creature devoured, exploited or was embalmed; the creatures a permanent
  devoured; an amount read from the creature that was exploited. Cards:
  Hellkite Hatchling ("if it devoured a creature"); Silumgar Scavenger ("if it
  exploited"); Vizier of Many Faces (embalmed); Profaner of the Dead (the
  exploited creature's toughness).
- **The Ring.** [3] "The Ring tempts you" and Ring-bearers. Cards: Frodo,
  Sauron's Bane; One Ring to Rule Them All; Aragorn, Company Leader.
- **Tempting offer.** [3] Cards: Tempt with Immortality; Tempt with
  Reflections; Tempt with Mayhem.
- **A full party condition.** [3] Cards: Nalia de'Arnise; The Destined Black
  Mage; Multiclass Baldric.
- **Attach restrictions.** [3] Limits on what an Equipment or Aura can be
  attached to, and Luxior, Giada's Gift's equip planeswalker. Cards: Konda's
  Banner; Consecrate Land; Luxior, Giada's Gift.
- **A total of a keyword's amount.** [2] "For each point of bushido", an
  amount equal to a creature's total bushido; a total toxic value. Cards:
  Takeno, Samurai General (bushido); Goliath Hatchery (toxic).
- **Filters "with unearth" and "Aura card with enchant creature".** [2] Cards:
  Meticulous Excavation ("with unearth"); Tallowisp ("Aura card with enchant
  creature").
- **Contraptions.** [1] Cards: Steamflogger Boss.
- **The creatures that convoked a spell.** [1] A count or reference over the
  creatures tapped to convoke it, here as the bound on what a dig finds.
  Cards: Knight-Errant of Eos.
- **A keyword with a variable amount per object.** [1] A keyword amount that
  comes from a count: "an additional creature for each Equipment" attached.
  Cards: Kemba's Legion.
- **Loyalty abilities shared between permanents.** [1] Each other planeswalker
  you control having this one's loyalty abilities. Cards: Kasmina, Enigma
  Sage.
- **Time travel.** [1] The time-travel keyword action. Cards: Wibbly-wobbly,
  Timey-wimey.
- **Entwine on "choose two".** [1] Entwine on a spell whose base mode count is
  two. Cards: Kaya's Guile.
- **Per-name cycles this game.** [1] A count of how many times cards of this
  name have been cycled this game. Cards: Yidaro, Wandering Monster.
- **Echo paid.** [1] A trigger or condition on the echo cost being paid.
  Cards: Shah of Naar Isle.
- **The soulbond partner.** [1] An effect that reaches the creature the target
  is paired with. Cards: Joint Assault.
- **Foretold counts and "card with foretell".** [1] Cards: Niko Defies
  Destiny.
- **Madness-paid damage over the same targets.** [1] Cards: Avacyn's Judgment.
- **Emerge from an artifact.** [1] Cards: Crabomination.
- **Offering.** [1] Cards: Patron of the Orochi.
- **Aura swap.** [1] Cards: Arcanum Wings.
- **Join forces.** [1] Cards: Mana-Charged Dragon.
- **Backup targeting.** [1] Cards: Mirror-Shield Hoplite.
- **Counters put by modular.** [1] Cards: Zabaz, the Glimmerwasp.
- **A ninjutsu-like activation.** [1] Cards: Zareth San, the Trickster.
- **Next-time adapt.** [1] Cards: Biomancer's Familiar.
- **"Flying, soulbond" on one line.** [1] *(wording)* Cards: Breathkeeper
  Seraph.
- **Ward costs beyond mana, life, a discard, or one sacrifice.** Collect
  evidence, poison, life equal to power, another sacrifice, an alternative
  ("or pay {2}"), mana plus life. Cards: none named.
- **Keyword mechanics reported with no card named.** Void; tiered; harness; "X
  is your speed" (speed as a count); teamwork's "choose both instead". Cards:
  none named.

## Choices and randomness

- **Random choices.** [19] A mode, an opponent, a target, a creature or a card
  chosen at random, including a random card returned from a graveyard and a
  random pick among cards an effect exiled or chose. Cards: Umaro, Raging Yeti
  (random mode); Cult of Skaro (random mode); The Ruinous Powers (random
  opponent); Ruhan of the Fomori (random opponent); Ursine Monstrosity (random
  opponent); Explosion of Riches (random opponent); The Nipton Lottery;
  Infectious Rage; Tomb Tyrant; Storm of Memories; Mysterious Stranger;
  Capricious Hellraiser (a filtered pick among random exiles, then a copy);
  Ore-Rich Stalactite; Grip of Chaos; Tibalt's Trickery; Outlaws' Merriment
  (random mode); Chef's Kiss (random target); Kheru Lich Lord (a random
  creature card returned to the battlefield); Haphazard Bombardment (an
  untargeted choice of four, then a random destroy).
- **Another player making the choice an effect needs.** [19] An opponent or
  the affected player chooses a target, a sacrifice, a mode, among revealed
  cards, a card in a graveyard, a number, or the permanent to tap, untap,
  return or put a counter on ("target opponent chooses a creature they
  control"); the choose-and-act form is always the controller's. Cards:
  Diaochan, Artful Beauty; Nova Pentacle; Erithizon; Demonic Hordes; Library
  of Lat-Nam; Fatal Lore; Deliver Unto Evil; Animal Magnetism; Covenant of
  Minds; Infernal Denizen; Sin Prodder (an opponent decides what happens to
  your revealed card); Scrounge (a card from a graveyard); Shrouded Lore (a
  card from a graveyard); Drana, the Last Bloodchief (a card from a
  graveyard); The Kami War (a card from a graveyard); Devastating Mastery (a
  permanent); Teferi, Temporal Pilgrim (a permanent); Torment of Venom (a
  permanent); Choice of Damnations (a number, then "all but that many").
- **A chosen or secretly chosen player.** [10] An untargeted "choose an
  opponent" or "choose a player", openly or in secret, that later text reads,
  including "choose an opponent. You and that player each create" and a chosen
  opponent who then makes a decision. Cards: Stalking Leonin; Emissary of
  Grudges; Guardian Archon; Sewer Nemesis; Lost Order of Jarkeld; Triarch
  Stalker; Gluntch, the Bestower; Sylvan Offering (you and that player each
  create); Benevolent Offering (you and that player each create); Sauron's
  Ransom (the chosen opponent then decides).
- **Each player choosing in secret or for themselves.** [10] A number; a card;
  a creature type; a color; war or peace; fame or fortune; friend or foe.
  Cards: Wheel of Misfortune; Menacing Ogre; Stronghold Gambit; Patriarch's
  Bidding; Grave Sifter; Selective Obliteration; Archangel of Strife; Seize
  the Spotlight; Zndrsplt's Judgment; Master of Ceremonies.
- **Choice and name one-offs.** [9] Each needs a choice or naming rule of its
  own; the backlog names the cards without describing it. Cards: Aura Graft;
  Calix, Guided by Fate; Deification; Eerie Ultimatum; Painter's Servant;
  Realmbreaker, the Invasion Tree; Sarpadian Empires, Vol. VII; Teferi, Who
  Slows the Sunset; The Three Seasons.
- **Modal heads beyond "choose one" and "choose two".** [5] "Choose any
  number", "choose one and", "choose three" of six modes, and heads over the
  current limit on modes. Cards: Rankle and Torbran ("choose any number", with
  a this-turn "plus 2" damage increase); Glorfindel, Dauntless Rescuer
  ("choose one and"); Mishra, Lost to Phyrexia ("choose three" of six);
  Planewide Celebration (over the limit); Shadrix Silverquill (over the
  limit).
- **A chosen card name, number, or odd or even, and what reads it.** [4]
  Choosing a card name, a number, or odd or even, including as a spell effect,
  with checks against it: "if a card with the chosen name is revealed", a
  count of cards with the chosen name, and prevention, protection or another
  static keyed to the chosen name. Cards: Dementia Sliver (a card revealed at
  random, "that player discards it" if it has the chosen name); Mindblaze (a
  count of cards with the chosen name); Gideon's Intervention (prevention);
  Runed Halo (protection).
- **"Unless" paid with something other than mana.** [3] "Discards two cards or
  sacrifices" with a repeat, "has it deal N damage to them", and "unless that
  player pays {3}" for each object of a group. Cards: Remorseless Punishment
  (discard or sacrifice, repeated); Blazing Salvo (damage to them); Cut the
  Tethers (a payment for each object).
- **A separate choice for each member of a set.** [3] One choice made per
  revealed card, per basic land type, or per mana value. Cards: Moonlight
  Bargain (per revealed card); Sundering Titan (per basic land type); Queen
  Kayla bin-Kroog (one card for each of several mana values).
- **Piles.** [2] Cards or permanents separated into piles and a player
  choosing one: a player's permanents split into two piles with one
  sacrificed, and per-player splits into three piles with one chosen at
  random. Cards: Liliana of the Veil (two piles, one sacrificed); Whims of the
  Fates (three piles each, one at random).
- **"Choose a card type".** [2] A chosen card type used by later effects,
  including protection from it. Cards: Alrund, God of the Cosmos; Serra's
  Emissary (protection from the chosen type).
- **A guess.** [2] A player or an opponent guesses a hidden fact and the
  effect branches on whether the guess is right. Cards: Gollum, Scheming
  Guide; Liar's Pendulum (an opponent's guess).
- **"You may roll again" and a modified roll.** [2] A die roll that can be
  repeated, and a roll with a modifier subtracted or added. Cards: Delina,
  Wild Mage; The Deck of Many Things.
- **X chosen on resolution.** [2] A number the controller picks as the effect
  resolves (tap X untapped Myr, reveal X cards), not an X in a cost. Cards:
  Myr Battlesphere; Nightshade Assassin.
- **An as-enters choice feeding a copy, an attachment or abilities.** [2] A
  creature or permanent chosen as the permanent enters, which it then copies,
  attaches to or takes abilities from. Cards: Metamorphic Alteration; Scheming
  Fence.
- **Modes as parameters of one sentence.** [2] Modes under a head that carries
  a sentence shared by all of them, each mode supplying only a parameter such
  as a token description. Cards: Genku, Future Shaper (each mode names a token
  to create); Wild Shape.
- **A choice between alternatives inside one effect.** [2] "Both gain your
  choice" of one keyword from a list for two creatures, "+X/+X or -X/-X" as a
  choice, and a choice among three keywords or counter kinds printed with
  commas. Cards: Ballroom Brawlers ("both gain your choice"); Liliana of the
  Dark Realms ("+X/+X or -X/-X").
- **Reveal-and-choose forms.** [2] Forms of revealing cards and choosing among
  them that the existing reveal-and-choose does not cover. Cards: Distended
  Mindbender; Talara's Bane.
- **Exact values of X as conditions, with "do all of the above".** [1] "If X
  is 1 / 2 / 3" each with its own effect, and X of 4 or more doing all of
  them. Cards: Multiple Choice.
- **A chosen opponent and card name with a draw trigger.** [1] "Choose an
  opponent and a card name" as it enters; the chosen player reveals each card
  they draw, with a trigger on that player drawing the named card. Cards:
  Booby Trap.
- **Noting a creature type.** [1] "Note a creature type that hasn't been
  noted" kept on the permanent for later. Cards: Long List of the Ents.
- **For each 1 life lost, a choice across zones.** [1] Exiling a permanent you
  control or a card from your hand or graveyard for each 1 life lost. Cards:
  Lich's Mastery.
- **"Choose two colors".** [1] A choice of two colors that later text reads.
  Cards: Tablet of the Guilds.
- **A permanent sharing a card type with the entering permanent, chosen by its
  controller.** [1] The entering permanent's controller chooses the permanent
  that shares a type with it. Cards: Confusion in the Ranks.
- **A number chosen at random, with protection from mana values.** [1] The
  random number sets the mana value the protection reads; protection is from
  each of the other mana values. Cards: Haktos the Unscarred.
- **"Flip that many coins".** [1] A counted number of coin flips. Cards:
  Yusri, Fortune's Flame.
- **"If you lose the flip" as a condition.** [1] A coin-flip outcome used as a
  condition on a later effect, on an ability that also checks "if this
  permanent is on the battlefield" (the source still being there). Cards:
  Frenetic Sliver.
- **You choosing the greatest-power creature a target opponent controls.** [1]
  The spell's controller, not the opponent, picks among the tied creatures.
  Cards: Fall of the Impostor.
- **"Choose land or nonland".** [1] A two-way choice that a reveal-until then
  reads to decide which card to keep. Cards: Abundant Harvest.
- **"You choose for each player".** [1] A conditional change of who makes each
  player's choice. Cards: Mythos of Snapdax.
- **An untargeted creature chosen on resolution as a recipient.** [1] A
  creature chosen as the effect resolves, then given an effect; here on the
  back face. Cards: Kitsune Mystic.
- **Choose-then-return.** [1] A choice of a creature card followed by
  returning it. Cards: Cauldron's Gift.
- **Bidding.** [1] Players bid against each other and the effect reads the
  high bid. Cards: Pain's Reward.
- **The type chosen as the spell is cast.** [1] The existing form passes the
  gate but carries the wrong meaning. Cards: Selective Snare.

## Counts, conditions and one-off effects

- **Counts and amounts the language lacks, one per card.** [20] Each card
  needs a count or variable amount of its own. Also named without a card: "the
  number of times you descended" and a spell's number of colors. Cards: Curse
  of Surveillance (Curses attached to a player); Vraska, Betrayal's Sting
  ("fewer than nine ... equal to the difference" in poison counters); Ellywick
  Tumblestrum (differently named dungeons you've completed); Ulamog, the
  Defiler (the greatest mana value among cards in exile, used for annihilator
  X; half a library); Drown in the Loch (cards in the target's controller's
  graveyard); Lullmage's Domination (the same graveyard as a bound); Odric,
  Blood-Cursed (distinct keyword abilities among creatures you control); One
  Ring to Rule Them All (the Ring-bearer's power); Goliath Hatchery (a
  creature's total toxic value); Willowdusk, Essence Seer (the greater of two
  counts); Soul Separator (independent X and Y; a sized token holds one
  number); Borborygmos and Fblthp ("twice that much"); Locket of Yesterdays
  (cards in a graveyard with the same name as the spell); Lethal Exploit (a
  count taken as the spell was cast); Knight-Errant of Eos (the creatures that
  convoked the spell); Din of the Fireherd (a sacrifice count taken from a
  counted value; the form doesn't parse); Soul Foundry; Unleash the Inferno;
  Reckless Crew; Righteous Authority.
- **A filter that reads an earlier card's characteristics.** [15] Effects and
  filters that read the name, types or colors of a card exiled with the
  source, or that "share a card type with" it or with a permanent sacrificed
  earlier in the effect or as a cost. Cards: Thought Prison; Mirror Golem;
  Cemetery Illuminator; Cemetery Prowler; Resplendent Marshal; Harness the
  Storm; Fatal Grudge; Cloudstone Curio; Mirror Box; Chrome Replicator; Pyre
  of Heroes; Tajuru Paragon; Braids, Arisen Nightmare; Reweave;
  Spirit-Sister's Call.
- **Counts of this turn's tallies.** [14] An amount counted over what has
  happened this turn that the engine does not track: damage dealt to
  opponents; opponents dealt damage; spells your opponents cast; tokens you
  created; cards put into graveyards; players who lost life; total mana value
  of spells you cast; cards an opponent drew; energy paid or lost; creatures
  that dealt combat damage; landfall-style counts. Cards: Gnoll War Band;
  Estinien Varlineau; Delightful Discovery; Thalisse, Reverent Medium; Fraying
  Sanity; Asmira, Holy Avenger; Reaper's Scythe; Call Forth the Tempest;
  Rootha, Mastering the Moment; Thought Sponge; Blaster Hulk; Indulge //
  Excess; Moraug, Fury of Akoum; You've Been Caught Stealing ("for each
  opponent who was dealt damage"; also needs "each creature blocks this turn
  if able").
- **Condition wordings.** [12] *(wording)* One condition each that the
  renderer does not print as Oracle does. Cards: Durkwood Tracker ("if this
  creature is on the battlefield"); Chain Assassination ("another creature
  died"); Combat Celebrant (hasn't been exerted); Hallowed Respite ("it
  entered under your control"); Instrument of the Bards ("if that card is
  legendary"); Obscura Ascendancy ("if its mana value is equal to"); Lost Isle
  Calling (last-known verse counters); Koll, the Forgemaster ("if it was
  enchanted or equipped"); Vizier of Deferment ("attacked or blocked this
  turn"); Invasion of Pyrulea // Gargantuan Slabhorn (a double-faced card);
  Colfenor's Urn (three or more cards exiled with this); Bortuk Bonerattle
  ("Otherwise, put it into your hand" for a graveyard target).
- **Reflexive and "this way" references.** [12] *(wording)* The card is
  expressible but the reference to what the effect just did is not printed as
  Oracle prints it. Cards: Calibrated Blast; Serum-Core Chimera; Invasion of
  Tarkir // Defiant Thundermaw; Cemetery Desecrator; Cerebral Eruption;
  Unleash the Inferno; Rally the Horde; Plumb the Forbidden; Pharika's Spawn;
  Dragon's Fire; Shilgengar, Sire of Famine; Profaner of the Dead (the
  exploited creature's toughness).
- **Aura and Equipment attachments.** [11] Attaching, moving and reattaching
  Auras and Equipment in shapes the language lacks, and filters on Auras by
  what they are attached to. Cards: Academy Researchers; Artificer's Hex;
  Bronzehide Lion; Daybreak Coronet; Glamer Spinners (all Auras on a permanent
  moved to another with the same controller); Simic Guildmage; Nettlevine
  Blight; Umbra Mystic; Murderous Spoils; Halvar, God of Battle // Sword of
  the Realms; Miracle Worker (an Aura attached to a creature you control).
- **Conditions the language lacks, one per card.** [9] Also named without a
  card: a condition on X ("if X is 10 or more"). Cards: Chrome Replicator (a
  same-name check among permanents you control); Monument to Perfection ("nine
  or more lands with different names"); Counterbalance (a spell's mana value
  compared with a revealed card's); Acererak the Archlich ("if you haven't
  completed Tomb of Annihilation"); Isildur's Fateful Strike ("if its
  controller has more than four cards in hand"); Happily Ever After (six card
  types among permanents and graveyard); Creeping Dread (whether cards
  discarded by different players share a type); Atemsis, All-Seeing (different
  mana values among revealed cards); Equinox (an "if it ..." check on the
  spell to be countered).
- **A total or count over the things an effect just handled.** [9] An amount
  read from the objects the effect exiled, tapped, sacrificed, discarded,
  destroyed or targeted, or from the counters it removed. Cards: Stitcher
  Geralf; Catti-brie of Mithral Hall; Sensational Spider-Man; Urge to Feed
  (creatures tapped this way); Bound // Determined (the colors of the creature
  sacrificed this way); Soulblast (the total power of the sacrificed
  creatures); Nahiri's Wrath (the total mana value of the cards discarded this
  way); Command the Dreadhorde (a count over the spell's targets); Builder's
  Bane (each player's own artifacts destroyed this way).
- **"That spell's controller" and other recipients.** [9] *(wording)* The
  recipient of an effect is not printed as Oracle names it. Cards: Bonecrusher
  Giant // Stomp; Diffusion Sliver; Swans of Bryn Argoll; Righteous Authority;
  Biomantic Mastery ("another target player"); Bottled Cloister (an owner
  filter); Kaya, Orzhov Usurper (an exile count); Nissa, Worldwaker (searched
  lands); Winds of Abandon (the overload batch).
- **A later reference to the group an effect just handled.** [5] A follow-up
  effect on, or damage dealt by, the objects an earlier part of the effect
  affected. Cards: Rise and Shine (the group that became creatures this way,
  under overload); Fangs of Kalonia (the group affected this way under
  overload); Aurelia's Fury (the creatures and players dealt damage this way);
  Alpha Brawl (an earlier group as a damage source); Master of the Wild Hunt
  (damage dealt by a tapped group).
- **An "unless" whose way out is not a mana payment.** [4] "Unless they
  sacrifice another ..." and "unless its controller has ~ deal N damage to
  them". Cards: Torment of Venom (sacrifice another permanent); Grip of
  Amnesia (its controller does something other than pay); Blazing Salvo (has
  it deal damage to them); Dwarven Scorcher (has it deal damage to them).
- **"Repeat this process" loops.** [4] An open "repeat this process",
  repeating while a condition holds, and one process run again for each of
  several card types. Cards: Grist, the Hunger Tide (open repeat); Scalpelexis
  (while the exiled cards share a name); Linessa, Zephyr Mage ("then repeats
  this process for an artifact, an enchantment, and a land"); Demonlord
  Belzenlok (a count across the repeated passes).
- **Conditions on this turn's or this game's history.** [4] Facts about
  earlier events that the engine does not record. Cards: Vizier of Deferment
  ("attacked or blocked this turn" on an object); Mindstorm Crown ("no cards
  in hand at the beginning of this turn"); Chain Assassination (a creature
  other than the target died this turn); Yidaro, Wandering Monster ("cycled a
  card named X N or more times this game").
- **Per-object "unless that player pays".** [2] A payment asked once for each
  object the effect would handle. Cards: Cut the Tethers; Sword-Point
  Diplomacy.
- **Untapping chosen permanents and tapping the others.** [1] Untapping the
  chosen permanents you control and tapping the rest. Cards: Teferi, Who Slows
  the Sunset.
- **Each opponent exiling their greatest-power creature, with damage equal to
  its power.** [1] `each opponent exiles 1 creature with greatest power per
  player` prints "they control" before the comparison, and the damage equal to
  the exiled creature's power is missing. Cards: Olórin's Searing Light.
- **A rider after countering an ability.** [1] After countering an ability,
  its source's abilities can't be activated this turn. Cards: Trickbind.
- **An `instead` amount that keeps divided targets.** [1] The larger amount
  replaces the smaller one while the damage stays divided among the same
  targets. Cards: Shatterskull Smashing // Shatterskull, the Hammer Pass.
- **Damage to a player and each creature they control with a revealed-land
  return.** [1] The amount comes from a revealed card, and the spell returns
  to hand if a land was revealed. Cards: Cerebral Eruption.
- **"Counter all spells with those names".** [1] Countering every spell that
  shares a name with any of a set of exiled cards. Cards: Grimoire Thief.
- **An ability of a spell activated while it is on the stack.** [1] Cards:
  Lightning Storm.
- **Doubling X on the stack.** [1] Doubling the value of X of a spell or
  ability. Cards: Unbound Flourishing.
- **The creature a destroyed Equipment was attached to.** [1] A reference to
  what the Equipment was attached to before it was destroyed. Cards: Unforge.
- **The creature with the least power.** [1] A superlative choice among
  creatures on the battlefield. Cards: Porphyry Nodes.
- **A negated condition on the last exiled card.** [1] Repeating a process
  unless the last card exiled fails a test. Cards: Rally the Horde.

## Wording families and the rest

- **One-off wordings.** [27] *(wording)* Each card needs its own renderer rule
  or a form that prints the Oracle text. Cards: Aberrant Mind Sorcerer (d20
  rows); Aurelia's Fury; Banish into Fable; Blood on the Snow; Blood
  Scrivener; Cauldron's Gift; Curse of Leeches // Leeching Lurker; Defiant
  Vanguard; Endbringer's Revel ("Any player may activate this ability but only
  as a sorcery"); Forsworn Paladin (mana spent to activate); Imminent Doom;
  Kogla and Yidaro; Liege of the Tangle; Loathsome Troll; Mythos of Nethroi;
  Mythos of Snapdax; Mythos of Vadrok; Paladin of Prahv (forecast);
  Ratonhnhaké꞉ton; Refraction Trap; Roar of Jukai (a splice cost paid by an
  opponent); Sanctum of All; Sensei Golden-Tail; Tamiyo, Field Researcher (a
  delayed "whenever" over several targets); The Aesir Escape Valhalla; Urza,
  Lord Protector (meld); Vraska, Betrayal's Sting.
- **Two statics, effects or durations in one sentence, or the reverse.** [19]
  *(wording)* Oracle joins two statics, effects or durations in one sentence
  where the renderer writes two, or splits what the renderer joins. Cards:
  Legion Warboss; Doors of Durin; Lightning Runner ("If you pay"); Nahiri,
  Storm of Stone; Arlinn, the Pack's Hope // Arlinn, the Moon's Fury; Liliana
  of the Dark Realms; Life and Limb; Grand Master of Flowers; Glorfindel,
  Dauntless Rescuer ("choose one and"); Wild Shape; Colfenor's Urn; Spectral
  Shield; Tribal Golem; Tek; Vow of Flight; Varchild, Betrayer of Kjeldor;
  Tsagan, Raider Warlord; Persistent Constrictor; Ultimate Nullification.
- **How a card refers to itself.** [16] *(wording)* The card's name where
  Oracle says "it" or "this creature" and the reverse; the full name against
  the short name; the source noun on a non-creature. Cards: Ivora, Insatiable
  Heir; Eshki, Temur's Roar; Evereth, Viceroy of Plunder; Vulshok Factory;
  Chaos Harlequin; Hecatomb; Magmasaur; Bellowing Fiend; Time Bomb; Electric
  Seaweed; Tribble Cluster; Aisha of Sparks and Smoke (full against short
  name); Gregor, Shrewd Magistrate (full against short name); Hansk, Slayer
  Zealot (full against short name); Serpent Generator ("this token"); Inspired
  Skypainter // Maestro's Gift (the source noun).
- **Back-references naming the wrong noun or pronoun.** [15] *(wording)* The
  renderer prints "that creature", "it" or "those creatures" where Oracle
  names something else. Cards: Ankh of Mishra ("that land's controller"); Mana
  Drain ("that spell"); Diffusion Sliver ("that spell or ability"); Captain
  America, Team Leader ("that Hero"); She-Hulk, Wallbreaker ("that Hero"); The
  Ever-Changing 'Dane ("the sacrificed creature" not printable); Cleaver Skaab
  (the same); Felothar the Steadfast ("its power"); Minsc & Boo, Timeless
  Heroes ("its power"); Wondrous Crucible ("it" for "that card" or "the
  copy"); Spellbinder (the same); Sneak Attack ("that creature" for "the
  creature" or "the token"); Gyrus, Waker of Corpses (the same); Loki, God of
  Lies ("those creatures" for a single target); Energy Arc (the same).
- **Filter wordings.** [14] *(wording)* The order and form of the qualities in
  a filter. Cards: Herald's Horn (the quality after "you cast", as in
  "Creature spells you cast of the chosen type"); Imoti, Celebrant of Bounty;
  Archon of Valor's Reach; Psychic Allergy; Renewed Solidarity; Dauthi
  Warlord; Long-Lost Lances ("creatures you control that are equipped" or
  "enchanted or equipped"); Reyav, Master Smith (the same); Dogmeat, Ever
  Loyal (the same); Halvar, God of Battle (the same); Scrap Trawler (the
  placement of "with lesser mana value"); Kozilek, the Great Distortion (the
  filter on its discard cost); Alistair, the Brigadier ("historic permanents"
  in a count); Academy Elite ("instant and sorcery cards" in a count).
- **Commander wordings.** [13] *(wording)* Phrases about commanders that the
  renderer does not print as Oracle does. Cards: Jeska's Will ("if you control
  a commander as you cast this spell"); Akroma's Will (the same); Klauth's
  Will (the same); Will of the Mardu (the same); Nexus Mentality (the same);
  Loyal Subordinate ("your commander"); Loyal Drake ("your commander"); Vivi's
  Persistence ("your commander"); Ancestral Communion ("your commander");
  Ironsoul Enforcer ("or a commander you control"); Jocasta, Automaton Avenger
  (the same); Cultist of the Absolute (difference not recorded); Sanctum of
  Eternity (difference not recorded).
- **Where a "for each" clause, duration or timing is placed.** [9] *(wording)*
  A leading "For each X, <effect>" and its reverse; a leading or trailing
  duration or timing. Cards: Captain America, Liberator; Release to Memory;
  Canoptek Scarab Swarm; Murmuration; Woodvine Elemental; Big Apple, 3 A.M.
  (the reverse placement); Kry Shield (duration or timing); Barbed Wire
  (duration or timing); Basandra, Battle Seraph (duration or timing).
- **Pronouns and possessives.** [8] *(wording)* "him", "she", "they" in place
  of the self-reference the renderer prints, "he"/"she" not reaching
  possessives and counts, and other possessives that differ from Oracle.
  Cards: Bob, Reluctant HYDRA Agent ("his owner's"); Toph, Greatest
  Earthbender ("cast her"); Kes, Evolving Telepath ("on her"); Fang, Roku's
  Companion; Aberrant Mind Sorcerer; Mishra, Claimed by Gix; Titania, Voice of
  Gaea; Loathsome Troll.
- **"All" against "each" and plural groups.** [8] *(wording)* The renderer's
  quantifier or plural differs from Oracle. Cards: Bedlam ("All creatures" for
  "Creatures"); Song of Serenity (the same); Alms Beast; Galadriel's
  Dismissal; Vulture, Feathered Fiend ("on each of those creatures"); Jorn,
  God of Winter; Kaya's Guile ("all opponents' graveyards"); Allosaurus
  Shepherd.
- **Lists of types.** [8] *(wording)* "X, Y, or Z" printed "X or Y or Z" or
  split, and "and/or" lists. Cards: Thurid, Mare of Destiny; Fíli and Kíli,
  Joyous; Gallifrey Council Chamber; Vision, Spectral Synthezoid; Swarmyard
  Massacre; Relic of Sauron ("and/or"); Unfinished Business ("and/or"); Eivor,
  Wolf-Kissed ("and/or").
- **Amount wordings.** [8] *(wording)* How an amount is phrased or where it is
  placed. Cards: Jack of Hearts, Volatile Hero ("damage equal to" against
  "where X is"); Superior Numbers (the same); Pyromancy (the same); Arwen,
  Weaver of Hope (the same); Food Chain ("1 plus" and "minus one"); Volcanic
  Wind ("X is fixed as you cast"); Fire Nation Turret ("fifty" as a word);
  Knuckles the Echidna ("thirty" as a word).
- **Small grammar and spelling differences.** [8] *(wording)* Tense, irregular
  plurals, capitals and stray words. Cards: Aerith, Last Ancient ("you
  gained"); Gunner Conscript ("if it was enchanted"); Serendib Djinn ("if you
  sacrifice"); Thurid, Mare of Destiny ("Pegasi"); Elvish Dreadlord (capital
  after a comma in "non-Elf"); Captain America, Unbowed (capital in
  "Soldiers"); Gandalf, Party Guest ("you may may"); RMS Titanic ("and"
  printed for ", then").
- **"An additional {B}" or "additional cards".** [4] *(wording)* Cards: Black
  Mana Battery; Red Mana Battery; Curse of Obsession; Malignant Growth.
- **Forms that gate with the wrong meaning.** [4] The text round-trips but the
  form means something else; what differs is not recorded. Cards: Hofri
  Ghostforge; Thief of Existence; Mindclaw Shaman; Nightshade Assassin.
- **Cards listed without a description of what is missing.** [3] Cards:
  Chandra's Regulator (its discard clause is not expressible); Xathrid Gorgon;
  Apple of Eden, Isu Relic.
- **Names not in the card data snapshot.** [2] *(fault)* The names are
  ambiguous and no blocking feature is recorded. Cards: Summon; Sidequest.
- **Noted values.** [2] A value noted as the permanent enters or by an effect,
  read back later. Cards: Long List of the Ents; Sigarda's Splendor.
- **The card snapshot's Oracle text lacks an eternalize line.** [1] *(fault)*
  The stored Oracle text for the card is missing its eternalize ability.
  Cards: Sinuous Striker.
- **Restarting the game.** [1] Cards: Karn Liberated.
- **Your commander.** [1] A reference to your commander as an object. Cards:
  Tome of Legends.
- **A mulligan action.** [1] Cards: Serum Powder.
- **Wording near-misses where the renderer is a few words off Oracle.**
  *(wording)* The card is expressed and the rendered text differs. Forms
  named: "your team controls", "defending player may pay", "that player or
  that planeswalker's controller", "you may have enchanted creature fight",
  "gains flying and toxic 1", trailing "also ... if" clauses, "Choose target
  creature. You gain life equal to its power" as one sentence, "two times X",
  "When you cast your next", "their other creature types", "Return it to your
  hand" after a put, a card filter with two nouns in a cost. Cards: none
  named.

## Faults reported with no card waiting

Reported by card agents and not checked. Confirm each, then move it to
`KNOWN-ISSUES.md` or delete it.

- **"This creature or equipped creature" as a leaves or dies trigger's
  subject.** *(fault)* It still sees only the equipped creature, not the
  source (the attack, block and damage forms see both). No card known. Cards:
  none named.
- **Scenario runner: declining a library search.** *(fault)* `choose done`
  doesn't decline a library search; `choose decline` does, and SYNTAX names
  neither (`scenarios/m5/bugs18-search-decline.scn`). `illegal ... choose "X"`
  never fires at a library search's decision. Cards: none named.
- **Scenario runner: optional casts and takes can't be declined.** *(fault)* A
  "you may cast the exiled card" (`decline` and `choose done` don't reach
  `cast_among`'s offer), a "you may cast the copy", a "you may choose a card
  from it" or an optional take can't be declined; a "cast from exile" offer is
  always accepted. Those cases are untested. Cards: none named.
- **Scenario runner: `illegal` with a `mode`.** *(fault)* `illegal ... cast
  "X" mode N` doesn't test that mode's targets or that mode N is offered (it
  judges the plain cast), and `illegal ... trigger "X" mode M` fails the
  scenario ("mode M is not available") instead of passing. Cards: none named.
- **Scenario runner: `illegal` passes on a declined or absent target.**
  *(fault)* `illegal activate ... x N targeting` passes when X has no legal
  target; `illegal cast ... targeting` with two "up to one" targets passes an
  illegal first target as declined. Cards: none named.
- **Scenario runner: timing of `illegal` casts and `tapped` setup.** *(fault)*
  An `illegal ... cast "X"` of a card exiled with a permanent is found only
  while the card is in exile, and a line at the same step as the spell that
  exiles it fires while that spell is still on the stack; a permanent set up
  `tapped` untaps in the untap step unless the scenario starts later. Cards:
  none named.
- **Scenario runner: permanents of one name can't be told apart.** *(fault)* A
  bare token name takes the first token of that name ("Spirit" is the 0/0);
  `activate` can't tell two permanents of one name apart. Cards: none named.
- **Scenario runner: a mana ability can't be scripted as an action.**
  *(fault)* The engine offers none at priority; it taps for mana while paying.
  Cards: none named.
- **Scenario runner: `x N` on a spell cast by a trigger isn't passed on.**
  *(fault)* No corpus card pays X for such a cast. Cards: none named.
- **Scenario runner: a fused or aftermath spell's targets can't be scripted.**
  *(fault)* `cast_needs` reads the split card's root definition. Cards: none
  named.
