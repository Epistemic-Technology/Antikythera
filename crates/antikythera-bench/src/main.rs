//! `aky-bench`: the benchmark harness (design §9.5). Rated games put a
//! language model against the built-in agent ladder in mirrored pairs (the
//! same seed and decks twice, the controllers swapped); the ladder track
//! plays the agents against each other to anchor the ratings; the puzzle
//! track gives a model a scenario position it must win this turn. Every
//! game appends one JSON line to a results file and can write its
//! `GameRecord` (with the model's reasoning and spend per decision) for
//! `aky-review`. `report` fits Elo ratings, greedy anchored at 1500.

mod elo;
mod llm;
mod play;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use antikythera_core::card::CardPool;
use antikythera_core::engine::{Engine, GameConfig};
use antikythera_core::ids::PlayerId;
use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use play::{ModelSeat, Seat};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Parser)]
#[command(about = "Benchmark harness: models against the agent ladder and puzzles")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Built-in agents against each other in mirrored pairs (no model;
    /// free), to anchor the ladder.
    Ladder {
        /// The agents. `agent@deck` (a built-in deck name or a deck list
        /// file) is that agent always playing that deck, a player of its
        /// own in the ratings: two of them play with their own decks, in
        /// both seats, and `--matchups` is not used.
        #[arg(long, value_delimiter = ',', default_value = "random,greedy,mcts")]
        agents: Vec<String>,
        #[arg(long, value_delimiter = ',', default_value = DEFAULT_MATCHUPS)]
        matchups: Vec<String>,
        /// Mirrored pairs per agent pair and matchup.
        #[arg(long, default_value_t = 10)]
        pairs: u64,
        #[arg(long)]
        out: PathBuf,
        /// Write each game's record here.
        #[arg(long)]
        records: Option<PathBuf>,
        #[arg(long, default_value_t = 1)]
        seed: u64,
    },
    /// A model against built-in agents in mirrored pairs.
    Rated {
        #[command(flatten)]
        model: ModelArgs,
        #[arg(long, value_delimiter = ',', default_value = "greedy")]
        opponents: Vec<String>,
        #[arg(long, value_delimiter = ',', default_value = DEFAULT_MATCHUPS)]
        matchups: Vec<String>,
        #[arg(long, default_value_t = 1)]
        pairs: u64,
        #[arg(long)]
        out: PathBuf,
        /// Write each game's record (with the model's notes) here.
        #[arg(long)]
        records: Option<PathBuf>,
        #[arg(long, default_value_t = 1)]
        seed: u64,
    },
    /// Win-this-turn puzzles from scenario files: the model (or an agent)
    /// plays seat A from each scenario's starting position.
    Puzzles {
        #[command(flatten)]
        model: ModelArgs,
        /// Play an agent instead of a model (to check the track).
        #[arg(long)]
        agent: Option<String>,
        #[arg(long, default_value = "scenarios/puzzles")]
        dir: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        records: Option<PathBuf>,
    },
    /// One model against another, each with its own deck: built-in deck
    /// names or deck list files. Decklists are open, and each model is
    /// given the text of every card in both. Costs real money.
    Duel {
        /// Seat 1's model. An id with a slash goes through `OpenRouter`
        /// (needs `OPENROUTER_API_KEY`).
        #[arg(long)]
        model1: String,
        #[arg(long)]
        model2: String,
        /// Seat 1's deck: a built-in name or a deck list file.
        #[arg(long)]
        deck1: String,
        #[arg(long)]
        deck2: String,
        /// The format deck list files must be legal in, or `none`.
        #[arg(long, default_value = "standard")]
        format: String,
        /// Reasoning effort for both models (low, medium, high).
        #[arg(long)]
        effort: Option<String>,
        #[arg(long, default_value_t = 4000)]
        max_tokens: u32,
        /// Decisions each model may make in a game; the greedy agent
        /// plays the seat after that (recorded as fallbacks).
        #[arg(long, default_value_t = 1000)]
        max_model_decisions: u32,
        #[arg(long, default_value_t = 1)]
        games: u64,
        /// Write each game's record (with the models' notes) here.
        #[arg(long, default_value = "data/games")]
        records: PathBuf,
        /// Append a results line per game to this file.
        #[arg(long)]
        out: Option<PathBuf>,
        #[arg(long, default_value_t = 1)]
        seed: u64,
    },
    /// Write what each model was sent at each of its decisions in a game
    /// record: one text file per decision (the prompt, then the reply),
    /// and each seat's system prompt. Rebuilt with this build's wording,
    /// which may differ from what an older game's models saw.
    Prompts {
        /// A game record (`--records` writes them).
        record: PathBuf,
        /// The directory to write to.
        #[arg(long)]
        out: PathBuf,
    },
    /// Ratings and per-player statistics from results files.
    Report {
        files: Vec<PathBuf>,
        /// USD per million input and output tokens, to show cost.
        #[arg(long)]
        price_in: Option<f64>,
        #[arg(long)]
        price_out: Option<f64>,
    },
}

