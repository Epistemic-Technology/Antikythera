//! Events as one-line text for a viewer, hiding what the viewer may not
//! see (a card drawn by the opponent is "a card"). Used by the MCP server
//! and the review tool.

use std::fmt::Write as _;

use crate::event::Event;
use crate::ids::{ObjId, PlayerId};
use crate::state::{GameState, Target};

fn who(p: PlayerId, viewer: PlayerId) -> String {
    if p == viewer {
        "You".to_string()
    } else {
        format!("P{}", p.0 + 1)
    }
}

/// "You keep" / "P2 keeps".
fn verb(p: PlayerId, viewer: PlayerId, you: &str, they: &str) -> String {
    if p == viewer {
        format!("You {you}")
    } else {
        format!("P{} {they}", p.0 + 1)
    }
}

fn obj(state: &GameState, id: ObjId) -> String {
    let name = match state.name_of_or_lki(id) {
        "?" => name_from_log(state, id),
        n => n,
    };
    format!("{name} ({})", GameState::label(id))
}

/// The name of an object that is gone and left no last known information
/// (a creature that died turns ago, in an event shown only now): that of
/// the card it was as it entered or left a zone.
fn name_from_log(state: &GameState, id: ObjId) -> &str {
    state
        .log
        .iter()
        .rev()
        .find_map(|e| match e {
            Event::ZoneChange { old, new, def, .. } if *old == id || *new == id => {
                Some(state.pool.get(*def).name.as_str())
            }
            Event::TokenCreated { obj, def, .. } if *obj == id => {
                Some(state.pool.get(*def).name.as_str())
            }
            _ => None,
        })
        .unwrap_or("?")
}

/// As `obj`, for an event that carries the object's card: an object that
/// is gone and left no last known information (a spell that resolved)
/// still has its name.
fn obj_as(state: &GameState, id: ObjId, def: crate::card::CardRef) -> String {
    let name = match state.name_of_or_lki(id) {
        "?" => state.pool.get(def).name.as_str(),
        n => n,
    };
    format!("{name} ({})", GameState::label(id))
}

fn target(state: &GameState, t: Target, viewer: PlayerId) -> String {
    match t {
        // Always inside a sentence ("deals 2 damage to you").
        Target::Player(p) if p == viewer => "you".to_string(),
        Target::Player(p) => who(p, viewer),
        Target::Object(id) => obj(state, id),
    }
}

