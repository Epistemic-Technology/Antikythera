//! The subtypes a card file may name (CR 205.3). A word that is none of
//! them would match nothing and still print as Oracle text does (`Plain`
//! prints "Plains"), so the parser and the compiler refuse it.

/// Every subtype of CR 205.3g-m and 205.3q (not the planar types), sorted.
/// Beyond the rules' lists: the Star Trek sets' creature types and
/// Communicator, newer than the rules text in `data/cr`; and Cloud and
/// Chorus, printed on cards outside it. A new set's types are added here, and to the
/// core's `NONCREATURE_SUBTYPES` when they aren't creature types.
const SUBTYPES: [&str; 509] = [
    "Adventure",
    "Advisor",
    "Aenar",
    "Aetherborn",
    "Ajani",
    "Alien",
    "Ally",
    "Aminatou",
    "Andorian",
    "Android",
    "Angel",
    "Angrath",
    "Antelope",
    "Ape",
    "Arcane",
    "Archer",
    "Archon",
    "Arlinn",
    "Armadillo",
    "Army",
    "Artificer",
    "Ashiok",
    "Assassin",
    "Assembly-Worker",
    "Astartes",
    "Atog",
    "Attraction",
    "Aura",
    "Aurochs",
    "Avatar",
    "Azra",
    "Background",
    "Badger",
    "Bahamut",
    "Bajoran",
    "Balloon",
    "Barbarian",
    "Bard",
    "Basilisk",
    "Basri",
    "Bat",
    "Bear",
    "Beast",
    "Beaver",
    "Beeble",
    "Beholder",
    "Berserker",
    "Betazoid",
    "Bird",
    "Bison",
    "Blinkmoth",
    "Blood",
    "Boar",
    "Bobblehead",
    "Bolas",
    "Bolian",
    "Book",
    "Borg",
    "Brikar",
    "Bringer",
    "Brushwagg",
    "C'tan",
    "Caitian",
    "Calix",
    "Camarid",
    "Camel",
    "Capybara",
    "Cardassian",
    "Caribou",
    "Carrier",
    "Cartouche",
    "Case",
    "Cat",
    "Cave",
    "Centaur",
    "Chandra",
    "Child",
    "Chimera",
    "Chorus",
    "Citizen",
    "Class",
    "Cleric",
    "Cloud",
    "Clown",
    "Clue",
    "Cockatrice",
    "Comet",
    "Communicator",
    "Construct",
    "Contraption",
    "Coward",
    "Coyote",
    "Crab",
    "Crocodile",
    "Curse",
    "Custodes",
    "Cyberman",
    "Cyclops",
    "Dack",
    "Dakkon",
    "Dalek",
    "Daretti",
    "Dauthi",
    "Davriel",
    "Dellian",
    "Demigod",
    "Demon",
    "Denobulan",
    "Desert",
    "Deserter",
    "Detective",
    "Devil",
    "Dihada",
    "Dinosaur",
    "Djinn",
    "Doctor",
    "Dog",
    "Domri",
    "Dovin",
    "Dragon",
    "Drake",
    "Dreadnought",
    "Drix",
    "Drone",
    "Druid",
    "Dryad",
    "Dwarf",
    "Echidna",
    "Edosian",
    "Efreet",
    "Egg",
    "El-Aurian",
    "Elder",
    "Eldrazi",
    "Elemental",
    "Elephant",
    "Elf",
    "Elk",
    "Ellywick",
    "Elminster",
    "Elspeth",
    "Employee",
    "Equipment",
    "Estrid",
    "Eternal",
    "Excalbian",
    "Eye",
    "Faerie",
    "Ferengi",
    "Ferret",
    "Fish",
    "Flagbearer",
    "Food",
    "Forest",
    "Fortification",
    "Fox",
    "Fractal",
    "Freyalise",
    "Frog",
    "Fungus",
    "Gamer",
    "Gamma",
    "Gargoyle",
    "Garruk",
    "Gate",
    "Germ",
    "Giant",
    "Gideon",
    "Giraffe",
    "Gith",
    "Glimmer",
    "Gnoll",
    "Gnome",
    "Goat",
    "Goblin",
    "God",
    "Gold",
    "Golem",
    "Gorgon",
    "Gorn",
    "Graveborn",
    "Gremlin",
    "Griffin",
    "Grist",
    "Guest",
    "Guff",
    "Hag",
    "Halfling",
    "Hamster",
    "Harpy",
    "Heartwood",
    "Hedgehog",
    "Hellion",
    "Hero",
    "Hippo",
    "Hippogriff",
    "Hirogen",
    "Homarid",
    "Homunculus",
    "Horror",
    "Horse",
    "Huatli",
    "Human",
    "Hydra",
    "Hyena",
    "Illusion",
    "Illyrian",
    "Imp",
    "Incarnation",
    "Incubator",
    "Infinity",
    "Inhuman",
    "Inkling",
    "Inquisitor",
    "Insect",
    "Island",
    "Jace",
    "Jackal",
    "Jared",
    "Jaya",
    "Jellyfish",
    "Jem'Hadar",
    "Jeska",
    "Juggernaut",
    "Junk",
    "Kaito",
    "Kangaroo",
    "Karn",
    "Kasmina",
    "Kavu",
    "Kaya",
    "Kelpien",
    "Kiora",
    "Kirin",
    "Kithkin",
    "Klingon",
    "Knight",
    "Kobold",
    "Kor",
    "Koth",
    "Kraken",
    "Kree",
    "Kwejian",
    "Lair",
    "Lamia",
    "Lammasu",
    "Lander",
    "Lanthanite",
    "Leech",
    "Lemur",
    "Lesson",
    "Leviathan",
    "Lhurgoyf",
    "Licid",
    "Liliana",
    "Lizard",
    "Llama",
    "Lobster",
    "Locus",
    "Lolth",
    "Lukka",
    "Manticore",
    "Map",
    "Masticore",
    "Medusan",
    "Melkotian",
    "Mercenary",
    "Merfolk",
    "Metathran",
    "Mine",
    "Minion",
    "Minotaur",
    "Minsc",
    "Mite",
    "Mole",
    "Monger",
    "Mongoose",
    "Monk",
    "Monkey",
    "Moogle",
    "Moonfolk",
    "Mordenkainen",
    "Mount",
    "Mountain",
    "Mouse",
    "Mutagen",
    "Mutant",
    "Myr",
    "Mystic",
    "Na'kuhl",
    "Nahiri",
    "Narset",
    "Nautilus",
    "Necron",
    "Nephilim",
    "Nightmare",
    "Nightstalker",
    "Niko",
    "Ninja",
    "Nissa",
    "Nixilis",
    "Noble",
    "Noggle",
    "Nomad",
    "Nymph",
    "Ocampa",
    "Octopus",
    "Officer",
    "Ogre",
    "Oko",
    "Omen",
    "Ooze",
    "Orb",
    "Orc",
    "Orgg",
    "Orion",
    "Otter",
    "Ouphe",
    "Ox",
    "Oyster",
    "Pangolin",
    "Peasant",
    "Pegasus",
    "Pentavite",
    "Performer",
    "Pest",
    "Phelddagrif",
    "Phoenix",
    "Phyrexian",
    "Pilot",
    "Pincher",
    "Pirate",
    "Plains",
    "Plan",
    "Planet",
    "Plant",
    "Platypus",
    "Porcupine",
    "Possum",
    "Power-Plant",
    "Powerstone",
    "Praetor",
    "Primarch",
    "Prism",
    "Processor",
    "Q",
    "Qu",
    "Quintorius",
    "Rabbit",
    "Raccoon",
    "Ral",
    "Ranger",
    "Rat",
    "Rebel",
    "Reflection",
    "Rhino",
    "Rigger",
    "Robot",
    "Rogue",
    "Role",
    "Romulan",
    "Room",
    "Rowan",
    "Rune",
    "Sable",
    "Saga",
    "Saheeli",
    "Salamander",
    "Samurai",
    "Samut",
    "Sand",
    "Saproling",
    "Sarkhan",
    "Satyr",
    "Scarecrow",
    "Scientist",
    "Scion",
    "Scorpion",
    "Scout",
    "Sculpture",
    "Seal",
    "Serf",
    "Serpent",
    "Serra",
    "Servo",
    "Shade",
    "Shaman",
    "Shapeshifter",
    "Shard",
    "Shark",
    "Sheep",
    "Shi'ar",
    "Shrine",
    "Siege",
    "Siren",
    "Sivitri",
    "Skeleton",
    "Skrull",
    "Skunk",
    "Slith",
    "Sliver",
    "Sloth",
    "Slug",
    "Snail",
    "Snake",
    "Soldier",
    "Soltari",
    "Sorcerer",
    "Sorin",
    "Spacecraft",
    "Spawn",
    "Specter",
    "Spellshaper",
    "Sphere",
    "Sphinx",
    "Spider",
    "Spike",
    "Spirit",
    "Splinter",
    "Sponge",
    "Spy",
    "Squid",
    "Squirrel",
    "Starfish",
    "Stone",
    "Surrakar",
    "Survivor",
    "Swamp",
    "Symbiote",
    "Synth",
    "Szat",
    "Talaxian",
    "Talosian",
    "Tamarian",
    "Tamiyo",
    "Tasha",
    "Teferi",
    "Tellarite",
    "Tentacle",
    "Tetravite",
    "Teyo",
    "Tezzeret",
    "Thalakos",
    "Tholian",
    "Thopter",
    "Thrull",
    "Tibalt",
    "Tiefling",
    "Time Lord",
    "Tosk",
    "Tower",
    "Town",
    "Toy",
    "Trap",
    "Treasure",
    "Treefolk",
    "Tribble",
    "Trill",
    "Trilobite",
    "Triskelavite",
    "Troll",
    "Turtle",
    "Tyranid",
    "Tyvar",
    "Ugin",
    "Unicorn",
    "Urza",
    "Urza's",
    "Utrom",
    "Vampire",
    "Varmint",
    "Vau-N'Akat",
    "Vedalken",
    "Vehicle",
    "Venser",
    "Vibranium",
    "Villain",
    "Vivien",
    "Volver",
    "Vorta",
    "Vraska",
    "Vronos",
    "Vulcan",
    "Wall",
    "Walrus",
    "Warlock",
    "Warrior",
    "Weasel",
    "Weird",
    "Werewolf",
    "Whale",
    "Will",
    "Windgrace",
    "Wizard",
    "Wolf",
    "Wolverine",
    "Wombat",
    "Worm",
    "Wraith",
    "Wrenn",
    "Wurm",
    "Xenagos",
    "Xindi",
    "Yanggu",
    "Yanling",
    "Yeti",
    "Zariel",
    "Zombie",
    "Zubera",
];