#[derive(clap::Args)]
struct ModelArgs {
    /// Messages API model id, or an `OpenRouter` id (one with a slash, as
    /// `openai/gpt-6.2-sol`; needs `OPENROUTER_API_KEY`).
    #[arg(long, default_value = "claude-haiku-5-5")]
    model: String,
    /// Reasoning effort (low, medium, high).
    #[arg(long)]
    effort: Option<String>,
    #[arg(long, default_value_t = 4000)]
    max_tokens: u32,
    /// Model decisions allowed per game; the greedy agent plays the seat
    /// after that (recorded as fallbacks).
    #[arg(long, default_value_t = 300)]
    max_model_decisions: u32,
}

/// Deck pairs played by default: each mono-color deck against another.
const DEFAULT_MATCHUPS: &str =
    "mono-red:mono-green,mono-white:mono-black,mono-blue:mono-red,mono-green:mono-white";

const MAX_DECISIONS: u32 = 5000;

/// One game's line in a results file.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct Line {
    track: String,
    /// Seat 1's and seat 2's player.
    p1: String,
    p2: String,
    deck1: String,
    deck2: String,
    seed: u64,
    /// Seat 1's score: 1, 0.5 (draw or unfinished), or 0.
    score1: f64,
    decisions: u32,
    turns: u32,
    /// The model's name, when a model played a seat, and its spend.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    model: String,
    model_decisions: u32,
    invalid: u32,
    fallbacks: u32,
    input_tokens: u64,
    output_tokens: u64,
    cache_read_tokens: u64,
    latency_ms: u64,
    /// USD spent, where the API reported it.
    #[serde(default, skip_serializing_if = "is_zero")]
    cost: f64,
    /// Puzzle track: the puzzle's name and whether it was solved.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    puzzle: String,
    engine_version: String,
    corpus_cards: usize,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde's signature
fn is_zero(x: &f64) -> bool {
    *x == 0.0
}

