# Triage of KNOWN-ISSUES.md section 2 against the 1.0 bar

Made on 2026-12-18 at commit 12a8797d8, for the Correctness item in
`docs/v1-requirements.md`: "is this likely to come up in a real competitive
match?" Each of the 191 entries then in section 2 has a verdict. Of them 1
was YES, 12 MAYBE and 178 NO. Entries with NO are the ones to name in the
release notes; an entry fixed since is gone from KNOWN-ISSUES.md.

Play judgements ("staple", "fringe", "unplayed") are from knowledge of the
2024 to 2026 Modern metagame, not from play-rate data. Legality is from
`data/formats/legality.tsv` (snapshot 2026-12-01). Fix sizes are guesses
from the entry text.


Legality from data/formats/legality.tsv (snapshot 2026-12-01), third character = Modern.

## Casting and costs

### Soulless Jailer doesn't stop a cast made by an effect.
- Cards: Soulless Jailer: legal, occasional colourless/artifact sideboard card against graveyard and cascade decks, fringe; Grafdigger's Cage: legal, sideboard card, but it bans graveyards and libraries, and no Modern effect casts from those (cascade and discover cast from exile); cascade (Living End, Crashing Footfalls): staples. Drannith Magistrate, the usual anti-cascade card, uses a different check (`play_from_banned`), which effect casts do check (scenarios/modern/living-end.scn), so it isn't affected.
- Line: Jailer against a cascade into Living End or Footfalls is an ordinary sideboard line, but Jailer is rarely played. (Living End's return is also stopped by Jailer's other clause, which does work.)
- Verdict: MAYBE
- Fix size: S (`exile_castable_as` checks `play_from_banned` but not `cast_from_banned_as`)

### A play permission over exiled cards with a spell filter judges the whole card.
- Cards: the linked-exile "cast <filter> spells from among cards exiled with this" cards in cards/ (Arcane Bombardment, Hellcarver Demon, Jeleva, Kaho, Collected Conjuring, Epic Experiment, Boiling Rock Rioter and others): legal or not, none sees Modern play.
- Line: needs an Adventure, MDFC or split card exiled under a filtered permission; none of the permission sources is played.
- Verdict: NO
- Fix size: S

### The offer for "costs {1} less for each creature tapped this way" may come with no payable X.
- Cards: Explosive Singularity: legal, unplayed.
- Line: the bad offer only rewinds; it needs an unplayed card.
- Verdict: NO
- Fix size: S

### Carth the Lion's extra loyalty counter is put on before the rest of the cost.
- Cards: Carth the Lion: legal, unplayed; Vorinclex, Monstrous Raider: legal, unplayed in Modern; Liliana of the Veil: legal, fringe now.
- Line: needs Carth and Vorinclex together.
- Verdict: NO
- Fix size: S

### Inferno Trap judges a source as a creature when it first dealt damage.
- Cards: Inferno Trap: legal, unplayed; Sarkhan the Masterless: legal, unplayed; Chandra, Torch of Defiance: legal, fringe.
- Line: contrived three-card line.
- Verdict: NO
- Fix size: S

### Karn's Sylex doesn't stop paying life to cycle.
- Cards: Karn's Sylex: legal, essentially unplayed 2024-26; Street Wraith: legal, played in some Living End lists (staple-ish there).
- Line: needs Sylex across from a Wraith deck; Sylex sees no real play.
- Verdict: NO
- Fix size: S

### A split card in a graveyard can't be cast through a granted way.
- Cards: Underworld Breach: banned in Modern; Snapcaster Mage: legal, fringe to occasional in UR/Jeskai control; Fire // Ice: legal, fringe in UR lists; Wear // Tear: legal, sideboard card in Boros/Zoo; Past in Flames (Ruby Storm) grants flashback too, but Storm plays no split cards.
- Line: Snapcaster on a split card in the graveyard is a real line, but the decks that play both are rare now.
- Verdict: MAYBE
- Fix size: M (it also needs scenario support for naming a split half in the graveyard)

### A cast ban's mana value counts X as 0 except where an X cap is written for it.
- Cards: Sanctum Prelate: legal, unplayed; Gaddock Teeg-style bans: unplayed in Modern; Lavinia (works): fringe.
- Line: no played Modern ban by mana value is affected.
- Verdict: NO
- Fix size: M