/// The event as text, or `None` for events not worth showing a player
/// (bookkeeping, priority passes).
#[allow(clippy::too_many_lines)]
pub fn describe(state: &GameState, e: &Event, viewer: PlayerId) -> Option<String> {
    let s = match e {
        Event::GameStart { starting_player } => {
            format!(
                "Game start; {}.",
                verb(*starting_player, viewer, "play first", "plays first")
            )
        }
        Event::MulliganTaken { player, count } => {
            format!(
                "{} (to {}).",
                verb(*player, viewer, "mulligan", "mulligans"),
                7 - count
            )
        }
        Event::HandKept { player, .. } => format!("{}.", verb(*player, viewer, "keep", "keeps")),
        Event::TurnBegin { turn, player } => {
            if *player == viewer {
                format!("--- Turn {turn}, your turn ---")
            } else {
                format!("--- Turn {turn}, {}'s turn ---", who(*player, viewer))
            }
        }
        Event::StepBegin { step } => format!("[{step:?}]"),
        Event::RevealedHand { player } => {
            format!(
                "{}.",
                verb(*player, viewer, "reveal your hand", "reveals their hand")
            )
        }
        Event::Transformed { obj } => format!("{} transforms.", state.name_of_or_lki(*obj)),
        Event::Explored { obj, .. } => format!("{} explores.", state.name_of_or_lki(*obj)),
        Event::Crewed { crew, vehicle, .. } => format!(
            "{} crews {}.",
            state.name_of_or_lki(*crew),
            state.name_of_or_lki(*vehicle)
        ),
        Event::BecameSaddled { obj } => {
            format!("{} becomes saddled.", state.name_of_or_lki(*obj))
        }
        Event::BecameCrewed { obj } => {
            format!("{} becomes crewed.", state.name_of_or_lki(*obj))
        }
        Event::PhasedIn { obj } => format!("{} phases in.", state.name_of_or_lki(*obj)),
        Event::Exploited { creature, victim } => format!(
            "{} exploits {}.",
            state.name_of_or_lki(*creature),
            state.name_of_or_lki(*victim)
        ),
        Event::Discovered { player, value } => {
            format!(
                "{} {value}.",
                verb(*player, viewer, "discover", "discovers")
            )
        }
        Event::GaveGift { player } => {
            format!("{}.", verb(*player, viewer, "give a gift", "gives a gift"))
        }
        Event::ManifestedDread { player, .. } => {
            format!(
                "{}.",
                verb(*player, viewer, "manifest dread", "manifests dread")
            )
        }
        Event::CollectedEvidence { player } => {
            format!(
                "{}.",
                verb(*player, viewer, "collect evidence", "collects evidence")
            )
        }
        Event::Foraged { player } => format!("{}.", verb(*player, viewer, "forage", "forages")),
        Event::FacedDilemma { player } => format!(
            "{}.",
            verb(*player, viewer, "face a dilemma", "faces a dilemma")
        ),
        Event::Acted {
            player,
            obj,
            action,
            n,
        } => {
            use crate::card::KeywordAction as A;
            match action {
                A::Surveil => format!("{}.", verb(*player, viewer, "surveil", "surveils")),
                A::Proliferate => {
                    format!("{}.", verb(*player, viewer, "proliferate", "proliferates"))
                }
                A::GetEnergy => format!("{} {n} energy.", verb(*player, viewer, "get", "gets")),
                A::Monstrous => format!(
                    "{} becomes monstrous.",
                    obj.map_or("", |o| state.name_of_or_lki(o))
                ),
                A::Waterbend => format!("{}.", verb(*player, viewer, "waterbend", "waterbends")),
                A::Earthbend => format!("{}.", verb(*player, viewer, "earthbend", "earthbends")),
                A::Firebend => format!("{}.", verb(*player, viewer, "firebend", "firebends")),
                A::Airbend | A::AnyBend => {
                    format!("{}.", verb(*player, viewer, "airbend", "airbends"))
                }
                A::Exert => format!(
                    "{} exerts {}.",
                    who(*player, viewer),
                    obj.map_or("", |o| state.name_of_or_lki(o))
                ),
                A::Clash => format!("{} clashes.", who(*player, viewer)),
                A::ClashWon => format!("{} wins the clash.", who(*player, viewer)),
                A::Shuffle => format!("{} shuffles their library.", who(*player, viewer)),
                A::RingTempts | A::RingBearer => {
                    format!("The Ring tempts {}.", who(*player, viewer))
                }
                A::Renowned | A::RenownedThis => format!(
                    "{} becomes renowned.",
                    obj.map_or("", |o| state.name_of_or_lki(o))
                ),
                A::Enlists => format!(
                    "{} enlists a creature.",
                    obj.map_or("", |o| state.name_of_or_lki(o))
                ),
                A::CompletesDungeon => format!("{} completes a dungeon.", who(*player, viewer)),
                A::CreateToken | A::CreateFirstTokens => {
                    format!("{} creates a token.", who(*player, viewer))
                }
                A::PayLife => format!("{} pays {n} life.", who(*player, viewer)),
                A::EntersAttacking => format!(
                    "{} enters attacking.",
                    obj.map_or("", |o| state.name_of_or_lki(o))
                ),
                A::Fights => format!("{} fights.", obj.map_or("", |o| state.name_of_or_lki(o))),
                A::Mutates | A::MutatesThis => {
                    format!("{} mutates.", obj.map_or("", |o| state.name_of_or_lki(o)))
                }
                A::Cycle => format!("{} cycles a card.", who(*player, viewer)),
                A::Crime => format!("{} commits a crime.", who(*player, viewer)),
                A::SpellCountered => {
                    format!("A spell {} cast is countered.", who(*player, viewer))
                }
                A::Connive => {
                    format!("{} connives.", obj.map_or("", |o| state.name_of_or_lki(o)))
                }
                A::PhaseOut => format!(
                    "{} phases out.",
                    obj.map_or("", |o| state.name_of_or_lki(o))
                ),
                A::FinalChapterTriggers => format!(
                    "{}'s final chapter ability triggers.",
                    obj.map_or("", |o| state.name_of_or_lki(o))
                ),
                A::FinalChapterResolves => format!(
                    "{}'s final chapter ability resolves.",
                    obj.map_or("", |o| state.name_of_or_lki(o))
                ),
                A::Investigate => format!("{} investigates.", who(*player, viewer)),
                A::Trains => {
                    format!("{} trains.", obj.map_or("", |o| state.name_of_or_lki(o)))
                }
                A::PaysEcho => format!(
                    "{} pays the echo cost of {}.",
                    who(*player, viewer),
                    obj.map_or("", |o| state.name_of_or_lki(o))
                ),
                A::PaysCumulativeUpkeep => format!(
                    "{} pays the cumulative upkeep of {}.",
                    who(*player, viewer),
                    obj.map_or("", |o| state.name_of_or_lki(o))
                ),
            }
        }
        Event::Searched { player } => {
            format!(
                "{}.",
                verb(
                    *player,
                    viewer,
                    "search your library",
                    "searches their library"
                )
            )
        }
        Event::CommittedCrime { player } => {
            format!(
                "{}.",
                verb(*player, viewer, "commit a crime", "commits a crime")
            )
        }
        Event::Unlocked { obj, door, .. } => {
            let half = state
                .objects
                .get(*obj)
                .and_then(|o| state.pool.get(o.def).doors.as_deref())
                .map_or("a door", |d| state.pool.get(d.half(*door)).name.as_str());
            format!("{half} is unlocked.")
        }
        Event::StageChanged { obj, stage } => {
            let name = state.name_of_or_lki(*obj);
            match state.objects.get(*obj).map(|o| state.pool.get(o.def)) {
                Some(d) if d.subtypes.iter().any(|s| s == "Case") => format!("{name} is solved."),
                _ => format!("{name} becomes level {}.", stage + 1),
            }
        }
        Event::TurnedFaceUp { obj } => format!("{} is turned face up.", state.name_of_or_lki(*obj)),
        Event::Revealed { def, .. } => format!("{} is revealed.", state.pool.get(*def).name),
        Event::Draw { player, card } => {
            if *player == viewer {
                format!("You draw {}.", obj(state, *card))
            } else {
                format!("P{} draws a card.", player.0 + 1)
            }
        }
        Event::DrawFromEmptyLibrary { player } => {
            format!("{} would draw from an empty library.", who(*player, viewer))
        }
        // Draws, casts, resolutions, and destruction have their own events;
        // show the zone changes those do not cover (bounces, exiles,
        // returns from the graveyard).
        Event::ZoneChange { from, to, def, .. } => {
            use crate::state::Zone;
            let shown = matches!(
                (from, to),
                (Zone::Battlefield, Zone::Hand | Zone::Exile | Zone::Library)
                    | (
                        Zone::Graveyard,
                        Zone::Hand | Zone::Battlefield | Zone::Exile
                    )
                    | (Zone::Stack, Zone::Exile)
                    | (Zone::Hand, Zone::Exile | Zone::Library)
            );
            if !shown {
                return None;
            }
            let name = &state.pool.get(*def).name;
            format!("{name} moves from {from:?} to {to:?}.")
        }
        Event::LandPlayed { player, land, .. } => {
            format!(
                "{} {}.",
                verb(*player, viewer, "play", "plays"),
                obj(state, *land)
            )
        }
        Event::Cast {
            player,
            spell,
            def,
            targets,
            ..
        } => {
            let mut s = format!(
                "{} {}",
                verb(*player, viewer, "cast", "casts"),
                obj_as(state, *spell, *def)
            );
            if !targets.is_empty() {
                let ts: Vec<String> = targets.iter().map(|t| target(state, *t, viewer)).collect();
                let _ = write!(s, " targeting {}", ts.join(", "));
            }
            s.push('.');
            s
        }
        Event::SpellCopied { player, spell, .. } => {
            format!(
                "{} {}.",
                verb(*player, viewer, "copy", "copies"),
                obj(state, *spell)
            )
        }
        Event::Tapped { .. }
        | Event::TappedBy { .. }
        | Event::TappedForTeamwork { .. }
        | Event::TappedForMana { .. }
        | Event::PaidByManaAbility { .. }
        | Event::ManaAbilityResolved { .. }
        | Event::Untapped { .. }
        | Event::Pass { .. }
        | Event::Blocked { .. }
        | Event::Unblocked { .. } => return None,
        Event::Resolve { spell, def } => format!("{} resolves.", obj_as(state, *spell, *def)),
        Event::Fizzle { spell, def, .. } => {
            format!(
                "{} fizzles (its targets are illegal).",
                obj_as(state, *spell, *def)
            )
        }
        Event::Countered { spell, def, .. } => {
            format!("{} is countered.", obj_as(state, *spell, *def))
        }
        Event::Scried {
            player,
            looked,
            down,
            ..
        } => format!(
            "{} at {looked} cards and puts {down} down.",
            verb(*player, viewer, "look", "looks")
        ),
        Event::Attack {
            attacker,
            target: t,
        } => format!(
            "{} attacks {}.",
            obj(state, *attacker),
            target(state, *t, viewer)
        ),
        Event::Block { blocker, attacker } => {
            format!("{} blocks {}.", obj(state, *blocker), obj(state, *attacker))
        }
        Event::EnteredBlocking { blocker, attacker } => {
            format!(
                "{} enters blocking {}.",
                obj(state, *blocker),
                obj(state, *attacker)
            )
        }
        Event::Damage {
            source,
            target: t,
            amount,
            combat,
        } => format!(
            "{} deals {amount}{} damage to {}.",
            obj(state, *source),
            if *combat { " combat" } else { "" },
            target(state, *t, viewer)
        ),
        Event::ExcessDamage { obj: o, amount, .. } => {
            format!("{} is dealt {amount} excess damage.", obj(state, *o))
        }
        Event::LifeChange {
            player,
            delta,
            life,
        } => format!(
            "{} {} life (now {life}).",
            if *delta < 0 {
                verb(*player, viewer, "lose", "loses")
            } else {
                verb(*player, viewer, "gain", "gains")
            },
            delta.abs()
        ),
        Event::FlippedCoin { player, won } => format!(
            "{} a coin and {} the flip.",
            verb(*player, viewer, "flip", "flips"),
            if *won { "wins" } else { "loses" }
        ),
        Event::RolledDie {
            player,
            sides,
            result,
        } => format!(
            "{} a d{sides}: {result}.",
            verb(*player, viewer, "roll", "rolls")
        ),
        Event::Destroyed { obj: o, def } => {
            format!("{} is destroyed.", obj_as(state, *o, *def))
        }
        Event::Cycled { player, card, .. } => {
            format!(
                "{} {}.",
                verb(*player, viewer, "cycle", "cycles"),
                obj(state, *card)
            )
        }
        Event::Milled { player, n } => format!(
            "{} {n} card{}.",
            verb(*player, viewer, "mill", "mills"),
            if *n == 1 { "" } else { "s" }
        ),
        Event::Discard { player, card } => {
            format!(
                "{} {}.",
                verb(*player, viewer, "discard", "discards"),
                obj(state, *card)
            )
        }
        // The counters all together have an event of their own.
        Event::CountersAdded {
            share: crate::event::CounterShare::Part,
            ..
        }
        | Event::EffectEnded { .. }
        | Event::Replaced { .. }
        | Event::Targeted { .. }
        | Event::PlayerCountersAdded { .. }
        | Event::PlayerTargeted { .. } => {
            return None;
        }
        Event::CountersAdded {
            obj: o, kind, n, ..
        } => {
            format!(
                "{n} {}(s) put on {}.",
                crate::decision::counter_label(*kind),
                obj(state, *o)
            )
        }
        Event::CountersRemoved { obj: o, kind, n } => {
            format!(
                "{n} {}(s) removed from {}.",
                crate::decision::counter_label(*kind),
                obj(state, *o)
            )
        }
        Event::Attached { obj: o, to } => {
            format!("{} is attached to {}.", obj(state, *o), obj(state, *to))
        }
        Event::Triggered { source, .. } => format!("{}'s ability triggers.", obj(state, *source)),
        Event::TriggerOnStack { source, .. } => {
            format!("{}'s trigger goes on the stack.", obj(state, *source))
        }
        Event::TriggerRemoved { source, .. } => {
            format!("{}'s trigger is removed.", obj(state, *source))
        }
        Event::Prevented {
            target: t, amount, ..
        } => format!(
            "{amount} damage to {} is prevented.",
            target(state, *t, viewer)
        ),
        Event::PlayerWon { player } => format!("{}.", verb(*player, viewer, "win", "wins")),
        Event::Activated { source, .. } => {
            format!("{}'s ability is activated.", obj(state, *source))
        }
        Event::Sacrificed { obj: o, def } => {
            format!("{} is sacrificed.", obj_as(state, *o, *def))
        }
        Event::TokenCreated {
            obj: o, controller, ..
        } => format!(
            "{} {}.",
            verb(*controller, viewer, "create", "creates"),
            obj(state, *o)
        ),
        Event::ControlChanged { obj: o, to, .. } => {
            format!(
                "{} control of {}.",
                verb(*to, viewer, "gain", "gains"),
                obj(state, *o)
            )
        }
        Event::Unattached { obj: o, .. } => format!("{} becomes unattached.", obj(state, *o)),
        Event::LegendRule { obj: o, .. } => {
            format!("{} goes to the graveyard (legend rule).", obj(state, *o))
        }
        Event::DelayedTriggerCreated { source, .. } => {
            format!("{} sets up a delayed trigger.", obj(state, *source))
        }
        Event::BecameCopy { obj: o, of } => format!(
            "{} becomes a copy of {}.",
            obj(state, *o),
            state.pool.get(*of).name
        ),
        Event::DayNight { day, .. } => {
            format!("It becomes {}.", if *day { "day" } else { "night" })
        }
        Event::BecameMonarch { player } => {
            format!(
                "{} the monarch.",
                verb(*player, viewer, "become", "becomes")
            )
        }
        Event::TookInitiative { player } => {
            format!("{} the initiative.", verb(*player, viewer, "take", "takes"))
        }
        Event::RingTempted { player, bearer } => {
            let tempts = if *player == viewer {
                "The Ring tempts you".to_string()
            } else {
                format!("The Ring tempts P{}", player.0 + 1)
            };
            match bearer {
                Some(b) => format!("{tempts}; {} is the Ring-bearer.", obj(state, *b)),
                None => format!("{tempts}."),
            }
        }
        Event::Ventured {
            player,
            dungeon,
            room,
        } => {
            let d = state.pool.get(*dungeon);
            let name = d
                .rooms
                .get(usize::from(*room))
                .map_or("?", |r| r.name.as_str());
            format!(
                "{} {name} ({}).",
                verb(*player, viewer, "venture into", "ventures into"),
                d.name
            )
        }
        Event::CompletedDungeon { player, dungeon } => format!(
            "{} {}.",
            verb(*player, viewer, "complete", "completes"),
            state.pool.get(*dungeon).name
        ),
        Event::Speed { player, speed } => {
            let whose = if *player == viewer {
                "Your".to_string()
            } else {
                format!("P{}'s", player.0 + 1)
            };
            format!("{whose} speed is {speed}.")
        }
        Event::CityBlessing { player } => format!(
            "{} the city's blessing.",
            verb(*player, viewer, "get", "gets")
        ),
        Event::EnduringStory { player } => format!(
            "{} an enduring story.",
            verb(*player, viewer, "have", "has")
        ),
        Event::PlayerLost { player, reason } => {
            format!("{} ({reason:?}).", verb(*player, viewer, "lose", "loses"))
        }
        Event::EmblemCreated {
            controller, def, ..
        } => format!(
            "{} an emblem ({}).",
            verb(*controller, viewer, "get", "gets"),
            state.pool.get(*def).name
        ),
        Event::Regenerated { obj: o, .. } => format!("{} regenerates.", obj(state, *o)),
        Event::Redirected {
            from, to, amount, ..
        } => format!(
            "{amount} damage is redirected from {} to {}.",
            target(state, *from, viewer),
            target(state, *to, viewer)
        ),
        Event::LoopRepeated { player, times } => format!(
            "{} a loop {times} more time{}.",
            verb(*player, viewer, "repeat", "repeats"),
            if *times == 1 { "" } else { "s" }
        ),
        Event::GameOver { result } => format!("Game over: {result:?}."),
    };
    Some(s)
}