/// `prompts`: replay a record, rebuilding each model decision's prompt.
fn prompts(pool: &Arc<CardPool>, record: &Path, out: &Path) -> Result<()> {
    use antikythera_core::decision::StepResult;
    let text =
        std::fs::read_to_string(record).with_context(|| format!("reading {}", record.display()))?;
    let rec: antikythera_core::record::GameRecord = serde_json::from_str(&text)?;
    let config = rec
        .config(pool, true)
        .context("the record names a card not in the corpus")?;
    std::fs::create_dir_all(out)?;
    let model = Arc::new(llm::Model::offline("recorded")?);
    let mut seats = [0, 1].map(|i| {
        ModelSeat::new(model.clone(), u32::MAX).briefed(&play::deck_briefing(
            pool,
            &config.decks,
            i,
        ))
    });
    for (i, seat) in seats.iter().enumerate() {
        std::fs::write(out.join(format!("system-P{}.txt", i + 1)), seat.system())?;
    }
    let mut engine = Engine::new(pool.clone(), &config);
    let mut written = 0;
    for (i, action) in rec.actions.iter().enumerate() {
        if let Some(note) = rec.notes.iter().find(|n| n.action == i)
            && let StepResult::Decision(d) = engine.current()
        {
            let (prompt, named) = seats[d.player.index()].replayed(&engine, d, &note.reasoning);
            let taken = match named {
                Some((n, text)) if !note.fallback => format!("option {n}, {text}"),
                _ => format!(
                    "the fallback agent's choice, {}",
                    d.describe_option(*action as usize, engine.state())
                ),
            };
            let state = engine.state();
            let file = format!(
                "{i:04}-P{}-turn{:02}-{:?}.txt",
                d.player.0 + 1,
                state.turn_number,
                state.step
            );
            let reply = format!(
                "\n===== reply ({taken}; {} ms, {} output tokens) =====\n{}\n",
                note.latency_ms, note.output_tokens, note.reasoning
            );
            std::fs::write(out.join(file), prompt + &reply)?;
            written += 1;
        }
        engine
            .step(*action)
            .with_context(|| format!("action {i} rejected on replay"))?;
    }
    println!("{written} prompts written to {}", out.display());
    Ok(())
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let pool = Arc::new(antikythera_dsl::builtin_pool());
    match cli.command {
        Command::Ladder {
            agents,
            matchups,
            pairs,
            out,
            records,
            seed,
        } => ladder(
            &pool,
            &agents,
            &matchups,
            pairs,
            &out,
            records.as_deref(),
            seed,
        ),
        Command::Rated {
            model,
            opponents,
            matchups,
            pairs,
            out,
            records,
            seed,
        } => rated(
            &pool,
            &model,
            &opponents,
            &matchups,
            pairs,
            &out,
            records.as_deref(),
            seed,
        ),
        Command::Puzzles {
            model,
            agent,
            dir,
            out,
            records,
        } => puzzles(
            &pool,
            &model,
            agent.as_deref(),
            &dir,
            &out,
            records.as_deref(),
        ),
        Command::Duel {
            model1,
            model2,
            deck1,
            deck2,
            format,
            effort,
            max_tokens,
            max_model_decisions,
            games,
            records,
            out,
            seed,
        } => duel(
            &pool,
            &Duel {
                models: [model1, model2],
                decks: [deck1, deck2],
                format,
                effort,
                max_tokens,
                max_model_decisions,
                games,
                seed,
            },
            &records,
            out.as_deref(),
        ),
        Command::Prompts { record, out } => prompts(&pool, &record, &out),
        Command::Report {
            files,
            price_in,
            price_out,
        } => report(&files, price_in, price_out),
    }
}

fn matchup(pool: &CardPool, m: &str) -> Result<(String, String, GameConfig)> {
    let (a, b) = m.split_once(':').context("a matchup is deck1:deck2")?;
    let (da, db) = (load_deck(pool, a, None)?, load_deck(pool, b, None)?);
    Ok((
        a.to_string(),
        b.to_string(),
        GameConfig {
            decks: vec![da.main, db.main],
            starting_life: 20,
            seed: 0,
            logging: true,
            sideboards: vec![da.sideboard, db.sideboard],
            starting_player: None,
        },
    ))
}

/// A deck by built-in name, or from a deck list file with its sideboard
/// (the player's cards outside the game, CR 400.11a; the engine plays
/// single games, so there is no sideboarding between them). A list must
/// be legal in `format`, when one is given, and every card must be one
/// the engine has.
fn load_deck(
    pool: &CardPool,
    spec: &str,
    format: Option<antikythera_formats::Format>,
) -> Result<antikythera_formats::ResolvedDeck> {
    if let Some(main) = antikythera_sim::decks::by_name(pool, spec) {
        return Ok(antikythera_formats::ResolvedDeck {
            main,
            sideboard: Vec::new(),
        });
    }
    let path = Path::new(spec);
    if !path.is_file() {
        bail!("{spec} is neither a built-in deck nor a deck list file");
    }
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {spec}"))?;
    let deck = antikythera_formats::Deck::parse(&text).with_context(|| spec.to_string())?;
    let table = antikythera_formats::LegalityTable::builtin();
    let list = |problems: &[antikythera_formats::Problem]| {
        problems.iter().fold(String::new(), |mut s, p| {
            let _ = write!(s, "\n  {p}");
            s
        })
    };
    if let Some(f) = format {
        let problems = antikythera_formats::check_constructed(&deck, f, table);
        if !problems.is_empty() {
            bail!("{spec} is not legal in {}:{}", f.key(), list(&problems));
        }
    }
    match antikythera_formats::resolve(&deck, pool, Some(table)) {
        Ok(d) => Ok(d),
        Err(problems) => bail!("{spec} has cards the engine lacks:{}", list(&problems)),
    }
}

