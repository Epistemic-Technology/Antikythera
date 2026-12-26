//! Terminal play against a baseline agent (design §9.3). The human is
//! player 1 and sees only what that player may see.

use std::fmt::Write as _;
use std::io::{BufRead, Write};
use std::path::Path;
use std::sync::Arc;

use antikythera_agents::Agent;
use antikythera_core::decision::{ChoiceId, Decision, StepResult};
use antikythera_core::engine::{Engine, GameConfig};
use antikythera_core::ids::PlayerId;
use antikythera_core::record::GameRecord;
use antikythera_core::state::{GameState, Zone};
use antikythera_dsl::builtin_pool;
use antikythera_match::{DeckList, Match, MatchStep};
use anyhow::{Context, Result, bail};

const HUMAN: PlayerId = PlayerId(0);

/// Play a game, or a match if `matches` asks for one, and write its record
/// to `record` if that is given, also when the human quits.
pub fn run(
    deck: &str,
    opponent: &str,
    agent: &str,
    seed: u64,
    record: Option<&Path>,
    matches: &crate::MatchArgs,
    by_hand: bool,
) -> Result<()> {
    let pool = Arc::new(builtin_pool());
    let load = |name: &str, seed: u64| {
        antikythera_sim::decks::with_sideboard_seeded(&pool, name, seed)
            .with_context(|| format!("unknown deck {name}"))
    };
    let (d1, s1) = load(deck, seed)?;
    let (d2, s2) = load(opponent, seed + 1)?;
    let Some(ai) = antikythera_agents::by_name(agent, seed) else {
        bail!("unknown agent {agent} (greedy, random, first)");
    };
    println!("You are player 1 ({deck}); the opponent ({agent}) plays {opponent}.");
    let mut table = Table {
        ai,
        lines: Box::new(std::io::stdin().lock().lines()),
        log_from: 0,
    };
    let labels = crate::matches::labels(["human", agent], [deck, opponent], "aky play");
    let lists = [(&d1, &s1), (&d2, &s2)].map(|(main, sideboard)| DeckList {
        main: main.clone(),
        sideboard: sideboard.clone(),
    });
    let json = if let Some(mut config) = matches.config(lists, seed) {
        config.logging = true;
        config.pay_by_hand[HUMAN.index()] = by_hand;
        let mut m = Match::new(pool.clone(), config)?;
        table.play_match(&mut m)?;
        let mut rec = m.record();
        rec.meta = labels;
        rec.add_traces(&pool);
        serde_json::to_string(&rec)?
    } else {
        let config = GameConfig {
            decks: vec![d1, d2],
            starting_life: 20,
            seed,
            logging: true,
            sideboards: vec![s1, s2],
            starting_player: None,
        };
        let mut engine = Engine::new(pool.clone(), &config);
        engine.set_pay_by_hand(HUMAN, by_hand);
        table.play_game(&mut engine)?;
        let mut rec = GameRecord::from_engine(&engine, &pool, &config);
        rec.meta = labels;
        rec.add_trace(&pool);
        serde_json::to_string(&rec)?
    };
    if let Some(path) = record {
        std::fs::write(path, json).with_context(|| format!("writing {}", path.display()))?;
        println!("record written to {}", path.display());
    }
    Ok(())
}

/// The human's terminal and the agent across from them.
struct Table {
    ai: Box<dyn Agent + Send>,
    lines: Box<dyn Iterator<Item = std::io::Result<String>>>,
    /// Events of the current game already printed.
    log_from: usize,
}

impl Table {
    /// Play until the game is over or the human quits.
    fn play_game(&mut self, engine: &mut Engine) -> Result<()> {
        loop {
            if let StepResult::Over(r) = engine.current() {
                print_events(engine.state(), &mut self.log_from);
                println!("\nGame over: {r:?}");
                return Ok(());
            }
            let Some(choice) = self.choose(engine)? else {
                return Ok(());
            };
            engine.step(choice)?;
        }
    }

    /// Play until the match is over or the human quits.
    fn play_match(&mut self, m: &mut Match) -> Result<()> {
        let mut finished = 0;
        loop {
            if let Some(g) = m.games().get(finished) {
                finished += 1;
                print_events(g.engine.state(), &mut self.log_from);
                self.log_from = 0;
                let [mine, theirs] = m.wins();
                println!(
                    "\nGame {finished} over: {:?} ({:?}). Games won: you {mine}, opponent {theirs}.",
                    g.result, g.ending
                );
            }
            let choice = match m.current() {
                MatchStep::Over(r) => {
                    println!("\nMatch over: {r:?}");
                    return Ok(());
                }
                MatchStep::Game(engine) => self.choose(engine)?,
                MatchStep::Between(d) if d.player == HUMAN => {
                    let options = d.describe_options(m.pool());
                    println!("\n{}", d.question());
                    print_options(&options);
                    self.ask(options.len(), |line| {
                        options.iter().position(|o| o.eq_ignore_ascii_case(line))
                    })?
                }
                MatchStep::Between(d) => Some(self.ai.choose_between(&m.view(d.player), d)),
            };
            let Some(choice) = choice else {
                return Ok(());
            };
            m.step(choice)?;
        }
    }