### A cast is offered at the cost the card has before it leaves its zone.
- Cards: Molten Monstrosity: legal, unplayed; Empyrial Plate: legal, unplayed.
- Line: needs a cost that changes when the card itself leaves its zone; I know of no played Modern card where that happens (domain, affinity and delve costs don't change that way).
- Verdict: NO
- Fix size: L (the entry says it is the priority listing's hot path)

### A static free cast is offered from the hand only, and not for split, Adventure or modal double-faced halves.
- Cards: Omniscience, Dracogenesis, Weftwalking: legal, unplayed in Modern.
- Line: needs an unplayed enabler.
- Verdict: NO
- Fix size: M

### A card with its own alternative cost is not offered a permanent's granted one.
- Cards: Force of Will: not Modern-legal; Leyline of Mutation: legal, unplayed.
- Line: no played Modern card grants an alternative cost in a way this touches.
- Verdict: NO
- Fix size: S

### X is capped at 30.
- Cards: any X spell; no Modern deck pays X > 30.
- Line: doesn't come up in real games.
- Verdict: NO
- Fix size: S

### A card cast by "You may cast this card from your graveyard" counts as cast with flashback and as having a flashback cost.
- Cards: Gravecrawler: legal, unplayed; Skaab Ruinator: legal, unplayed.
- Line: needs an unplayed self-recasting creature plus an effect that checks for flashback.
- Verdict: NO
- Fix size: S

### Sanctum Prelate's ban judges the printed mana value with X as 0.
- Cards: Sanctum Prelate: legal, unplayed.
- Line: unplayed card.
- Verdict: NO
- Fix size: S

### "A cost that contains {C}" or "{X}" is judged on the printed cost.
- Cards: none named; the cards that check this ({X}-matters copy effects, {C}-matters effects) are fringe or unplayed in Modern. Unsure whether any played Eldrazi card reads "contains {C}" (I don't think Eldrazi Temple or Ugin's Labyrinth do: they restrict mana).
- Line: needs a cost that changes between printed and paid, plus a fringe checker.
- Verdict: NO
- Fix size: M

### A card cast by a granted retrace or jump-start skips its own mandatory additional cost.
- Cards: no played Modern card grants retrace or jump-start.
- Line: contrived.
- Verdict: NO
- Fix size: S

### "The first creature spell each turn costs less" judges earlier spells by their printed characteristics.
- Cards: "first creature spell each turn" reducers are fringe in Modern; the fault also needs an earlier spell whose type changed (a face or a Leyline).
- Line: contrived.
- Verdict: NO
- Fix size: M

### Two permissions for the top card of the library: only one is used.
- Cards: Vivien, Monsters' Advocate: legal, unplayed in Modern; Bolas's Citadel: legal, unplayed in Modern.
- Line: needs both.
- Verdict: NO
- Fix size: M

### Bruenor Battlehammer's free equip waives only the mana.
- Cards: Bruenor Battlehammer: legal, unplayed in Modern; Demonmail Hauberk: legal, unplayed.
- Line: unplayed pair.
- Verdict: NO
- Fix size: S

### A cast limit judging the spell about to be cast ignores a Leyline's types.
- Cards: Leyline of Transformation: legal, unplayed.
- Line: unplayed card.
- Verdict: NO
- Fix size: S

### Undead Sprinter gets its counter from any flashback cast from the graveyard.
- Cards: Undead Sprinter: legal, unplayed in Modern.
- Line: also needs a granted flashback for a creature.
- Verdict: NO
- Fix size: S

### Squee, Dubious Monarch's graveyard cast counts as an escape.
- Cards: Squee, Dubious Monarch: legal, unplayed; escape-matters effects: fringe.
- Line: contrived.
- Verdict: NO
- Fix size: S

### A rewound cast from outside the game or the graveyard goes to the hand with its use spent.
- Cards: The Holodeck: legal, unplayed; graveyard permissions with once-a-turn use (Lurrus, banned in Modern).
- Line: needs a rewind for want of targets on a cast from outside the game or the graveyard; rare and needs fringe cards.
- Verdict: NO
- Fix size: M

### A one-shot cast permission is removed as the cast begins, before payment.
- Cards: Tarrian's Journal // The Tomb of Aclazotz: legal, unplayed.
- Line: you only see it when a cast is rewound mid-payment under a one-shot permission.
- Verdict: NO
- Fix size: S

### A linked permission's riders attach to the linked card, not the permission.
- Cards: Intrepid Paleontologist: legal, unplayed in Modern.
- Line: needs a second way to cast the same exiled card.
- Verdict: NO
- Fix size: M

### An effect's graveyard-cast rider is combined with any other permission's for that card.
- Cards: Bilbo, Thief in the Night; Flotsam // Jetsam: legal, unplayed.
- Line: needs two graveyard permissions for one card.
- Verdict: NO
- Fix size: M

### A creature that "can't be sacrificed" can't be returned for a return cost.
- Cards: beam me up, web-slinging and sneak cards: legal Universes Beyond mechanics, fringe in Modern; "can't be sacrificed" creatures: rare.
- Line: needs both a return cost and a creature that can't be sacrificed.
- Verdict: NO
- Fix size: S

### A target-keyed cost increase is counted in the offer only when every target is taxed.
- Cards: Sphinx of New Prahv: legal, unplayed.
- Line: unplayed card, and the effect is only a rewound offer.
- Verdict: NO
- Fix size: S

### An optional waterbend cost is offered without counting restricted mana.
- Cards: waterbend cards (Avatar set): legal, fringe in Modern; also needs restricted mana.
- Line: rare pairing.
- Verdict: NO
- Fix size: S

### Silver Scrutiny's X cap also binds a flash granted by another source.
- Cards: Silver Scrutiny: legal, unplayed.
- Line: unplayed card plus a flash enabler.
- Verdict: NO
- Fix size: S

### "Scotty can't be beamed up" excludes every permanent that grants beam me up.
- Cards: Scotty and beam me up cards: unplayed in Modern.
- Line: contrived.
- Verdict: NO
- Fix size: S

## Mana and payment

### "One mana of any type" offers colors only when a color is possible.
- Cards: Reflecting Pool: legal, unplayed in Modern; Warping Wail: legal, fringe.
- Line: needs Reflecting Pool.
- Verdict: NO
- Fix size: S

### Damping Sphere doesn't see a mana multiplier's extra mana.
- Cards: Damping Sphere: legal, sideboard staple; Nyxbloom Ancient: legal, unplayed in Modern.
- Line: the half that is played (Sphere on Tron lands, bouncelands, Saga) isn't affected; the fault needs a replacement multiplier, and none is played.
- Verdict: NO
- Fix size: M

### A mana multiplier is foreseen by payment only when each mana the permanent makes is of one known kind.
- Cards: Nyxbloom Ancient, Mana Reflection, Virtue of Strength // Garenbrig Growth: legal, unplayed in Modern.
- Line: unplayed multipliers.
- Verdict: NO
- Fix size: M

### Rider mana can't pay a cost an effect asks for.
- Cards: rider-mana sources (Hall of the Bandit Lord, Guildmages' Forum and the like): unplayed in Modern. Cavern of Souls mana is restricted to casting spells, so it can't pay ward anyway.
- Line: needs a rider-mana source paying ward or "unless pays".
- Verdict: NO
- Fix size: M

### "Spend mana as though it were mana of any type" leaves Phyrexian symbols as they are, and misses costs added during the cast.
- Cards: Chromatic Orrery and similar: unplayed in Modern.
- Line: unplayed enablers.
- Verdict: NO
- Fix size: S

### Chromatic Orrery covers spells and activated abilities only.
- Cards: Chromatic Orrery: legal, unplayed.
- Line: unplayed card.
- Verdict: NO
- Fix size: S

### Mana kept "until end of turn" and firebending's mana assume the player's other mana is spent first.
- Cards: firebending (Avatar) and "until end of turn" mana sources: fringe or unplayed in Modern.
- Line: needs kept mana plus other floating mana across steps.
- Verdict: NO
- Fix size: M

### The first of several casts from one effect can strand the next by its land choice.
- Cards: "you may cast that card" or "any number of the copies" effects that make you pay: fringe in Modern (the played multi-cast effects such as cascade are free).
- Line: needs two paid queued casts from one effect.
- Verdict: NO
- Fix size: M

### Payment foresees `add produced` mana only when the permanent makes one kind.
- Cards: "one mana of any type that land produced" cards (Zendikar Resurgent, Dictate of Karametra, Mirari's Wake): unplayed in Modern.
- Line: unplayed cards.
- Verdict: NO
- Fix size: M

### Snow mana floating before the cast doesn't count as {S} spent.
- Cards: Tundra Fumarole and {S} costs: fringe in Modern.
- Line: also needs snow mana floated first.
- Verdict: NO
- Fix size: M

### Mana floated before an activation loses its Treasure and source marks.
- Cards: activations that care about Treasure or source mana: fringe in Modern.
- Line: needs floated mana plus a Treasure- or source-matters activation.
- Verdict: NO
- Fix size: S

### Spent-on riders that trigger go on the stack above the spell.
- Cards: Hall of the Bandit Lord: legal, unplayed; Guildmages' Forum: legal, unplayed.
- Line: unplayed cards.
- Verdict: NO
- Fix size: S

### Spells that say "spend only mana produced by ..." can't use mana already in the pool or two mana from one source.
- Cards: Imperiosaur, Myr Superion, Security Rhox: legal, unplayed.
- Line: unplayed cards.
- Verdict: NO
- Fix size: M

### Kruphix's "becomes colorless instead" mishandles some mana.
- Cards: Kruphix, God of Horizons: legal, unplayed.
- Line: unplayed card.
- Verdict: NO
- Fix size: S

### An equipped creature that is not an artifact can pay Lotus Ring's granted "Sacrifice this artifact" cost.
- Cards: Lotus Ring: legal, unplayed in Modern.
- Line: unplayed card.
- Verdict: NO
- Fix size: S

## Counts for the areas above

| Verdict | Count |
|---------|-------|
| YES     | 0     |
| MAYBE   | 2     |
| NO      | 44    |
| Total   | 46    |

YES titles, most frequent first: none.

MAYBE titles: "Soulless Jailer doesn't stop a cast made by an effect." (Jailer against cascade decks); "A split card in a graveyard can't be cast through a granted way." (Snapcaster Mage on Fire // Ice or Wear // Tear).


Legality is from data/formats/legality.tsv (snapshot 2026-12-01). In that snapshot
Fury and Phlage are banned in Modern; Ragavan, Psychic Frog, Orcish Bowmasters,
Solitude and Blood Moon are legal.

## Targets

### `all Aura attached to target 1` after `any number of target creature` takes only the first target's Auras.
- Cards: Silence the Believers: legal, unplayed in Modern.
- Line: needs a multi-target exile-with-Auras spell that no Modern deck plays; Modern exile effects (Solitude, Leyline Binding, Prismatic Ending) take one target.
- Verdict: NO
- Fix size: S

### "Choose new targets" doesn't refuse a change that makes a kept target illegal.
- Cards: Redirect: legal, unplayed; Run Away Together: legal, unplayed. The played redirector, Spellskite (legal, Hammer/Bogles sideboard, fringe), changes one target to itself and rarely meets a two-target spell.
- Line: needs a full retarget effect against a multi-target spell, which is contrived in Modern.
- Verdict: NO
- Fix size: S

### Only a single target can be changed.
- Cards: Bolt Bend: legal, unplayed in Modern.
- Line: no played Modern card changes all the targets of a multi-target spell.
- Verdict: NO
- Fix size: M

### The Flagbearer rule is approximated.
- Cards: Standard Bearer: not Modern-legal; Coalition Honor Guard: not Modern-legal. These are the only flagbearer cards in cards/.
- Line: no Modern-legal flagbearer exists.
- Verdict: NO
- Fix size: M

### `change target of <spell> to <recipient>` takes the recipient's first object and no player.
- Cards: Captured by the Consulate: legal, unplayed in Modern.
- Line: only that card uses the form.
- Verdict: NO
- Fix size: S

## Triggered abilities

### Ward abilities are recognized by shape, so a non-ward trigger worded like ward is treated as ward.
- Cards: Nowhere to Run: legal, unplayed in Modern; Frost Titan: legal, unplayed.
- Line: it only shows under a ward-ignoring effect that no Modern deck plays, aimed at a ward-shaped non-ward trigger.
- Verdict: NO
- Fix size: S

### A leaves-the-battlefield trigger granted by a permanent that leaves at the same time is missed.
- Cards: Vampiric Sliver: legal, unplayed; Expedition Diviner: legal, unplayed in Modern.
- Line: needs a Sliver deck and a board wipe after damage; Slivers are not a competitive Modern deck.
- Verdict: NO
- Fix size: M

### A trigger granted by a static whose condition leaves in the same event is missed.
- Cards: Relic Vial: legal, unplayed.
- Line: no played Modern card known to hit this.
- Verdict: NO
- Fix size: M

### A delayed trigger's "if any of those cards remain exiled" is checked only on resolution.
- Cards: Glimpse the Impossible: legal, unplayed.
- Line: an extra trigger goes on the stack and does nothing, so it has no effect on the game (at most a priority window).
- Verdict: NO
- Fix size: S

### Which instructions are one event is judged by their kind, not by the card's wording.
- Cards: Bestial Menace: legal, unplayed; Silence the Believers: legal, unplayed. I found no Modern staple with a "one or more" trigger that meets two same-kind instructions split by "then" (unsure; this is a general rule gap).
- Line: it needs a "one or more ..." trigger watching a card that does two same-kind actions in separate sentences; I know of no ordinary Modern pairing.
- Verdict: NO (low confidence; a staple found later would move it to MAYBE)
- Fix size: M

### "If a ... card is revealed this way" counts a top card kept revealed by another effect.
- Cards: Delver of Secrets: legal, fringe or unplayed in 2024-26 Modern; it also needs a "play with the top card revealed" effect (Courser of Kruphix and the like), which is unplayed.
- Line: contrived pairing.
- Verdict: NO
- Fix size: S

### `CountersSpell` takes the top of the stack as the counterer.
- Cards: Baral, Chief of Compliance: legal, unplayed in Modern; Lullmage Mentor: legal, unplayed.
- Line: only these cards carry the trigger.
- Verdict: NO
- Fix size: S

### "Whenever you activate an ability of a creature" misses automatic mana payment.
- Cards: Elrond, Moon-Reader: legal, unplayed.
- Line: no played Modern card has this trigger.
- Verdict: NO
- Fix size: M

### An intervening `if in graveyard` isn't checked again on resolution.
- Cards: Firemane Angel: legal, unplayed.
- Line: no played Modern card.
- Verdict: NO
- Fix size: S

### A face-down permanent's "put into a graveyard from anywhere" doesn't trigger.
- Cards: Kozilek, Butcher of Truth: legal, unplayed; Ulamog, the Infinite Gyre: legal, unplayed. Modern Eldrazi play Ulamog, the Ceaseless Hunger and Kozilek, the Great Distortion, which have no shuffle trigger.
- Line: needs a face-down Eldrazi titan, which is contrived.
- Verdict: NO
- Fix size: M

### Per-object "the first time this turn" counts only while its card is on the battlefield.
- Cards: Captain America, Living Legend: legal, unplayed; Stalwart Successor: legal, unplayed.
- Line: no played Modern card.
- Verdict: NO
- Fix size: M

### Rolling with advantage emits only the kept roll's event.
- Cards: Pixie Guide: legal, unplayed; Barbarian Class: legal, unplayed.
- Line: no Modern dice deck.
- Verdict: NO
- Fix size: S

### "With the greatest power among creatures that player controls" ignores creatures dying in the same event.
- Cards: Kraven the Hunter: legal, unplayed.
- Line: no played Modern card.
- Verdict: NO
- Fix size: M

### "Deals 4 or more damage" is judged per recipient.
- Cards: Spinneret and Spiderling: legal, unplayed.
- Line: no played Modern card.
- Verdict: NO
- Fix size: M

### "Whenever you cast a spell using mana produced by this" sees only the permanents payment tapped for the spell.
- Cards: Brass's Tunnel-Grinder // Tecutlan, the Searing Rift: legal, unplayed; Thousand Moons Smithy // Barracks of the Thousand: legal, unplayed.
- Line: no played Modern card.
- Verdict: NO
- Fix size: M

### The Earth King's attack trigger counts attackers as it fires, not as it resolves.
- Cards: The Earth King: legal, unplayed in Modern (unsure, it is a recent set).
- Line: also needs removal from combat in response.
- Verdict: NO
- Fix size: S

### Geralf, the Fleshwright counts one too few if the triggering Zombie stopped being a Zombie.
- Cards: Geralf, the Fleshwright: legal, unplayed.
- Line: contrived even with the card.
- Verdict: NO
- Fix size: S

### Molten Firebird sets "you skip your next draw step" at the end step, not as the dies trigger resolves.
- Cards: Molten Firebird: legal, unplayed.
- Line: no played Modern card.
- Verdict: NO
- Fix size: S

### "If this ability has been activated four or more times this turn" counts every counted ability of the source.
- Cards: none in cards/ carry that exact wording; no Modern staple I know of.
- Line: it needs a source with two counted abilities.
- Verdict: NO
- Fix size: S

### An intervening "if" on a delayed trigger is compiled as an effect condition.
- Cards: Stolen Uniform: legal, unplayed.
- Line: the entry says the outcome is the same; only an empty trigger shows.
- Verdict: NO
- Fix size: S

### Thousand-Year Storm miscounts in an edge case.
- Cards: Thousand-Year Storm: legal, unplayed in Modern (Ruby Storm does not play it).
- Line: no played Modern card.
- Verdict: NO
- Fix size: S

## Replacement and prevention

### The order of a permanent's own "As this enters, choose ..." and another replacement is never offered.
- Cards: Roaming Throne: legal, unplayed in Modern; Metallic Mimic: legal, fringe (some Hardened Scales/Affinity lists); Multiversal Passage: legal, unplayed in Modern.
- Line: the default order already gives the better result in the known case (Throne gets the counter); declining it is rarely wanted.
- Verdict: NO
- Fix size: L

### Zabaz adds nothing to the counters a modular creature enters with.
- Cards: Zabaz, the Glimmerwasp: legal, fringe (Hardened Scales/Affinity artifact lists, an Urza's Saga target); Arcbound Ravager / Arcbound Worker: legal, Hardened Scales deck, staple of that deck.
- Line: with Zabaz out, casting another modular creature is ordinary in that deck, but the deck is tier 2-3 and Zabaz is not in every list.
- Verdict: MAYBE
- Fix size: S

### Etching of Kumano misses damage from a source that has left the battlefield.
- Cards: Kumano Faces Kakkazan // Etching of Kumano: legal, fringe (some red aggro and Rakdos lists; unsure how many in 2025-26); Orcish Bowmasters: legal, staple; Fury: banned in Modern; Phlage: banned in Modern.
- Line: needs the flipped Etching on board plus a damage source that left before dealing damage (Bowmasters killed in response to its trigger). Ordinary burn spells and attacking creatures still exist as they deal damage, so they work.
- Verdict: MAYBE
- Fix size: S

### The order of a doubling and a "plus one" counter replacement is fixed.
- Cards: Doubling Season: legal, unplayed in Modern; Innkeeper's Talent: legal, unplayed; Hardened Scales / Winding Constrictor: legal, Hardened Scales deck.
- Line: needs a counter doubler next to Scales, and no Modern deck plays one.
- Verdict: NO
- Fix size: M

### A life floor is applied before LoseLife replacements.
- Cards: Worship: legal, unplayed; Bloodletter of Aclazotz: legal, unplayed in Modern.
- Line: two unplayed cards.
- Verdict: NO
- Fix size: S

### Choosing the order of two "enters" replacements of one permanent panics.
- Cards: none known in the corpus (per the entry).
- Line: no known card pair.
- Verdict: NO
- Fix size: M

### Blood Sun doesn't stop a land's own entering replacements.
- Cards: Blood Sun: legal, fringe/unplayed in Modern (Blood Moon is the played card, and scenarios/m5/blood-moon-lands.scn shows it handled).
- Line: with Blood Sun out, a shock land or tapped land entering is ordinary, but Blood Sun itself sees next to no play.
- Verdict: NO (MAYBE if a Blood Sun sideboard shows up)
- Fix size: S

### "The next time ... enter this turn" is used up at the next priority.
- Cards: Storyweave: legal, unplayed; Mystic Reflection: legal, unplayed.
- Line: no played Modern card.
- Verdict: NO
- Fix size: S

### "If it enters as a creature" is judged by the card's printed types.
- Cards: Teferi's Time Twist: legal, unplayed.
- Line: no played Modern card.
- Verdict: NO
- Fix size: S

### Gather Specimens judges the printed card.
- Cards: Gather Specimens: legal, unplayed.
- Line: no played Modern card.
- Verdict: NO
- Fix size: S

### Essence of the Wild's "enter as a copy" applies after a Clone has chosen.
- Cards: Essence of the Wild: legal, unplayed; Clone: legal, unplayed.
- Line: two unplayed cards.
- Verdict: NO
- Fix size: M

### Vraska, the Silencer's returned card enters as a creature.
- Cards: Vraska, the Silencer: legal, unplayed in Modern.
- Line: no played Modern card.
- Verdict: NO
- Fix size: S

### Back for Seconds's bargained card passes through the hand.
- Cards: Back for Seconds: legal, unplayed.
- Line: no played Modern card, and it also needs a "put into hand" trigger.
- Verdict: NO
- Fix size: M

### Wilt-Leaf Liege misses a discard an opponent causes outside a resolution.
- Cards: Wilt-Leaf Liege: legal, unplayed in Modern.
- Line: also needs a discard caused by an opponent's static ability or cost.
- Verdict: NO
- Fix size: S

### An "as this enters" choice isn't seen by other replacement effects of the same entry.
- Cards: Metallic Mimic: legal, fringe; Bramblewood Paragon: legal, unplayed.
- Line: needs a creature of the chosen type entering at the same moment as Mimic, which is contrived.
- Verdict: NO
- Fix size: M

## Combat

### Maximum Carnage's chapter I misses creatures that enter after it resolves.
- Cards: Maximum Carnage: legal, unplayed.
- Line: no played Modern card.
- Verdict: NO
- Fix size: M

### Ninjutsu and sneak disagree on when the creature is attacking.
- Cards: Ninja of the Deep Hours (ninjutsu): legal, fringe; sneak cards: unplayed in Modern.
- Line: it needs an enters trigger that looks at attacking creatures, aimed at a sneak creature.
- Verdict: NO
- Fix size: S

### "Those creatures" and `they` after an attack trigger are the attackers as the ability resolves, not as declared.
- Cards: Sabotage Strategist: legal, unplayed; Garruk, Curse Breaker: legal, unplayed.
- Line: no played Modern card.
- Verdict: NO
- Fix size: M

### "Damage dealt to it this turn" reads the damage still marked.
- Cards: no card named; I know of no Modern staple that reads damage dealt to a permanent this turn (unsure).
- Line: it needs damage removed or never marked (for example prevented-then-redirected), which is unusual.
- Verdict: NO
- Fix size: M

### `DefenderControls` holds for a creature that stayed home.
- Cards: "+N/+0 as long as defending player controls ..." creatures; none played in Modern that I know of.
- Line: no played card.
- Verdict: NO
- Fix size: S

### Bumi's attack restriction lands on the next additional combat phase to begin, whoever queued it.
- Cards: Bumi (Bumi, King of Three Trials / Bumi, Unleashed): legal, unplayed in Modern.
- Line: also needs a second extra-combat effect.
- Verdict: NO
- Fix size: S

### "They can't attack this turn" doesn't stop an attack on a battle.
- Cards: Peace in Our Time: legal, unplayed; battles: rarely played in Modern.
- Line: two unplayed pieces.
- Verdict: NO
- Fix size: S

### Silent Arbiter's limit isn't reconciled with block requirements.
- Cards: Silent Arbiter: legal, unplayed.
- Line: also needs a "blocks if able" effect.
- Verdict: NO
- Fix size: M

## Counts for the areas above

| Verdict | Count |
|---|---|
| YES | 0 |
| MAYBE | 2 |
| NO | 47 |
| Total | 49 |

YES titles, most frequent first: none.

MAYBE titles: "Zabaz adds nothing to the counters a modular creature enters with." (more likely); "Etching of Kumano misses damage from a source that has left the battlefield."

## Continuous effects and characteristics
### "It is ... and loses other card types" keeps the Land type.
- Cards: Vraska, the Silencer: legal, unplayed in Modern; Dryad Arbor: legal, fringe (occasional Amulet/Elves/Scapeshift land count), but this needs Vraska to return it. Vraska is the only card file using the form.
- Line: Needs Vraska's ultimate-style return of a specific land creature; no Modern deck does this.
- Verdict: NO
- Fix size: S

### An Aura whose enchant restriction has a game-state condition can be put onto the battlefield attached illegally.
- Cards: Daybreak Coronet: legal, Bogles main deck (Bogles is a fringe archetype in 2024-26).
- Line: Bogles casts Coronet; the fault needs it put onto the battlefield without being cast (no Modern deck does that), and the SBA removes it anyway.
- Verdict: NO
- Fix size: S

### "Until end of combat" made outside combat lasts to the end of the turn's next combat.
- Cards: none named; card files with "end of combat" are basilisks, Clockwork creatures, Geist of Saint Traft (fringe), Mirror-Style Master etc.; none are Modern staples, and their effects are made during combat anyway.
- Line: Requires an "until end of combat" effect created in main phase 1 or after combat; no played Modern card does that in ordinary play.
- Verdict: NO
- Fix size: S

### A search by power or toughness ignores a characteristic-defining ability.
- Cards: Rootless Yew: legal, unplayed; Enigma Drake: legal, unplayed; Wild Pair: legal, unplayed; Maro: legal, unplayed.
- Line: Modern tutors search by mana value (Collected Company, Eldritch Evolution, Chord), not power; power-based searches are unplayed.
- Verdict: NO
- Fix size: S

### Nighthawk Scavenger's power outside the battlefield is 1, not 1 plus the count.
- Cards: Nighthawk Scavenger: legal, unplayed in Modern.
- Line: The entry itself says no card or scenario depends on it.
- Verdict: NO
- Fix size: S

### A spell's conditional keyword is judged once, as it is cast.
- Cards: Bloodbraid Marauder: legal, fringe/unplayed in Modern; Molten Disaster: legal, unplayed.
- Line: Cascade triggers on cast and Molten Disaster's split second depends on kicker, which can't change; nothing observable differs in practice.
- Verdict: NO
- Fix size: M

### "Don't untap during their next untap step" for a group not tied to one target player is fixed to the permanents present.
- Cards: Exhaustion, Icebreaker Kraken: legal, unplayed (and these already work); the faulty "creatures your opponents control" wording appears on no Modern-played card I know of.
- Line: Needs a lock worded by opponents' group plus a permanent gained before the untap step; contrived.
- Verdict: NO
- Fix size: S

### An effect that sets a permanent's card types keeps its old subtypes.
- Cards: Bonesplitter: legal, fringe; Brilliance Unleashed: legal, unplayed. Played Modern cards that set types without "in addition" are rare (Karn, the Great Creator's +1 on an opposing Equipment, fringe).
- Line: The entry notes the result is mostly harmless (CR 301.5c); only an "is it an Equipment" query reads wrong.
- Verdict: NO
- Fix size: M

### Teferi, Mage of Zhalfir's flash grant follows the controller, not the owner.
- Cards: Teferi, Mage of Zhalfir: legal, fringe in Modern.
- Line: Needs Teferi to change control while its owner casts creatures; contrived.
- Verdict: NO
- Fix size: S

### Gideon, Champion of Justice's base power and toughness are fixed as the ability resolves.
- Cards: Gideon, Champion of Justice: legal, unplayed.
- Line: Unplayed card.
- Verdict: NO
- Fix size: S

### The Kingpin of Crime's affected group is fixed as the ability resolves.
- Cards: The Kingpin of Crime: legal, unplayed in Modern.
- Line: Unplayed card.
- Verdict: NO
- Fix size: S

### "Creatures with no abilities" is misjudged.
- Cards: Muraganda Petroglyphs: legal, unplayed; Dehydration: legal, unplayed in Modern.
- Line: Unplayed cards.
- Verdict: NO
- Fix size: M

### The Masamune's granted ability survives the creature losing all abilities.
- Cards: The Masamune: legal, unplayed in Modern.
- Line: Needs Masamune plus an ability-removal effect; unplayed.
- Verdict: NO
- Fix size: M

### A spell still on the stack as the turn ends loses Hall of the Bandit Lord's haste.
- Cards: Hall of the Bandit Lord: legal, fringe.
- Line: Needs the hasted creature spell to stay on the stack through the cleanup step; contrived.
- Verdict: NO
- Fix size: S

### Party in a static ignores a control change being applied.
- Cards: Archpriest of Iona, Ravager's Mace: legal, unplayed.
- Line: Unplayed cards plus a control change.
- Verdict: NO
- Fix size: M

### Maximum hand size effects aren't ordered by timestamp.
- Cards: Inspired Idea: legal, unplayed; "no maximum hand size" effects are rarely relevant in Modern.
- Line: Needs both effects together; contrived.
- Verdict: NO
- Fix size: S

### Assimilate makes the card a Borg artifact creature only once it is on the battlefield.
- Cards: Borg Cube, Death Is Irrelevant: legal, unplayed.
- Line: Unplayed cards.
- Verdict: NO
- Fix size: M

### "Card types among spells you've cast this turn" reads the cast cards' printed types.
- Cards: April O'Neil, Hacktivist: legal, unplayed.
- Line: Only differs with a type-changing effect on a spell; contrived.
- Verdict: NO
- Fix size: S

### "Counts as a card named X" applies to any source of that name, not only spells.
- Cards: Pardic Firecat: not Modern-legal (Legacy/Vintage/Pauper only).
- Line: Card not legal.
- Verdict: NO
- Fix size: S

## Copying
### Name bans compare definitions, not names.
- Cards: Reflector Mage: legal, unplayed in Modern; Meddling Mage: legal, fringe. In the code `NameRule` holds spell bans (Reflector Mage's `BanOwnerName`, Conjurer's Ban-style `BanChosenName`); Meddling Mage is a static and may not use it.
- Line: Needs Reflector Mage bouncing a Clone or a copy; contrived.
- Verdict: NO
- Fix size: S

### A copy of a face-down creature counts as face down.
- Cards: Clone: legal, unplayed. Face-down creatures are rare in Modern.
- Line: Needs a clone effect on a face-down creature; contrived.
- Verdict: NO
- Fix size: M

### A copy effect with a duration replaces the definition.
- Cards: Mirrorweave, Mirage Mirror, Shapesharer: legal, unplayed.
- Line: Unplayed cards; the second-copy case is more contrived still.
- Verdict: NO
- Fix size: L

### A copy of a copy drops the first copy's exceptions.
- Cards: Irma, Part-Time Mutant and Synth Infiltrator: neither is Modern-legal. The general rule could reach Phantasmal Image/Spark Double copying a copy, which is fringe and rare.
- Line: Needs a copy of a copy with exceptions; rare in Modern.
- Verdict: NO
- Fix size: M

### Token copies from Moonlit Meditation and Mirrormind Crown drop the permanent's copy exceptions and X/X size.
- Cards: Moonlit Meditation, Mirrormind Crown: legal, unplayed.
- Line: Unplayed cards.
- Verdict: NO
- Fix size: M

### A copy of a token sized by `created pt` is 0/0.
- Cards: Ritual of the Returned, Gemini Engine: legal, unplayed.
- Line: Unplayed cards.
- Verdict: NO
- Fix size: S

### "As this creature enters, it becomes your choice of ..." isn't a copiable value.
- Cards: Primal Plasma, Corrupted Shapeshifter, Primal Clay, Identity Thief: legal, unplayed.
- Line: Unplayed cards.
- Verdict: NO
- Fix size: M

### A permanent that "becomes a copy of that spell" copies nothing once the spell has left the stack.
- Cards: The Everflowing Well // The Myriad Pools: legal, unplayed in Modern.
- Line: Unplayed card, and needs the spell removed in response.
- Verdict: NO
- Fix size: S

### "For each of them" skips a batch member that has left the battlefield by resolution.
- Cards: Kambal, Profiteering Mayor: legal, unplayed in Modern.
- Line: Unplayed card.
- Verdict: NO
- Fix size: M

### `exactly` in a copy exception keeps the copied permanent's card types.
- Cards: Taskmaster, Mercenary Mimic: legal, unplayed.
- Line: Unplayed card.
- Verdict: NO
- Fix size: S

### A prepared permanent's copy of its spell isn't an object.
- Cards: prepare cards (none named); I know of no Modern-played one.
- Line: The entry says play is the same; only the displayed exile zone differs.
- Verdict: NO
- Fix size: M

## Card faces, face-down and merged permanents
### A cloaked or manifested card with morph or disguise can't be turned face up for its mana cost.
- Cards: Expose the Culprit: legal, unplayed; manifest/cloak are not played in Modern.
- Line: Unplayed cards.
- Verdict: NO
- Fix size: S

### Suspend never plays a modal double-faced card's land face.
- Cards: Taigam, Master Opportunist: legal, unplayed. No suspend card is an MDFC with a land face.
- Line: Needs a suspend-granting effect on an MDFC land; contrived.
- Verdict: NO
- Fix size: S

### A copy of a Room enters with a door unlocked.
- Cards: Sakashima of a Thousand Faces: not Modern-legal; Rooms: unplayed in Modern.
- Line: Needs a Room copy; contrived.
- Verdict: NO
- Fix size: S

### A melded permanent that is exiled and returned comes back as one card.
- Cards: Brisela/Gisela: legal, unplayed; Salvation Swan: legal, unplayed in Modern.
- Line: Unplayed cards.
- Verdict: NO
- Fix size: M

### A back face cast from a defeated Siege ignores its enters-as-a-copy replacement.
- Cards: Invasion of Amonkhet // Lazotep Convert: legal, unplayed.
- Line: Unplayed card.
- Verdict: NO
- Fix size: S

### The aftermath half of Reduce // Rubble cast from a graveyard takes no targets.
- Cards: Reduce // Rubble: legal, unplayed. No aftermath card sees real Modern play.
- Line: Unplayed card.
- Verdict: NO
- Fix size: S

### Expose the Culprit's shuffled face-down pile is not hidden.
- Cards: Expose the Culprit: legal, unplayed.
- Line: Unplayed card.
- Verdict: NO
- Fix size: S

### "You turned a permanent face up this turn" credits an effect's controller, not the permanent's controller.
- Cards: Yarus, Roar of the Old Gods: legal, unplayed.
- Line: Unplayed card, and needs it to turn an opponent-controlled permanent face up.
- Verdict: NO
- Fix size: S

### A Clone that a mutating spell goes over loses its copy effect.
- Cards: mutate cards: none Modern-played (Lurrus companion era aside, mutate is unplayed).
- Line: Unplayed mechanic.
- Verdict: NO
- Fix size: M

### A token copy of a merged permanent does not get enters triggers from under the top card.
- Cards: mutate: unplayed.
- Line: Unplayed mechanic.
- Verdict: NO
- Fix size: M

### Only some effects find every card of a merged permanent that left.
- Cards: mutate/meld: unplayed in Modern.
- Line: Unplayed mechanics.
- Verdict: NO
- Fix size: M

### Mutate leaves out face-down and flip components.
- Cards: mutate: unplayed.
- Line: Unplayed mechanic and contrived combination.
- Verdict: NO
- Fix size: M

### Mutate leaves out a token component's kind.
- Cards: Lithoform Engine: legal, unplayed; Dreamtail Heron: legal, unplayed.
- Line: Unplayed cards.
- Verdict: NO
- Fix size: M

## Counters and tokens
### Counters put on a player skip the halving and the order choice.
- Cards: Vorinclex, Monstrous Raider: legal, unplayed in Modern; Innkeeper's Talent: legal, unplayed. Energy (Boros Energy, staple deck) only meets this with an opposing Vorinclex.
- Line: Needs a counter-scaling permanent on the other side from a poison/energy source; rare pairing.
- Verdict: NO
- Fix size: M

### An entering permanent carries counters of at most two kinds.
- Cards: Dragonstorm Globe, Gev, Scaled Scorch, Giada, Font of Hope, Dominion Saboteur: legal, unplayed in Modern.
- Line: Needs three distinct "enters with an additional counter" kinds; contrived.
- Verdict: NO
- Fix size: S

### Doubling Season with Oath of Gideon gives twice 1 plus the printed loyalty.
- Cards: Doubling Season, Oath of Gideon: legal, unplayed in Modern.
- Line: Unplayed pairing.
- Verdict: NO
- Fix size: S

### A token copy of an Aura with nothing to enchant is created and then dies.
- Cards: Yenna, Redtooth Regent: legal, unplayed.
- Line: Unplayed card; the outcome differs only for "token created"/"dies" triggers.
- Verdict: NO
- Fix size: S

### Distributed counters are put one at a time, not as one division.
- Cards: Crashing Wave: legal, unplayed.
- Line: Also needs a "one or more counters are put" trigger to observe it; contrived.
- Verdict: NO
- Fix size: M

## Counts for the areas above

| Verdict | Count |
|---|---|
| YES | 0 |
| MAYBE | 0 |
| NO | 48 |

YES titles, by expected frequency: none.


Legality from data/formats/legality.tsv (2026-12-01 snapshot). Note that file
lists Ragavan, Phlage, Grief, Fury and Basking Broodscale as banned in Modern.

## Zones and hidden information

### Aven Mindcensor limits only the searches known to the engine.
- Cards: Aven Mindcensor: legal, fringe (Death and Taxes/Hatebears sideboards at most); Turtles Forever: legal, unplayed.
- Line: only Turtles Forever's outside-the-game search misses the limit; ordinary searches (fetchlands, Effect::Search) are already limited.
- Verdict: NO
- Fix size: S

### "Exiled with" links whatever its ability moves to exile.
- Cards: Toluz, Clever Conductor: legal, unplayed; Rest in Peace: legal, sideboard staple.
- Line: needs a card whose own ability returns its linked exiles (Toluz) to discard under Rest in Peace; Toluz sees no Modern play.
- Verdict: NO
- Fix size: M

### "A card exiled with this" copies every linked card.
- Cards: Strionic Resonator: legal, unplayed; The Cloning of Shredder: legal, unplayed.
- Line: needs a copied exile-and-link ability; contrived pairing.
- Verdict: NO
- Fix size: M

### "Each player discards a card" discards one player at a time.
- Cards: Liliana of the Veil: legal, fringe to occasional in 2024-2026 Modern (some Jund/Mardu/Golgari lists; unsure of current numbers).
- Line: every +1 is an ordinary line, and the second player sees the first's discard before choosing, which is a real (small) information edge; discard-trigger ordering rarely matters.
- Verdict: MAYBE
- Fix size: M

### Birthing Ritual asks for the sacrifice before the player sees the top seven cards.
- Cards: Birthing Ritual: legal, fringe (brief MH3-era Pod/toolbox experiments; unsure).
- Line: arises on every trigger, so the player decides blind every time, but the card is barely played.
- Verdict: MAYBE
- Fix size: S

### Mill moves its cards one at a time.
- Cards: Nexus of Fate: legal, unplayed; similar replacements (Blightsteel/Darksteel Colossus, Progenitus): unplayed or rare in Modern.
- Line: needs a self-shuffling replacement card milled with others; mill is rare in Modern.
- Verdict: NO
- Fix size: M

### Several cards put onto the battlefield by one instruction enter one after another.
- Cards: Branching Timeline, Will Riker: legal, unplayed; Karn Liberated: legal, fringe (Tron), restart nearly never happens; Living End: legal, archetype staple (its "each player does ... then put all exiled this way onto battlefield" is the wrapper shape); Primeval Titan (Amulet Titan) multi-land searches possibly also go this way (unchecked).
- Line: the faulty part (an earlier entrant's static or "enters with" applying to later ones) needs a returned creature with such a static, e.g. Hushbringer or Thalia, Heretic Cathar among the Living End returns; possible but unusual. Triggers are already right.
- Verdict: MAYBE
- Fix size: L

### An `unshuffled` search still shuffles, so the library is shuffled twice.
- Cards: Peregrination, Stonehewer Giant, Verdant Crescendo: legal, unplayed.
- Line: only observable through shuffle triggers; nothing in Modern cares.
- Verdict: NO
- Fix size: S

### Cards outside the game exist only in scenarios.
- Cards: Karn, the Great Creator: legal, played in Tron/Eldrazi Tron (-2 wish is its main line); Coax from the Blind Eternities: legal, played in Eldrazi lists; Glittering Wish: legal, fringe; North Wind Avatar, Extrapolate the Impossible, Turtles Forever: unplayed.
- Line: in a real match with a sideboard, Karn's -2 fetching a sideboard artifact is ordinary; today Setup never fills `PlayerState::sideboard` from a deck, so it finds nothing. Depends on the separate v1 item "Matches ... with sideboards".
- Verdict: YES
- Fix size: S (fill the sideboard in Setup once matches carry decks with sideboards)

### Looking at a new top card while a spell is being cast is not held back.
- Cards: reached by play-from-top effects: Bolas's Citadel, Augur of Autumn: legal, fringe; Future Sight effects: unplayed.
- Line: arises on each cast from the top, but the cards are fringe and the leaked information arrives only during the cast.
- Verdict: MAYBE
- Fix size: M

### A filter's mana value sees a face-down exiled card's printed value.
- Cards: Beseech the Mirror, Discover the Impossible: legal, unplayed; face-down exile in Modern (hideaway, foretell) rarely meets an MV filter.
- Line: contrived.
- Verdict: NO
- Fix size: M

### "The exiled card" matches any card linked to the source.
- Cards: Strata Scythe, Semblance Anvil, Mourner's Shield: legal, unplayed.
- Line: needs one of these with several linked cards; unplayed.
- Verdict: NO
- Fix size: M

### Abilities that work from exile see only face-up cards.
- Cards: none named; a face-down exiled card with an ability that works in exile is very rare.
- Line: contrived.
- Verdict: NO
- Fix size: S

### "Until this card is cast from exile" ends when the card leaves exile by any route.
- Cards: Masked Bandits, Glamorous Outlaw, Rakish Revelers, Spara's Adjudicators, Shattered Seraph: legal, unplayed; Emrakul, the Exigent Doom: legal (new, Standard-legal; I don't know its Modern play).
- Line: needs the exiled card to leave exile by another route (opponent moves it); contrived.
- Verdict: NO
- Fix size: S

### "Each player puts any number ... from hand onto the battlefield" enters player by player.
- Cards: Worlds Within Worlds: legal, unplayed.
- Line: unplayed card.
- Verdict: NO
- Fix size: S

### "From among them" also takes cards the resolution milled.
- Cards: Jace's Mindseeker: legal, unplayed.
- Line: unplayed card.
- Verdict: NO
- Fix size: S

### "An opponent searched their library" counts only `Effect::Search`.
- Cards: Archive Trap: legal, fringe (mill is barely played). Fetchlands use `search`, so the common case is counted.
- Line: needs a non-`Effect::Search` search against Archive Trap; rare.
- Verdict: NO
- Fix size: S

### Salt Vampire's look at the hand is logged as a reveal.
- Cards: Salt Vampire: legal, unplayed.
- Line: log wording only.
- Verdict: NO
- Fix size: S

### Calix, Destiny's Hand links its exiled card to the enchantment.
- Cards: Calix, Destiny's Hand: legal, unplayed.
- Line: unplayed card, and needs an "exiled with" reader on the enchantment.
- Verdict: NO
- Fix size: S

### Underworld Sentinel returns exiled cards under their owners' control.
- Cards: Underworld Sentinel: legal, unplayed.
- Line: also needs control of the Sentinel to change.
- Verdict: NO
- Fix size: S

## Turn structure

### An optional loop ends the game in a draw instead of stopping after a chosen number of repetitions.
- Cards: Modern optional loops: Yawgmoth, Thran Physician + undying creatures (Yawgmoth deck, played); Heliod + Walking Ballista, Devoted Druid + Vizier of Remedies, Kiki-Jiki combos (fringe); Basking Broodscale is banned per the data.
- Line: the live combos usually win well inside 1,000 resolutions and 50 activations, so the draw needs a loop that doesn't end the game (mana or token loops) or a player who never stops; unusual. Already planned for v1 as loop shortcuts.
- Verdict: MAYBE (scheduled anyway by the v1 loop-shortcut item)
- Fix size: L

### Skip-a-step statics miss an additional upkeep-only phase.
- Cards: Dragon Appeasement, Eon Hub, Solitary Confinement, Gibbering Descent: legal, unplayed.
- Line: unplayed cards and an extra upkeep phase.
- Verdict: NO
- Fix size: S

### A "skips their next draw step" one-shot isn't used up by a step a static already skips.
- Cards: none played.
- Line: needs two draw-skip effects; contrived.
- Verdict: NO
- Fix size: S

### Chance for Glory's "that turn" is whichever extra turn is taken first.
- Cards: Chance for Glory: legal, unplayed.
- Line: needs another queued extra turn too.
- Verdict: NO
- Fix size: S

## Players and life

### A long-ago draw from an empty library still loses the game.
- Cards: Platinum Angel, Exquisite Archangel: legal, unplayed.
- Line: needs a can't-lose effect that then goes away.
- Verdict: NO
- Fix size: S

### The loss in an exchange of life totals bypasses `lose_life`.
- Cards: exchange-life cards and Bloodletter of Aclazotz: legal, unplayed.
- Line: unplayed pairing.
- Verdict: NO
- Fix size: S

### Controlling another player doesn't share that player's hidden information.
- Cards: Mindslaver: legal, fringe; Emrakul, the Promised End: legal, fringe.
- Line: whenever it happens the controller plays blind, which matters a lot, but the cards are fringe.
- Verdict: MAYBE
- Fix size: M

### An opponent's Aura can be put onto the battlefield attached to a player with protection from that opponent.
- Cards: Absolute Virtue: legal, unplayed in Modern (unsure).
- Line: also needs an opponent's Aura put onto the battlefield attached to a player; contrived.
- Verdict: NO
- Fix size: S

## Keyword mechanics

### A foretold modal double-faced card's back face can't be cast from exile.
- Cards: Kolvori, God of Kinship // The Ringhart Crest, Dream Devourer: legal, unplayed.
- Line: unplayed pairing.
- Verdict: NO
- Fix size: S

### Emrakul, the World Anew's protection misses damage from a permanent cast this turn that has left the battlefield.
- Cards: Emrakul, the World Anew: legal, fringe; Magma Phoenix: legal, unplayed.
- Line: needs a source cast this turn dealing damage after it has left; contrived.
- Verdict: NO
- Fix size: M

### A player's protection from a color does not stop an Aura of that color enchanting the player.
- Cards: Curse of Death's Hold, Seht's Tiger: legal, unplayed.
- Line: unplayed pairing.
- Verdict: NO
- Fix size: S

### `with level up` is judged by the ability's shape.
- Cards: Venerated Teacher: legal, unplayed; Student of Warfare: legal, fringe.
- Line: needs ability loss plus Venerated Teacher.
- Verdict: NO
- Fix size: S

### A triggered keyword granted to a creature that already has it triggers once, not once per instance.
- Cards: Sanguinary Mage, Wizard's Staff, Cavalry Master, Benalish Cavalry: unplayed; Modern prowess decks don't grant a second prowess.
- Line: needs a prowess or flanking grant on a creature that has it; rare in Modern.
- Verdict: NO
- Fix size: M

### A discovered card that can't be cast as the cast begins stays in exile.
- Cards: Return the Favor: legal, unplayed; discover sources Geological Appraiser: legal, played in some cascade/discover lists; Trumpeting Carnosaur: legal, fringe.
- Line: needs discover to find a targeted spell with no legal targets; discover decks are built to avoid such hits, so unusual.
- Verdict: MAYBE
- Fix size: S

### A spell cast free from the hand does not rebound.
- Cards: Ephemerate: legal, played (Goryo's, blink decks); free-from-hand cast effects: rare in Modern.
- Line: Ephemerate is cast normally; a free cast from hand of a rebound spell is contrived.
- Verdict: NO
- Fix size: S

### Convoke records leave out some creatures and spells.
- Cards: Venerated Loxodon: legal, unplayed.
- Line: unplayed card.
- Verdict: NO
- Fix size: S

### Protection from a mana value counts a stack spell's X as 0.
- Cards: Mistmeadow Skulk: legal, unplayed.
- Line: unplayed card.
- Verdict: NO
- Fix size: S

### A card given suspend by an effect isn't a "suspended card" to effects that look for one.
- Cards: Taigam, Master Opportunist: legal, unplayed.
- Line: needs a "target suspended card" effect too.
- Verdict: NO
- Fix size: S

### Suspend's triggers watch counter removal narrowly.
- Cards: suspend cards in Modern (Ancestral Vision, Rift Bolt, Lotus Bloom; Living End and Crashing Footfalls are cascaded, not suspended) are fringe now; counter removers are unplayed.
- Line: ordinary upkeep removal works; needs another counter remover.
- Verdict: NO
- Fix size: M

### A behold of a chosen type offers only the types its candidates list.
- Cards: Celestial Reunion: legal, unplayed.
- Line: unplayed card.
- Verdict: NO
- Fix size: S

### Waterbend from an activated ability is counted before its costs are paid.
- Cards: waterbend cards: no Modern play known.
- Line: also needs X = 0 or a cancelled activation.
- Verdict: NO
- Fix size: S

### Epic's copy may keep a stale target and fizzle.
- Cards: epic cards: legal, unplayed.
- Line: unplayed.
- Verdict: NO
- Fix size: S

### A granted embalm on a card with X in its mana cost pays X as 0.
- Cards: granted embalm (Vizier of the Anointed? Champion of Wits not X): unplayed.
- Line: contrived.
- Verdict: NO
- Fix size: S

## Choices and prompts

### A card name choice offers only the cards in the game.
- Cards: Pithing Needle, Sorcerous Spyglass, Unmoored Ego: legal, sideboard cards in Modern.
- Line: these are usually aimed at a card already seen, which is in the game; naming a card neither player has (or one in an opponent's sideboard) is uncommon. Possible side issue: if the list is built from every card in the game, it shows a player the names in the opponent's library and hand (I did not check the code).
- Verdict: MAYBE
- Fix size: S

### "Choose a number" offers 0 to 20 only.
- Cards: Modern number choosers (Sanctum Prelate and similar) are fringe and pick small numbers.
- Line: needs a number above 20.
- Verdict: NO
- Fix size: S

### "Any player may" asks from the active player on.
- Cards: no Modern-played "any player may" card known.
- Line: order matters only when both players would take it.
- Verdict: NO
- Fix size: S

### `x where <count> N or more` counts again as the condition is checked.
- Cards: The Destruction of Praxis: legal, unplayed.
- Line: unplayed.
- Verdict: NO
- Fix size: S

### "The rest" and "not chosen this way" read the resolution's last choice only.
- Cards: Modern-legal users include Ajani, Nacatl Pariah's back face -4 (Boros Energy staple, but the -4 is rare and makes one opponent choose once), Cataclysmic Gearhulk, Single Combat, Liliana, Dreadhorde General -4 (fringe). Unsure which cards actually make two choices in one resolution.
- Line: in two-player play the played users make one choice per resolution (or one per player in an each-player wrapper, which I assume is scoped); unusual.
- Verdict: NO (unsure; worth a quick check that "each player chooses ... then sacrifices the rest" is per player)
- Fix size: M

## Counts for the areas above

| Verdict | Count |
|---|---|
| YES | 1 |
| MAYBE | 8 |
| NO | 39 |
| Total | 48 |

YES titles, most frequent first:
1. Cards outside the game exist only in scenarios. (Karn, the Great Creator -2 and Coax in matches with sideboards)


# Section 3 (the engine chooses for the player)

Made on 2026-12-19 at commit 7799ad980. Each of the 48 entries then in
section 3 was judged against the same question, with play judged from
`data/formats/modern-play.tsv` (12,463 decks, 2026-09-02 to 2026-12-13) and
not from memory. None is YES and none is MAYBE: in every entry the result
is legal, and where a played card is involved the engine's pick is the one a
player makes, or the player can get the other result by acting by hand
first.

Entries that touch a card in 100 or more decks:

| Entry | Played cards (decks) | Why NO |
|---|---|---|
| Payment always spends mana that makes the spell uncounterable | Cavern of Souls (2003), Delighted Halfling (759) | The pick favours the caster; keeping the Cavern untapped while casting a creature of its type is rare, and tapping other sources by hand first does it. |
| Payment never activates most restricted or rider mana abilities | Eldrazi Temple (2435), Cavern of Souls, Delighted Halfling | These three are written in the forms payment does use. The forms it doesn't use belong to cards in at most five decks (Heritage Druid). |
| A bare `pay {..}` outside `you may` is paid automatically | Summoner's Pact (670), Pact of Negation (312) | A player who can pay always pays; the lands used can be chosen by tapping them with the trigger on the stack. |
| "Casualty X" sets X to the sacrificed creature's power | Ob Nixilis, the Adversary (130) | The greatest X is the usual choice. |
| The controller of a hideaway permanent can't decline to play the exiled card | Mosswort Bridge (248) | Declining a free spell is not a line players take. |
| Of several ways or permissions to cast one card from a graveyard, the engine picks one; the cheapest of several granted flashback costs is used | Past in Flames (338), Snapcaster Mage (227) | The played cards grant one way each; two grants on one card with the dearer one wanted doesn't come up. |

The other 41 entries name no card in 100 or more decks. Underworld Breach
and Simian Spirit Guide, named in two of them, are banned in Modern.