/// A deck's name in records and results: a file's stem, or the name given.
fn deck_label(spec: &str) -> String {
    let path = Path::new(spec);
    if path.is_file() {
        path.file_stem()
            .map_or_else(|| spec.to_string(), |s| s.to_string_lossy().into_owned())
    } else {
        spec.to_string()
    }
}

/// The parts of a `duel` command.
struct Duel {
    models: [String; 2],
    decks: [String; 2],
    format: String,
    effort: Option<String>,
    max_tokens: u32,
    max_model_decisions: u32,
    games: u64,
    seed: u64,
}

fn duel(pool: &Arc<CardPool>, d: &Duel, records: &Path, out: Option<&Path>) -> Result<()> {
    let format = match d.format.to_ascii_lowercase().as_str() {
        "none" => None,
        f => Some(antikythera_formats::Format::from_key(f).context("unknown format")?),
    };
    let (da, db) = (
        load_deck(pool, &d.decks[0], format)?,
        load_deck(pool, &d.decks[1], format)?,
    );
    let decks = vec![da.main, db.main];
    let sideboards = vec![da.sideboard, db.sideboard];
    let labels = [deck_label(&d.decks[0]), deck_label(&d.decks[1])];
    let model = |name: &str| -> Result<Arc<llm::Model>> {
        Ok(Arc::new(llm::Model::new(
            name,
            d.effort.clone(),
            d.max_tokens,
        )?))
    };
    let models = [model(&d.models[0])?, model(&d.models[1])?];
    let names = d.models.clone().map(|m| match &d.effort {
        Some(e) => format!("{m}@{e}"),
        None => m,
    });
    for k in 0..d.games {
        let config = GameConfig {
            decks: decks.clone(),
            starting_life: 20,
            seed: d.seed * 1_000_003 + k,
            logging: true,
            sideboards: sideboards.clone(),
            starting_player: None,
        };
        let seat = |i: usize| {
            let mut s = ModelSeat::new(models[i].clone(), d.max_model_decisions)
                .briefed(&play::deck_briefing(pool, &config.decks, i));
            s.verbose = true;
            Seat::Model(Box::new(s))
        };
        let mut seats = [seat(0), seat(1)];
        let engine = Engine::new(pool.clone(), &config);
        let policy = play::Policy {
            max_decisions: MAX_DECISIONS,
            automatic: &play::forced,
            stop: &|_| false,
        };
        let (mut g, failed) = play::play_kept(pool, engine, &config, &mut seats, &policy);
        duel_meta(&mut g.record, &names, &labels, failed.is_some());
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |t| t.as_secs());
        let file = format!("duel-{stamp}-{}", config.seed);
        save_record(Some(records), &file, &g.record)?;
        let path = records.join(format!("{file}.json"));
        let cost = duel_spend(&seats, &g.record.notes, &names, &labels);
        if let Some(e) = failed {
            println!("The game stopped: {e:#}");
            println!("Its record so far: {}", path.display());
            return Err(e);
        }
        let outcome = match g.result {
            Some(antikythera_core::state::GameResult::Win { winner }) => {
                format!("{} won", names[winner.index()])
            }
            Some(_) => "a draw".to_string(),
            None => "unfinished (the decision limit)".to_string(),
        };
        println!(
            "{outcome} on turn {}, {} decisions, ${cost:.2}.",
            g.record.turns, g.decisions
        );
        println!("Watch it: aky-review show {}", path.display());
        if let Some(out) = out {
            let mut line = base_line("duel", pool);
            for n in &g.record.notes {
                line.input_tokens += n.input_tokens;
                line.output_tokens += n.output_tokens;
                line.cache_read_tokens += n.cache_read_tokens;
                line.latency_ms += n.latency_ms;
                line.cost += n.cost;
            }
            for s in &seats {
                let Seat::Model(m) = s else { continue };
                line.model_decisions += m.decisions;
                line.invalid += m.invalid;
                line.fallbacks += m.fallbacks;
            }
            [line.p1, line.p2] = names.clone();
            [line.deck1, line.deck2] = labels.clone();
            line.seed = config.seed;
            line.score1 = play::score(g.result, PlayerId(0));
            line.decisions = g.decisions;
            line.turns = g.record.turns;
            append(out, &line)?;
        }
    }
    Ok(())
}