    /// The answer to the game's open decision, the human's or the agent's.
    /// `None` if the human quits.
    fn choose(&mut self, engine: &Engine) -> Result<Option<ChoiceId>> {
        let StepResult::Decision(decision) = engine.current() else {
            bail!("the game is over");
        };
        if decision.player != HUMAN {
            return Ok(Some(self.ai.choose_in(engine, decision)));
        }
        let state = engine.state();
        print_events(state, &mut self.log_from);
        print_board(state);
        if let Some(q) = engine.controlled_player() {
            // CR 723.5: the human makes a controlled player's decision.
            println!(
                "(You control P{} this turn: this is their decision.)",
                q.0 + 1
            );
        }
        print_decision(state, decision);
        self.ask(decision.listed(), |line| {
            // A long list (every card name) also takes a name.
            (decision.listed() < decision.options.len())
                .then(|| decision.option_by_text(line, state))
                .flatten()
        })
    }

    /// Read lines until one is a number from 1 to `listed`, or text that
    /// `by_text` knows. `None` at `q` or the end of the input.
    fn ask(
        &mut self,
        listed: usize,
        by_text: impl Fn(&str) -> Option<usize>,
    ) -> Result<Option<ChoiceId>> {
        loop {
            print!("> ");
            std::io::stdout().flush()?;
            let Some(line) = self.lines.next() else {
                println!();
                return Ok(None);
            };
            let line = line?;
            let line = line.trim();
            if line == "q" || line == "quit" {
                return Ok(None);
            }
            let choice = match line.parse::<usize>() {
                Ok(n) if n >= 1 && n <= listed => Some(n - 1),
                _ => by_text(line),
            };
            if let Some(i) = choice {
                return Ok(Some(u32::try_from(i)?));
            }
            println!("enter a number from 1 to {listed}, or q");
        }
    }
}

fn print_options(options: &[String]) {
    for (i, text) in options.iter().enumerate() {
        println!("  {:>3}. {text}", i + 1);
    }
}

fn print_events(state: &GameState, from: &mut usize) {
    for e in &state.log[*from..] {
        println!("  · {e:?}");
    }
    *from = state.log.len();
}

fn describe_permanent(state: &GameState, id: antikythera_core::ids::ObjId) -> String {
    let o = &state.objects[id];
    let c = state.characteristics(id).expect("permanent exists");
    let mut s = state.name_of(id).to_string();
    // A face-down permanent the human may know (its controller, or a
    // player they control, CR 708.5, 723.4).
    if let Some(card) = state.face_down_card_for(HUMAN, id) {
        let _ = write!(s, " (face down: {})", state.pool.get(card).name);
    }
    if c.is_creature() {
        let _ = write!(s, " {}/{}", c.power, c.toughness);
        if o.damage > 0 {
            let _ = write!(s, " ({} damage)", o.damage);
        }
        if !c.keywords.is_empty() {
            let _ = write!(s, " {:?}", c.keywords);
        }
    }
    if o.tapped {
        s.push_str(" [tapped]");
    }
    if let Some(cb) = &state.combat {
        if cb.attacker(id).is_some() {
            s.push_str(" [attacking]");
        } else if cb.blocked_by(id).is_some() {
            s.push_str(" [blocking]");
        }
    }
    s
}

fn print_board(state: &GameState) {
    println!(
        "\n=== Turn {} ({}), {:?}, priority: player {} ===",
        state.turn_number,
        if state.active_player == HUMAN {
            "your turn"
        } else {
            "opponent's turn"
        },
        state.step,
        state.priority.0 + 1
    );
    for p in [PlayerId(1), HUMAN] {
        let ps = state.player(p);
        let who = if p == HUMAN { "You" } else { "Opponent" };
        println!(
            "{who}: {} life, {} in hand, {} in library, {} in graveyard",
            ps.life,
            ps.hand.len(),
            ps.library.len(),
            ps.graveyard.len()
        );
        let perms: Vec<String> = state
            .permanents_of(p)
            .map(|id| describe_permanent(state, id))
            .collect();
        println!(
            "  battlefield: {}",
            if perms.is_empty() {
                "(empty)".to_string()
            } else {
                perms.join("; ")
            }
        );
    }
    if !state.stack.is_empty() {
        let items: Vec<String> = state
            .stack
            .iter()
            .rev()
            .map(|id| {
                let o = &state.objects[*id];
                let targets: Vec<String> = o
                    .targets
                    .iter()
                    .map(|t| match t {
                        antikythera_core::state::Target::Player(p) => format!("player {}", p.0 + 1),
                        antikythera_core::state::Target::Object(id) => {
                            state.name_of(*id).to_string()
                        }
                    })
                    .collect();
                if targets.is_empty() {
                    state.name_of(*id).to_string()
                } else {
                    format!("{} -> {}", state.name_of(*id), targets.join(", "))
                }
            })
            .collect();
        println!("  stack (top first): {}", items.join("; "));
    }
    let hand: Vec<String> = state
        .player(HUMAN)
        .hand
        .iter()
        .filter(|id| state.objects[**id].zone == Zone::Hand)
        .map(|id| state.name_of(*id).to_string())
        .collect();
    println!("  your hand: {}", hand.join(", "));
    // CR 723.4: the hand of the opponent the human controls this turn.
    let opp = PlayerId(1);
    if state.controls_player(HUMAN, opp) {
        let theirs: Vec<String> = state
            .player(opp)
            .hand
            .iter()
            .map(|id| state.name_of(*id).to_string())
            .collect();
        println!(
            "  opponent's hand (you control them): {}",
            theirs.join(", ")
        );
    }
}

fn print_decision(state: &GameState, d: &Decision) {
    println!("{}", d.question(state));
    print_options(&d.describe_listed(state));
    if let Some(note) = d.unlisted_note() {
        println!("  {note}");
    }
}