/// Every subtype a card file may name.
pub(crate) fn all() -> impl Iterator<Item = &'static str> {
    SUBTYPES.into_iter()
}

/// Whether `name` is a subtype as a filter names it: in the singular,
/// capitalized as Oracle prints it.
pub fn is_known(name: &str) -> bool {
    SUBTYPES.binary_search(&name).is_ok()
}

/// The subtype `word` names in a filter, where a plural in "s" may stand
/// for the singular (`Goblins`; `Plains` and `Locus` are themselves).
pub(crate) fn in_filter(word: &str) -> Option<&str> {
    if is_known(word) {
        return Some(word);
    }
    word.strip_suffix('s').filter(|w| is_known(w))
}

/// What to tell the author of a card naming the unknown subtype `word`.
pub(crate) fn unknown(word: &str) -> String {
    let meant = nearest(word).map_or_else(String::new, |s| format!("did you mean `{s}`? "));
    format!("unknown subtype `{word}` ({meant}a new set's is added to SUBTYPES in subtypes.rs)")
}

/// The subtype `word` is a plural of, whole or cut short (`Elves`, `Elve`,
/// `Plain`), or else the closest in spelling, two letters off at most.
fn nearest(word: &str) -> Option<&'static str> {
    let longer = format!("{word}s");
    SUBTYPES
        .iter()
        .find(|s| {
            let plural = crate::render::pluralize(s);
            plural == word || plural == longer
        })
        .or_else(|| {
            SUBTYPES
                .iter()
                .map(|s| (distance(word, s), s))
                .min_by_key(|(d, _)| *d)
                .filter(|(d, _)| *d <= 2)
                .map(|(_, s)| s)
        })
        .copied()
}