/// Label a record for the review store.
fn label(
    rec: &mut antikythera_core::record::GameRecord,
    names: &[String; 2],
    decks: &[String; 2],
    source: &str,
) {
    rec.meta.extend([
        ("agent_a".to_string(), names[0].clone()),
        ("agent_b".to_string(), names[1].clone()),
        ("deck_a".to_string(), decks[0].clone()),
        ("deck_b".to_string(), decks[1].clone()),
        ("source".to_string(), source.to_string()),
    ]);
}

/// Label a duel's record for the review store.
fn duel_meta(
    rec: &mut antikythera_core::record::GameRecord,
    names: &[String; 2],
    labels: &[String; 2],
    unfinished: bool,
) {
    label(rec, names, labels, "aky-bench duel");
    if unfinished {
        rec.meta
            .push(("tags".to_string(), "unfinished".to_string()));
    }
}

/// Print what each model of a duel did and spent; return the total spent.
fn duel_spend(
    seats: &[Seat; 2],
    notes: &[antikythera_core::record::DecisionNote],
    names: &[String; 2],
    labels: &[String; 2],
) -> f64 {
    let mut cost = 0.0;
    for (i, s) in seats.iter().enumerate() {
        let Seat::Model(m) = s else { continue };
        let (mut input, mut output, mut cached) = (0, 0, 0);
        for n in notes.iter().filter(|n| usize::from(n.player) == i) {
            input += n.input_tokens;
            output += n.output_tokens;
            cached += n.cache_read_tokens;
        }
        cost += m.cost;
        println!(
            "P{} {} ({}): {} decisions, {} invalid, {} fallbacks; {input} in, {cached} cached, {output} out tokens; ${:.2}",
            i + 1,
            names[i],
            labels[i],
            m.decisions,
            m.invalid,
            m.fallbacks,
            m.cost
        );
    }
    cost
}

fn agent(name: &str, seed: u64) -> Result<Seat> {
    Ok(Seat::Agent(
        antikythera_agents::by_name(name, seed).with_context(|| format!("unknown agent {name}"))?,
    ))
}

fn append(out: &Path, line: &Line) -> Result<()> {
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(out)
        .with_context(|| format!("opening {}", out.display()))?;
    writeln!(f, "{}", serde_json::to_string(line)?)?;
    Ok(())
}

fn base_line(track: &str, pool: &CardPool) -> Line {
    Line {
        track: track.to_string(),
        engine_version: antikythera_core::ENGINE_VERSION.to_string(),
        corpus_cards: pool.len(),
        ..Line::default()
    }
}

fn ladder(
    pool: &Arc<CardPool>,
    agents: &[String],
    matchups: &[String],
    pairs: u64,
    out: &Path,
    records: Option<&Path>,
    seed: u64,
) -> Result<()> {
    let mut jobs = Vec::new();
    for (i, a) in agents.iter().enumerate() {
        for b in &agents[i + 1..] {
            // Each with a deck of its own: that pairing is the matchup.
            let own = match (a.split_once('@'), b.split_once('@')) {
                (Some((_, da)), Some((_, db))) => vec![format!("{da}:{db}")],
                (None, None) => Vec::new(),
                _ => bail!("{a} and {b}: give every agent a deck (`agent@deck`) or none"),
            };
            for m in if own.is_empty() { matchups } else { &own } {
                for k in 0..pairs {
                    let s = seed * 1_000_003 + k;
                    jobs.push((a.clone(), b.clone(), m.clone(), s, false));
                    jobs.push((a.clone(), b.clone(), m.clone(), s, true));
                }
            }
        }
    }
    // Each game is written as it ends, so a run cut short keeps them.
    let file = Mutex::new(());
    jobs.par_iter()
        .try_for_each(|(a, b, m, s, swap)| -> Result<()> {
            let (mut d1, mut d2, mut config) = matchup(pool, m)?;
            config.seed = *s;
            config.logging = false;
            let (p1, p2) = if *swap { (b, a) } else { (a, b) };
            // A deck of its own goes with its agent to the other seat.
            if *swap && a.contains('@') {
                config.decks.swap(0, 1);
                config.sideboards.swap(0, 1);
                std::mem::swap(&mut d1, &mut d2);
            }
            let name = |p: &str| p.split_once('@').map_or(p, |(n, _)| n).to_string();
            let mut seats = [agent(&name(p1), *s)?, agent(&name(p2), s + 1)?];
            let engine = Engine::new(pool.clone(), &config);
            let mut g = play::play(pool, engine, &config, &mut seats, MAX_DECISIONS, &|_| false)?;
            if records.is_some() {
                let names = [name(p1), name(p2)];
                let decks = [deck_label(&d1), deck_label(&d2)];
                label(&mut g.record, &names, &decks, "aky-bench ladder");
                let file = format!(
                    "ladder-{}-{}-{}-{}-{s}",
                    names[0], names[1], decks[0], decks[1]
                );
                save_record(records, &file.replace(['/', ':'], "_"), &g.record)?;
            }
            let mut line = base_line("ladder", pool);
            line.p1.clone_from(p1);
            line.p2.clone_from(p2);
            line.deck1 = d1;
            line.deck2 = d2;
            line.seed = *s;
            line.score1 = play::score(g.result, PlayerId(0));
            line.decisions = g.decisions;
            line.turns = g.record.turns;
            let _held = file.lock().expect("not poisoned");
            append(out, &line)
        })?;
    println!("{} ladder games appended to {}", jobs.len(), out.display());
    Ok(())
}

fn model_name(m: &ModelArgs) -> String {
    match &m.effort {
        Some(e) => format!("{}@{e}", m.model),
        None => m.model.clone(),
    }
}

fn save_record(
    dir: Option<&Path>,
    name: &str,
    rec: &antikythera_core::record::GameRecord,
) -> Result<()> {
    if let Some(dir) = dir {
        std::fs::create_dir_all(dir)?;
        std::fs::write(
            dir.join(format!("{name}.json")),
            serde_json::to_string(rec)?,
        )?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)] // the parts of one `rated` command
fn rated(
    pool: &Arc<CardPool>,
    m: &ModelArgs,
    opponents: &[String],
    matchups: &[String],
    pairs: u64,
    out: &Path,
    records: Option<&Path>,
    seed: u64,
) -> Result<()> {
    let model = Arc::new(llm::Model::new(&m.model, m.effort.clone(), m.max_tokens)?);
    let name = model_name(m);
    for opp in opponents {
        for mu in matchups {
            for k in 0..pairs {
                let s = seed * 1_000_003 + k;
                for model_seat in [0usize, 1] {
                    let (d1, d2, mut config) = matchup(pool, mu)?;
                    config.seed = s;
                    let ms = ModelSeat::new(model.clone(), m.max_model_decisions);
                    let mut seats = if model_seat == 0 {
                        [Seat::Model(Box::new(ms)), agent(opp, s)?]
                    } else {
                        [agent(opp, s)?, Seat::Model(Box::new(ms))]
                    };
                    let engine = Engine::new(pool.clone(), &config);
                    let mut g =
                        play::play(pool, engine, &config, &mut seats, MAX_DECISIONS, &|_| false)?;
                    let mut line = base_line("rated", pool);
                    let (p1, p2) = if model_seat == 0 {
                        (name.clone(), opp.clone())
                    } else {
                        (opp.clone(), name.clone())
                    };
                    label(
                        &mut g.record,
                        &[p1.clone(), p2.clone()],
                        &[deck_label(&d1), deck_label(&d2)],
                        "aky-bench rated",
                    );
                    fill_model(&mut line, &seats[model_seat], &g.record.notes);
                    line.model.clone_from(&name);
                    line.p1 = p1;
                    line.p2 = p2;
                    line.deck1 = d1;
                    line.deck2 = d2;
                    line.seed = s;
                    line.score1 = play::score(g.result, PlayerId(0));
                    line.decisions = g.decisions;
                    line.turns = g.record.turns;
                    save_record(
                        records,
                        &format!(
                            "rated-{}-{opp}-{mu}-{s}-{model_seat}",
                            name.replace(['/', ':'], "_")
                        )
                        .replace(':', "_"),
                        &g.record,
                    )?;
                    append(out, &line)?;
                    println!(
                        "{} vs {} ({mu}, seed {s}): P1 scored {}; {} model decisions, {} invalid, {} in / {} out tokens",
                        line.p1,
                        line.p2,
                        line.score1,
                        line.model_decisions,
                        line.invalid,
                        line.input_tokens,
                        line.output_tokens
                    );
                }
            }
        }
    }
    Ok(())
}