/// The edit distance between two words, ignoring case.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.to_lowercase().chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.to_lowercase().chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let substituted = diagonal + usize::from(x != *y);
            diagonal = row[j + 1];
            row[j + 1] = substituted.min(diagonal + 1).min(row[j] + 1);
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_sorted() {
        assert!(SUBTYPES.is_sorted());
    }

    #[test]
    fn every_type_line_uses_the_list() {
        for c in crate::builtin_cards().expect("the cards parse") {
            for s in std::iter::once(&c)
                .chain(&c.faces)
                .flat_map(|f| &f.subtypes)
            {
                assert!(is_known(s), "{}: `{s}` is not in SUBTYPES", c.name);
            }
        }
    }

    /// A subtype missing from the core's `NONCREATURE_SUBTYPES`, or out of
    /// place in it, counts as a creature type, which a changeling has.
    #[test]
    fn every_type_line_has_the_card_type_of_its_subtypes() {
        use antikythera_core::card::{CardPool, CardType};
        let mut pool = CardPool::new();
        for c in crate::builtin_cards().expect("the cards parse") {
            for f in std::iter::once(&c).chain(&c.faces) {
                for s in &f.subtypes {
                    let kind = pool.subtype(s).card_type();
                    let fits = match kind {
                        Some(CardType::Creature) => {
                            f.types.contains(&CardType::Creature)
                                || f.types.contains(&CardType::Kindred)
                        }
                        Some(CardType::Instant) => {
                            f.types.contains(&CardType::Instant)
                                || f.types.contains(&CardType::Sorcery)
                        }
                        Some(t) => f.types.contains(&t),
                        None => false,
                    };
                    assert!(fits, "{}: `{s}` goes with {kind:?}", f.name);
                }
            }
        }
    }

    #[test]
    fn plurals_and_near_misses_are_suggested() {
        assert_eq!(in_filter("Goblins"), Some("Goblin"));
        assert_eq!(in_filter("Plains"), Some("Plains"));
        assert_eq!(in_filter("Xenagos"), Some("Xenagos"));
        assert_eq!(in_filter("Time Lords"), Some("Time Lord"));
        assert_eq!(in_filter("Time"), None);
        for (word, s) in [
            ("Plain", "Plains"),
            ("Elves", "Elf"),
            ("Allie", "Ally"),
            ("Gobiln", "Goblin"),
        ] {
            assert_eq!(in_filter(word), None);
            assert_eq!(nearest(word), Some(s), "{word}");
        }
        assert_eq!(nearest("Quidditch"), None);
    }
}