fn fill_model(line: &mut Line, seat: &Seat, notes: &[antikythera_core::record::DecisionNote]) {
    if let Seat::Model(m) = seat {
        line.model_decisions = m.decisions;
        line.invalid = m.invalid;
        line.fallbacks = m.fallbacks;
    }
    for n in notes {
        line.input_tokens += n.input_tokens;
        line.output_tokens += n.output_tokens;
        line.cache_read_tokens += n.cache_read_tokens;
        line.latency_ms += n.latency_ms;
        line.cost += n.cost;
    }
}

fn puzzles(
    pool: &Arc<CardPool>,
    m: &ModelArgs,
    agent_name: Option<&str>,
    dir: &Path,
    out: &Path,
    records: Option<&Path>,
) -> Result<()> {
    let model = if agent_name.is_none() {
        Some(Arc::new(llm::Model::new(
            &m.model,
            m.effort.clone(),
            m.max_tokens,
        )?))
    } else {
        None
    };
    let name = agent_name.map_or_else(|| model_name(m), str::to_string);
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "scn"))
        .collect();
    files.sort();
    let (mut solved, mut total) = (0, 0);
    for f in files {
        let text = std::fs::read_to_string(&f)?;
        let scenarios = antikythera_scenario::parse(&text).map_err(|e| anyhow::anyhow!("{e}"))?;
        for (i, sc) in scenarios.iter().enumerate() {
            // The position is kept in the record, which has no decks to
            // start from.
            let position: Vec<&str> = {
                let end = scenarios.get(i + 1).map_or(usize::MAX, |next| next.line);
                let lines = text.lines().take(end - 1);
                lines.skip(sc.line - 1).collect()
            };
            let engine = antikythera_scenario::start_engine(pool, sc)
                .map_err(|e| anyhow::anyhow!("{}: {e:?}", sc.name))?;
            let turn = engine.state().turn_number;
            let a = match (&model, agent_name) {
                (Some(model), _) => Seat::Model(Box::new(ModelSeat::new(model.clone(), 100))),
                (None, Some(n)) => agent(n, 1)?,
                (None, None) => bail!("a model or an agent"),
            };
            let mut seats = [a, agent("greedy", 2)?];
            let config = GameConfig {
                decks: vec![Vec::new(), Vec::new()],
                starting_life: 20,
                seed: 0,
                logging: true,
                sideboards: Vec::new(),
                starting_player: None,
            };
            let mut g = play::play(pool, engine, &config, &mut seats, 500, &|e| {
                e.state().turn_number > turn
            })?;
            let won = play::score(g.result, PlayerId(0)) > 0.75;
            total += 1;
            if won {
                solved += 1;
            }
            // Made from the decks, of which there are none.
            g.record.trace = None;
            label(
                &mut g.record,
                &[name.clone(), "greedy".to_string()],
                &["puzzle".to_string(), "puzzle".to_string()],
                "aky-bench puzzles",
            );
            g.record.meta.extend([
                ("puzzle".to_string(), sc.name.clone()),
                ("position".to_string(), position.join("\n")),
            ]);
            let mut line = base_line("puzzle", pool);
            fill_model(&mut line, &seats[0], &g.record.notes);
            if model.is_some() {
                line.model.clone_from(&name);
            }
            line.p1.clone_from(&name);
            line.p2 = "greedy".to_string();
            line.puzzle.clone_from(&sc.name);
            line.score1 = if won { 1.0 } else { 0.0 };
            line.decisions = g.decisions;
            save_record(records, &format!("puzzle-{total}"), &g.record)?;
            append(out, &line)?;
            println!("{}: {}", sc.name, if won { "solved" } else { "not solved" });
        }
    }
    println!("{name}: {solved} of {total} puzzles solved");
    Ok(())
}

#[derive(Default)]
struct Stats {
    games: u32,
    score: f64,
    decisions: u64,
    invalid: u64,
    input: u64,
    output: u64,
    cache: u64,
    latency: u64,
    puzzles: u32,
    solved: u32,
}

#[allow(clippy::cast_precision_loss, clippy::too_many_lines)]
fn report(files: &[PathBuf], price_in: Option<f64>, price_out: Option<f64>) -> Result<()> {
    let mut lines = Vec::new();
    for f in files {
        for l in std::fs::read_to_string(f)?.lines() {
            if !l.trim().is_empty() {
                lines.push(serde_json::from_str::<Line>(l)?);
            }
        }
    }
    let games: Vec<elo::Game<'_>> = lines
        .iter()
        .filter(|l| l.track != "puzzle")
        .map(|l| elo::Game {
            a: &l.p1,
            b: &l.p2,
            score: l.score1,
        })
        .collect();
    let ratings = elo::fit(&games, "greedy", 1500.0);
    let mut stats: BTreeMap<&str, Stats> = BTreeMap::new();
    for l in &lines {
        if l.track == "puzzle" {
            let s = stats.entry(&l.p1).or_default();
            s.puzzles += 1;
            if l.score1 > 0.75 {
                s.solved += 1;
            }
            s.decisions += u64::from(l.model_decisions);
            s.invalid += u64::from(l.invalid);
            continue;
        }
        for (name, sc) in [(&l.p1, l.score1), (&l.p2, 1.0 - l.score1)] {
            let s = stats.entry(name).or_default();
            s.games += 1;
            s.score += sc;
        }
        if !l.model.is_empty() {
            let s = stats.entry(&l.model).or_default();
            s.decisions += u64::from(l.model_decisions);
            s.invalid += u64::from(l.invalid);
            s.input += l.input_tokens + l.cache_read_tokens;
            s.output += l.output_tokens;
            s.cache += l.cache_read_tokens;
            s.latency += l.latency_ms;
        }
    }
    println!(
        "{:<28} {:>6} {:>7} {:>14} {:>9} {:>11} {:>10} {:>9} {:>8}",
        "player",
        "games",
        "score",
        "Elo (95%)",
        "invalid",
        "out tok/g",
        "s/decision",
        "cost/g",
        "puzzles"
    );
    for (name, s) in &stats {
        let (r, half) = ratings.get(*name).copied().unwrap_or((f64::NAN, 0.0));
        let per_game = |x: u64| {
            if s.games > 0 {
                x as f64 / f64::from(s.games)
            } else {
                0.0
            }
        };
        let cost = match (price_in, price_out) {
            (Some(pi), Some(po)) if s.games > 0 => format!(
                "${:.3}",
                (per_game(s.input) * pi + per_game(s.output) * po) / 1e6
            ),
            _ => "-".to_string(),
        };
        println!(
            "{:<28} {:>6} {:>6.1}% {:>8.0} ±{:<4.0} {:>8.1}% {:>11.0} {:>10.2} {:>9} {:>8}",
            name,
            s.games,
            if s.games > 0 {
                100.0 * s.score / f64::from(s.games)
            } else {
                0.0
            },
            r,
            half,
            if s.decisions > 0 {
                100.0 * s.invalid as f64 / s.decisions as f64
            } else {
                0.0
            },
            per_game(s.output),
            if s.decisions > 0 {
                s.latency as f64 / s.decisions as f64 / 1000.0
            } else {
                0.0
            },
            cost,
            if s.puzzles > 0 {
                format!("{}/{}", s.solved, s.puzzles)
            } else {
                "-".to_string()
            },
        );
    }
    Ok(())
}
